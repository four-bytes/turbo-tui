//! Local web host: HTTP asset serving + WebSocket transport for the browser UI.
//!
//! Stage L of the security model (`docs/ADR-dual-ui.md`): the server binds a
//! loopback address only, authenticates the WebSocket upgrade with a bearer
//! token (or a `token.<tok>` subprotocol), checks the `Origin`, enforces the
//! controller lease and caps message size, event count and rate.
//!
//! The UI thread never touches a socket. It publishes immutable [`Frame`]s
//! through [`WebBridge::publish`] into a `watch` slot (latest-frame-wins) and
//! drains mapped input from an `mpsc` receiver. Each connection owns a
//! [`DiffEngine`] and writes its own deltas, so a slow client cannot stall the
//! render loop.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use tokio::sync::{broadcast, oneshot, watch};

use crate::view::Event;
use crate::web::diff::DiffEngine;
use crate::web::input;
use crate::web::protocol::{
    BaseMetric, CellSize, ClientKind, ClientMessage, Frame, RendererKind, Role, ServerKind,
    ServerMessage, WmState, CAPABILITIES, SCHEMA_VERSION, SUBPROTOCOL,
};

/// Default loopback port.
pub const DEFAULT_WEB_PORT: u16 = 7878;
/// Default maximum concurrent browser connections.
pub const DEFAULT_MAX_CLIENTS: usize = 8;
/// Maximum accepted client message size in bytes.
pub const MAX_CLIENT_MESSAGE: usize = 64 * 1024;

/// Maximum client messages per second before the connection is dropped.
const MAX_MESSAGES_PER_SECOND: u32 = 200;
/// Maximum input events in one client message.
const MAX_EVENTS_PER_MESSAGE: usize = 512;
/// Broadcast buffer for controller lease changes.
const CONTROLLER_BROADCAST: usize = 32;
/// How long a graceful shutdown may wait for open connections before forcing stop.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; \
style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; \
frame-ancestors 'none'";

/// Cache policy for content-addressed assets requested with the live version.
const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";

const HEX: &[u8; 16] = b"0123456789abcdef";

/// FNV-1a 64-bit offset basis.
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime.
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

const INDEX_HTML: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/dist/index.html"));
const CLIENT_JS: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/dist/client.js"));
const STYLE_CSS: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/dist/style.css"));

/// Stable FNV-1a 64-bit hash of `bytes` (usable in `const` context).
const fn fnv1a_64(bytes: &[u8]) -> u64 {
    fnv1a_64_seeded(FNV_OFFSET_BASIS, bytes)
}

/// Continues an FNV-1a 64-bit hash from `seed` over `bytes`.
const fn fnv1a_64_seeded(seed: u64, bytes: &[u8]) -> u64 {
    let mut hash = seed;
    let mut index = 0;
    while index < bytes.len() {
        hash ^= bytes[index] as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
        index += 1;
    }
    hash
}

/// Content hash of the two content-addressed assets (JS + CSS).
///
/// Combined with the crate version in [`asset_version`] so the asset URL is
/// `?v=<crate version>-<content hash>`.
const ASSET_HASH: u64 = fnv1a_64_seeded(fnv1a_64(CLIENT_JS), STYLE_CSS);

/// The asset version, `<crate version>-<16-hex content hash>`, computed once.
///
/// The URL is `?v=<crate version>-<content hash>`, so every rebuild of the
/// embedded client invalidates caches even across crate versions.
fn asset_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| format!("{}-{ASSET_HASH:016x}", env!("CARGO_PKG_VERSION")))
}

// ─────────────────────────────────────────────────────────────────────────────
// Configuration
// ─────────────────────────────────────────────────────────────────────────────

/// Host configuration for [`WebHost::start`].
#[derive(Debug, Clone)]
pub struct WebConfig {
    /// Loopback address to bind.
    pub bind: SocketAddr,
    /// Bearer token. Empty means "generate one at startup".
    pub token: String,
    /// Allow one browser client to control the UI.
    pub control: bool,
    /// Reference cell metric announced to clients.
    pub base_metric: BaseMetric,
    /// Desktop size in cells announced to clients.
    pub desktop: CellSize,
    /// Session id. Empty means "generate a random hex id".
    pub session: String,
    /// Skin JSON sent in `snapshot`, when the host has one.
    pub skin: Option<serde_json::Value>,
    /// Maximum concurrent browser connections.
    pub max_clients: usize,
    /// File the access URL is written to at startup.
    ///
    /// `None` uses the default runtime/cache path. The token is part of the
    /// written URL fragment; the file is removed again on shutdown.
    pub url_file: Option<PathBuf>,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], DEFAULT_WEB_PORT)),
            token: String::new(),
            control: false,
            base_metric: BaseMetric::default(),
            desktop: CellSize {
                cols: 120,
                rows: 40,
            },
            session: String::new(),
            skin: None,
            max_clients: DEFAULT_MAX_CLIENTS,
            url_file: None,
        }
    }
}

impl WebConfig {
    /// Builds a config bound to `127.0.0.1:port`.
    #[must_use]
    pub fn localhost(port: u16) -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], port)),
            ..Self::default()
        }
    }

    /// Sets an explicit bearer token.
    #[must_use]
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = token.into();
        self
    }

    /// Enables or disables the controller lease.
    #[must_use]
    pub fn with_control(mut self, control: bool) -> Self {
        self.control = control;
        self
    }

    /// Sets the announced desktop size in cells.
    #[must_use]
    pub fn with_desktop(mut self, cols: u16, rows: u16) -> Self {
        self.desktop = CellSize { cols, rows };
        self
    }

    /// Sets the skin JSON included in snapshots.
    #[must_use]
    pub fn with_skin(mut self, skin: Option<serde_json::Value>) -> Self {
        self.skin = skin;
        self
    }

    /// Sets (or clears) the file the access URL is written to.
    #[must_use]
    pub fn with_url_file(mut self, path: Option<PathBuf>) -> Self {
        self.url_file = path;
        self
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Token, origin and skin helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Fills `bytes` from the OS CSPRNG, retrying a few times.
///
/// A transient failure is retried; a persistent one is reported so the caller
/// can refuse to hand out a predictable token instead of silently degrading.
fn fill_random(bytes: &mut [u8]) -> std::io::Result<()> {
    let mut last_error = None;
    for _ in 0..8 {
        match getrandom::fill(bytes) {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
    }
    Err(std::io::Error::other(last_error.map_or_else(
        || "unknown entropy error".to_owned(),
        |error| error.to_string(),
    )))
}

/// Generates 16 random bytes as 32 lowercase hex characters.
///
/// # Panics
/// Panics when the OS CSPRNG stays unavailable after several retries: a
/// predictable bearer token is worse than refusing to start.
#[must_use]
pub fn generate_token() -> String {
    let mut bytes = [0_u8; 16];
    fill_random(&mut bytes).expect("OS randomness unavailable");
    let mut token = String::with_capacity(32);
    for byte in bytes {
        token.push(HEX[usize::from(byte >> 4)] as char);
        token.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    token
}

/// Compares two tokens without an early return.
///
/// A length mismatch always yields `false`; the loop runs over the longer
/// input either way, so no comparison reveals the position of a difference.
#[must_use]
pub fn tokens_equal(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    let longest = a.len().max(b.len());
    // Fold the length difference into the accumulator instead of returning.
    let mut difference = a.len() ^ b.len();
    for index in 0..longest {
        let left = a.get(index).copied().unwrap_or(0);
        let right = b.get(index).copied().unwrap_or(0);
        difference |= usize::from(left ^ right);
    }
    difference == 0
}

/// Returns whether a WebSocket `Origin` header is acceptable for Stage L.
///
/// `None` is allowed for non-browser clients. A present origin must be
/// `http`/`https` (case-insensitive) with the host `127.0.0.1`, `localhost`,
/// `[::1]` or the full-form `[0:0:0:0:0:0:0:1]`; the port is free. Userinfo,
/// paths and look-alike hosts are rejected.
#[must_use]
pub fn origin_allowed(origin: Option<&str>) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    let origin = origin.trim().to_ascii_lowercase();
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    let parsed = if let Some(after) = rest.strip_prefix('[') {
        after.split_once(']').and_then(|(host, tail)| {
            let port = if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':')?)
            };
            Some((host, port))
        })
    } else {
        match rest.split_once(':') {
            Some((host, port)) => Some((host, Some(port))),
            None => Some((rest, None)),
        }
    };
    let Some((host, port)) = parsed else {
        return false;
    };
    if !matches!(host, "127.0.0.1" | "localhost" | "::1" | "0:0:0:0:0:0:0:1") {
        return false;
    }
    port.is_none_or(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}

/// Returns the active theme as skin JSON, when the `json-themes` feature is on.
#[cfg(feature = "json-themes")]
#[must_use]
pub fn current_skin() -> Option<serde_json::Value> {
    let name = crate::theme::current_name();
    let json = crate::theme::with_current(|theme| theme.to_json_str(&name));
    json.ok().and_then(|text| serde_json::from_str(&text).ok())
}

/// Returns the active theme as skin JSON. Without `json-themes` there is none.
#[cfg(not(feature = "json-themes"))]
#[must_use]
pub fn current_skin() -> Option<serde_json::Value> {
    None
}

fn bind_loopback(bind: SocketAddr) -> Result<std::net::TcpListener, WebHostError> {
    let listener = std::net::TcpListener::bind(bind).map_err(WebHostError::Bind)?;
    listener.set_nonblocking(true).map_err(WebHostError::Bind)?;
    let local = listener.local_addr().map_err(WebHostError::Bind)?;
    if !local.ip().is_loopback() {
        return Err(WebHostError::NonLoopback(local));
    }
    Ok(listener)
}

/// Tries to bind the IPv6 loopback on `port`. `None` when IPv6 is unavailable.
fn bind_ipv6_loopback(port: u16) -> Option<std::net::TcpListener> {
    let addr = SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port));
    let listener = std::net::TcpListener::bind(addr).ok()?;
    listener.set_nonblocking(true).ok()?;
    Some(listener)
}

/// Default URL-file candidates: runtime dir first, then the user cache dir.
fn default_url_file_candidates() -> Vec<PathBuf> {
    let name = format!("turbo-tui/web-{}.url", std::process::id());
    let mut candidates = Vec::new();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        if !runtime.is_empty() {
            candidates.push(PathBuf::from(runtime).join(&name));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            candidates.push(PathBuf::from(home).join(".cache").join(&name));
        }
    }
    candidates
}

/// Writes `content` to `path` with mode 0600 on Unix, creating parent dirs.
fn write_url_file_at(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(content.as_bytes())?;
        // `mode` is masked by umask, so enforce the exact permissions.
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, content)?;
    }
    Ok(())
}

/// Writes the access URL to the first working candidate and returns its path.
///
/// A failed startup is never fatal: when no candidate can be written, an
/// error (token-free) is audited and `None` is returned.
fn write_url_file(explicit: Option<&Path>, content: &str) -> Option<PathBuf> {
    let candidates = match explicit {
        Some(path) => vec![path.to_path_buf()],
        None => default_url_file_candidates(),
    };
    let mut last_error = None;
    for candidate in candidates {
        match write_url_file_at(&candidate, content) {
            Ok(()) => return Some(candidate),
            Err(error) => last_error = Some(error),
        }
    }
    if let Some(error) = last_error {
        audit(&format!("could not write URL file: {error}"));
    }
    None
}

fn resolve_token(configured: &str) -> Result<String, WebHostError> {
    let token = if configured.is_empty() {
        generate_token()
    } else {
        configured.to_owned()
    };
    if valid_token(&token) {
        Ok(token)
    } else {
        Err(WebHostError::InvalidToken(token))
    }
}

fn resolve_session(configured: &str) -> String {
    if configured.is_empty() {
        generate_token()
    } else {
        configured.to_owned()
    }
}

fn valid_token(token: &str) -> bool {
    (8..=128).contains(&token.len())
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '-'))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

// ─────────────────────────────────────────────────────────────────────────────
// Errors
// ─────────────────────────────────────────────────────────────────────────────

/// Errors returned by [`WebHost::start`].
#[derive(Debug)]
pub enum WebHostError {
    /// The loopback listener could not be created.
    Bind(std::io::Error),
    /// The resolved bind address is not loopback.
    NonLoopback(SocketAddr),
    /// The configured token is not accepted by the browser transport.
    InvalidToken(String),
    /// The Tokio runtime or host thread could not be started.
    Runtime(std::io::Error),
}

impl std::fmt::Display for WebHostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bind(_) => write!(f, "failed to bind the web host"),
            Self::NonLoopback(address) => {
                write!(f, "refusing to bind non-loopback address {address}")
            }
            Self::InvalidToken(_) => write!(
                f,
                "invalid web token: expected 8-128 chars of [A-Za-z0-9._~-]"
            ),
            Self::Runtime(_) => write!(f, "failed to start the web host runtime"),
        }
    }
}

impl std::error::Error for WebHostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Bind(error) | Self::Runtime(error) => Some(error),
            Self::NonLoopback(_) | Self::InvalidToken(_) => None,
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Host and bridge
// ─────────────────────────────────────────────────────────────────────────────

/// A running web host. Dropping it shuts the server down.
pub struct WebHost {
    addr: SocketAddr,
    ipv6: Option<SocketAddr>,
    token: String,
    access_url: String,
    url_file: Option<PathBuf>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Owned snapshot of a running host's connection details.
#[derive(Debug, Clone)]
pub struct WebInfo {
    /// The plain loopback URL, e.g. `http://127.0.0.1:7878/`.
    pub url: String,
    /// The URL with the bearer token in the fragment.
    pub access_url: String,
    /// The bearer token clients must present.
    pub token: String,
    /// The file the access URL was written to, when writing succeeded.
    pub url_file: Option<PathBuf>,
}

impl WebHost {
    /// Binds, spawns the host thread and returns once the listener is live.
    ///
    /// # Errors
    /// Returns [`WebHostError`] for a failed bind, a non-loopback address, an
    /// invalid token or a runtime that cannot be started.
    #[allow(clippy::too_many_lines)]
    pub fn start(config: WebConfig) -> Result<(Self, WebBridge), WebHostError> {
        let WebConfig {
            bind,
            token,
            control,
            base_metric,
            desktop: desktop_size,
            session,
            skin,
            max_clients,
            url_file,
        } = config;

        let listener = bind_loopback(bind)?;
        let local = listener.local_addr().map_err(WebHostError::Bind)?;
        // Add an IPv6 loopback sibling when binding an IPv4 loopback address.
        let ipv6_listener = if local.ip().is_loopback() && local.is_ipv4() {
            bind_ipv6_loopback(local.port())
        } else {
            None
        };
        let token = resolve_token(&token)?;
        let session = resolve_session(&session);

        let initial = Arc::new(Frame {
            base_metric,
            desktop: desktop_size,
            wm: WmState::default(),
            layers: Vec::new(),
            cursor: None,
        });
        let (frames, _frames_rx) = watch::channel(Some(Arc::clone(&initial)));
        let lease = Arc::new(Mutex::new(None));
        let clients = Arc::new(AtomicUsize::new(0));
        let desktop = Arc::new(Mutex::new(desktop_size));
        let (input_tx, input_rx) = std::sync::mpsc::channel::<Event>();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let (ready_tx, ready_rx) =
            std::sync::mpsc::channel::<Result<(SocketAddr, Option<SocketAddr>), WebHostError>>();
        let (stop_tx, stop_rx) = watch::channel(false);

        let state = HostState {
            token: token.clone(),
            control,
            base_metric,
            session,
            skin,
            max_clients,
            frames: frames.clone(),
            initial: Arc::clone(&initial),
            input: input_tx,
            clients: Arc::clone(&clients),
            next_client_id: AtomicU64::new(0),
            lease: Arc::clone(&lease),
            controller_tx: broadcast::channel(CONTROLLER_BROADCAST).0,
            desktop: Arc::clone(&desktop),
            stop: stop_tx,
        };

        let thread = std::thread::Builder::new()
            .name("turbo-tui-web".to_owned())
            .spawn(move || {
                run_host(
                    listener,
                    ipv6_listener,
                    ready_tx,
                    shutdown_rx,
                    stop_rx,
                    state,
                );
            })
            .map_err(WebHostError::Runtime)?;

        match ready_rx.recv() {
            Ok(Ok((addr, ipv6))) => {
                let url = format!("http://{addr}/");
                let access_url = format!("{url}#token={token}");
                let written = write_url_file(url_file.as_deref(), &format!("{access_url}\n"));
                Ok((
                    Self {
                        addr,
                        ipv6,
                        token,
                        access_url,
                        url_file: written,
                        shutdown: Some(shutdown_tx),
                        thread: Some(thread),
                    },
                    WebBridge {
                        frames,
                        lease,
                        input: input_rx,
                        desktop,
                        clients,
                    },
                ))
            }
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(WebHostError::Runtime(std::io::Error::other(
                    "web host thread exited before reporting",
                )))
            }
        }
    }

    /// The bound loopback address.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The URL a browser opens, e.g. `http://127.0.0.1:7878/`.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}/", self.addr)
    }

    /// The URL a browser opens with the bearer token in the fragment.
    #[must_use]
    pub fn access_url(&self) -> &str {
        &self.access_url
    }

    /// The IPv6 loopback address the host also listens on, when available.
    #[must_use]
    pub fn ipv6_addr(&self) -> Option<SocketAddr> {
        self.ipv6
    }

    /// The file the access URL was written to, when writing succeeded.
    #[must_use]
    pub fn url_file(&self) -> Option<&Path> {
        self.url_file.as_deref()
    }

    /// Owned snapshot of the host's connection details.
    #[must_use]
    pub fn info(&self) -> WebInfo {
        WebInfo {
            url: self.url(),
            access_url: self.access_url.clone(),
            token: self.token.clone(),
            url_file: self.url_file.clone(),
        }
    }

    /// The bearer token clients must present.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Signals the server thread and waits for it to finish. Idempotent.
    pub fn shutdown(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Some(path) = self.url_file.take() {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => audit(&format!(
                    "could not remove URL file {}: {error}",
                    path.display()
                )),
            }
        }
    }
}

impl Drop for WebHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// UI-thread handle to a running [`WebHost`].
///
/// Holds the receiving end of the input channel, so it is not `Clone`.
pub struct WebBridge {
    frames: watch::Sender<Option<Arc<Frame>>>,
    lease: Arc<Mutex<Option<Lease>>>,
    input: std::sync::mpsc::Receiver<Event>,
    desktop: Arc<Mutex<CellSize>>,
    clients: Arc<AtomicUsize>,
}

impl WebBridge {
    /// Publishes a frame to every connection (latest-frame-wins).
    ///
    /// The controller lease is stamped into `frame.wm.controller` before the
    /// frame reaches any client. This never blocks the UI thread.
    pub fn publish(&self, mut frame: Frame) {
        frame.wm.controller = controller_of(&self.lease);
        self.frames.send_replace(Some(Arc::new(frame)));
    }

    /// Drains mapped browser input since the last call.
    #[must_use]
    pub fn drain_input(&self) -> Vec<Event> {
        self.input.try_iter().collect()
    }

    /// Updates the desktop size announced to new and resyncing clients.
    pub fn set_desktop(&self, cols: u16, rows: u16) {
        *self
            .desktop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = CellSize { cols, rows };
    }

    /// The current controller lease holder, if any.
    #[must_use]
    pub fn controller(&self) -> Option<u64> {
        controller_of(&self.lease)
    }

    /// Number of currently connected clients.
    #[must_use]
    pub fn clients(&self) -> usize {
        self.clients.load(Ordering::Relaxed)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Shared state
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
struct Lease {
    holder: u64,
    since: u64,
}

#[derive(Debug, Clone, Copy)]
struct ControllerChange {
    holder: Option<u64>,
    since: u64,
}

struct HostState {
    token: String,
    control: bool,
    base_metric: BaseMetric,
    session: String,
    skin: Option<serde_json::Value>,
    max_clients: usize,
    frames: watch::Sender<Option<Arc<Frame>>>,
    initial: Arc<Frame>,
    input: std::sync::mpsc::Sender<Event>,
    clients: Arc<AtomicUsize>,
    next_client_id: AtomicU64,
    lease: Arc<Mutex<Option<Lease>>>,
    controller_tx: broadcast::Sender<ControllerChange>,
    desktop: Arc<Mutex<CellSize>>,
    stop: watch::Sender<bool>,
}

/// Returns the newest frame with the current controller lease stamped in.
///
/// `publish` stamps every frame, but a lease can change between publishes; a
/// fresh snapshot and a resync must still report the live holder.
fn stamped_frame(state: &HostState) -> Frame {
    let newest = state
        .frames
        .borrow()
        .clone()
        .unwrap_or_else(|| Arc::clone(&state.initial));
    let mut frame = (*newest).clone();
    frame.wm.controller = controller_of(&state.lease);
    frame
}

fn controller_of(lease: &Mutex<Option<Lease>>) -> Option<u64> {
    lease
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|lease| lease.holder)
}

fn try_acquire(state: &HostState, id: u64) -> Option<Lease> {
    if !state.control {
        return None;
    }
    let mut lease = state
        .lease
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if lease.is_some() {
        return None;
    }
    let acquired = Lease {
        holder: id,
        since: now_ms(),
    };
    *lease = Some(acquired);
    Some(acquired)
}

fn release_lease(state: &HostState, id: u64) {
    let released = {
        let mut lease = state
            .lease
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if lease.as_ref().is_some_and(|lease| lease.holder == id) {
            *lease = None;
            true
        } else {
            false
        }
    };
    if released {
        let _ = state.controller_tx.send(ControllerChange {
            holder: None,
            since: now_ms(),
        });
        audit("controller released");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Server thread
// ─────────────────────────────────────────────────────────────────────────────

fn run_host(
    listener: std::net::TcpListener,
    ipv6_listener: Option<std::net::TcpListener>,
    ready: std::sync::mpsc::Sender<Result<(SocketAddr, Option<SocketAddr>), WebHostError>>,
    shutdown: oneshot::Receiver<()>,
    stop_rx: watch::Receiver<bool>,
    state: HostState,
) {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(WebHostError::Runtime(error)));
            return;
        }
    };

    runtime.block_on(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => listener,
            Err(error) => {
                let _ = ready.send(Err(WebHostError::Bind(error)));
                return;
            }
        };
        let local = match listener.local_addr() {
            Ok(local) => local,
            Err(error) => {
                let _ = ready.send(Err(WebHostError::Bind(error)));
                return;
            }
        };
        // The IPv6 sibling is best-effort; a failure never aborts startup.
        let ipv6 = ipv6_listener.and_then(|listener| {
            let listener = tokio::net::TcpListener::from_std(listener).ok()?;
            listener.local_addr().ok().map(|addr| (listener, addr))
        });
        let ipv6_addr = ipv6.as_ref().map(|(_, addr)| *addr);

        let stop_tx = state.stop.clone();
        let state = Arc::new(state);
        let app = router(Arc::clone(&state));
        let _ = ready.send(Ok((local, ipv6_addr)));
        audit(&format!("listening on http://{local}/"));
        if let Some(addr) = ipv6_addr {
            audit(&format!("also listening on http://{addr}/"));
        }

        let shutdown_task = tokio::spawn(async move {
            let _ = shutdown.await;
            let _ = stop_tx.send(true);
        });

        let graceful = {
            let mut stop = stop_rx.clone();
            async move {
                while !*stop.borrow() {
                    if stop.changed().await.is_err() {
                        break;
                    }
                }
            }
        };

        // Each `axum::serve` needs its own graceful-shutdown future.
        let graceful_ipv6 = {
            let mut stop = stop_rx.clone();
            async move {
                while !*stop.borrow() {
                    if stop.changed().await.is_err() {
                        break;
                    }
                }
            }
        };

        // After a shutdown request, give open connections `SHUTDOWN_GRACE` to
        // finish; then stop waiting so `WebHost::shutdown` cannot block forever
        // on a stuck WebSocket (which would leave the terminal in raw mode).
        let hard_stop = async move {
            let mut stop = stop_rx;
            while !*stop.borrow() {
                if stop.changed().await.is_err() {
                    return;
                }
            }
            tokio::time::sleep(SHUTDOWN_GRACE).await;
        };

        let ipv6_task = ipv6.map(|(listener, _)| {
            let app = app.clone();
            tokio::spawn(async move {
                let _ = axum::serve(listener, app)
                    .with_graceful_shutdown(graceful_ipv6)
                    .await;
            })
        });

        let serve = axum::serve(listener, app).with_graceful_shutdown(graceful);
        tokio::select! {
            result = serve => {
                if let Err(error) = result {
                    audit(&format!("server error: {error}"));
                }
            }
            () = hard_stop => {
                audit("graceful shutdown timed out; forcing stop");
            }
        }
        if let Some(task) = ipv6_task {
            task.abort();
        }
        shutdown_task.abort();
        audit("server stopped");
    });
}

fn router(state: Arc<HostState>) -> Router {
    Router::new()
        .route("/", get(index_html))
        .route("/client.js", get(client_js))
        .route("/style.css", get(style_css))
        .route("/healthz", get(healthz))
        .route("/ws", get(ws_handler))
        .with_state(state)
}

// ─────────────────────────────────────────────────────────────────────────────
// HTTP assets
// ─────────────────────────────────────────────────────────────────────────────

fn with_security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    response
}

fn asset(body: &'static [u8], content_type: &'static str, cache: &'static str) -> Response {
    let mut response = Response::new(axum::body::Body::from(body));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    let mut response = with_security_headers(response);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}

/// Returns the rewritten `index.html` whose asset URLs carry the version hash.
fn index_body() -> &'static [u8] {
    static REWRITTEN: OnceLock<Vec<u8>> = OnceLock::new();
    REWRITTEN.get_or_init(|| {
        let version = asset_version();
        let html = String::from_utf8_lossy(INDEX_HTML);
        html.replace("/client.js", &format!("/client.js?v={version}"))
            .replace("/style.css", &format!("/style.css?v={version}"))
            .into_bytes()
    })
}

/// Cache policy for an asset request: immutable only for the live version.
fn cache_for_query(query: Option<&str>) -> &'static str {
    let Some(query) = query else {
        return "no-store";
    };
    let version = asset_version();
    let matches_version = query
        .split('&')
        .any(|pair| pair.strip_prefix("v=") == Some(version));
    if matches_version {
        IMMUTABLE_CACHE
    } else {
        "no-store"
    }
}

async fn index_html() -> Response {
    asset(index_body(), "text/html; charset=utf-8", "no-store")
}

async fn client_js(request: Request) -> Response {
    asset(
        CLIENT_JS,
        "text/javascript; charset=utf-8",
        cache_for_query(request.uri().query()),
    )
}

async fn style_css(request: Request) -> Response {
    asset(
        STYLE_CSS,
        "text/css; charset=utf-8",
        cache_for_query(request.uri().query()),
    )
}

async fn healthz() -> Response {
    let mut response = Response::new(axum::body::Body::from("ok"));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    with_security_headers(response)
}

fn json_error(status: StatusCode, body: &'static str) -> Response {
    let mut response = (status, body).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    with_security_headers(response)
}

fn audit(line: &str) {
    eprintln!("[web] {line}");
}

// ─────────────────────────────────────────────────────────────────────────────
// Authentication and origin
// ─────────────────────────────────────────────────────────────────────────────

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    if let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    {
        let mut parts = value.trim().splitn(2, ' ');
        if parts
            .next()
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("bearer"))
        {
            if let Some(candidate) = parts.next() {
                if tokens_equal(candidate.trim(), token) {
                    return true;
                }
            }
        }
    }
    if let Some(value) = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|value| value.to_str().ok())
    {
        for protocol in value.split(',') {
            if let Some(candidate) = protocol.trim().strip_prefix("token.") {
                if tokens_equal(candidate, token) {
                    return true;
                }
            }
        }
    }
    false
}

fn reserve_slot(counter: &AtomicUsize, max: usize) -> bool {
    counter
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            (current < max).then_some(current + 1)
        })
        .is_ok()
}

/// Decrements the client counter exactly once when a connection ends.
struct ClientSlot {
    clients: Arc<AtomicUsize>,
}

impl Drop for ClientSlot {
    fn drop(&mut self) {
        self.clients.fetch_sub(1, Ordering::AcqRel);
    }
}

async fn ws_handler(
    State(state): State<Arc<HostState>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    if !origin_allowed(origin) {
        audit(&format!("rejected foreign origin {origin:?}"));
        return json_error(StatusCode::FORBIDDEN, r#"{"error":"forbidden_origin"}"#);
    }
    if !authorized(&headers, &state.token) {
        audit("rejected unauthorized upgrade");
        return json_error(StatusCode::UNAUTHORIZED, r#"{"error":"unauthorized"}"#);
    }
    if !reserve_slot(&state.clients, state.max_clients) {
        audit("rejected connection: max clients reached");
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            r#"{"error":"too_many_clients"}"#,
        );
    }

    let slot = ClientSlot {
        clients: Arc::clone(&state.clients),
    };
    let id = state.next_client_id.fetch_add(1, Ordering::AcqRel) + 1;
    ws.max_frame_size(MAX_CLIENT_MESSAGE)
        .protocols([SUBPROTOCOL])
        .on_upgrade(move |socket| async move {
            run_client(state, socket, id).await;
            drop(slot);
        })
}

// ─────────────────────────────────────────────────────────────────────────────
// Connection loop
// ─────────────────────────────────────────────────────────────────────────────

/// Acquires the lease, sends `welcome` (seq 0) and the first `snapshot`.
///
/// Returns the per-connection engine and the granted role, or `None` when the
/// socket failed; the caller releases any lease it acquired.
async fn handshake(
    state: &HostState,
    socket: &mut WebSocket,
    id: u64,
) -> Option<(DiffEngine, Role)> {
    let acquired = try_acquire(state, id);
    let role = if acquired.is_some() {
        Role::Controller
    } else {
        Role::Viewer
    };
    if let Some(lease) = acquired {
        audit(&format!("client {id} holds the controller lease"));
        let _ = state.controller_tx.send(ControllerChange {
            holder: Some(lease.holder),
            since: lease.since,
        });
    }

    let desktop = *state
        .desktop
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let welcome = ServerMessage::new(
        0,
        ServerKind::Welcome {
            schema_version: SCHEMA_VERSION,
            session: state.session.clone(),
            role,
            capabilities: CAPABILITIES
                .iter()
                .map(|capability| (*capability).to_owned())
                .collect(),
            renderer: RendererKind::Cell,
            base_metric: state.base_metric,
            desktop,
            controller: controller_of(&state.lease),
            client: Some(id),
        },
    );

    let mut engine = DiffEngine::new();
    engine.set_skin(state.skin.clone());

    let timing = std::env::var_os("TURBO_TUI_WEB_TIMING").is_some();

    let welcome_start = Instant::now();
    let sent_welcome = send_server(socket, &welcome).await;
    let welcome_micros = welcome_start.elapsed().as_micros();
    if !sent_welcome {
        return None;
    }

    let snapshot_start = Instant::now();
    let newest = stamped_frame(state);
    let messages = engine.diff(&newest);
    // Extra encode only for the byte count, and only when timing is enabled.
    let snapshot_bytes = timing.then(|| {
        messages
            .iter()
            .map(|message| message.encode().map_or(0, |text| text.len()))
            .sum::<usize>()
    });
    let sent_snapshot = send_messages(socket, messages).await;
    let snapshot_micros = snapshot_start.elapsed().as_micros();
    if !sent_snapshot {
        return None;
    }
    if let Some(bytes) = snapshot_bytes {
        audit(&format!(
            "handshake client {id}: welcome {welcome_micros}µs, \
             snapshot diff+encode {snapshot_micros}µs, {bytes} bytes"
        ));
    }

    Some((engine, role))
}

async fn run_client(state: Arc<HostState>, mut socket: WebSocket, id: u64) {
    audit(&format!("client {id} connected"));
    let mut controller_rx = state.controller_tx.subscribe();
    let Some((mut engine, role)) = handshake(&state, &mut socket, id).await else {
        release_lease(&state, id);
        return;
    };

    let mut frames = state.frames.subscribe();
    let mut stop = state.stop.subscribe();
    let mut read_only_audited = false;
    let mut limiter = RateLimiter::new();

    loop {
        if *stop.borrow() {
            break;
        }
        tokio::select! {
            maybe = socket.recv() => {
                match maybe {
                    Some(Ok(message)) => {
                        if matches!(&message, Message::Close(_)) {
                            break;
                        }
                        if let Ok(text) = message.to_text() {
                            let keep_going = handle_client_text(
                                &mut socket,
                                &mut engine,
                                &state,
                                role,
                                &mut read_only_audited,
                                &mut limiter,
                                text,
                            )
                            .await;
                            if !keep_going {
                                break;
                            }
                        }
                    }
                    Some(Err(_)) | None => break,
                }
            }
            changed = frames.changed() => {
                if changed.is_err() {
                    break;
                }
                let newest = frames.borrow().clone();
                if let Some(frame) = newest {
                    if !send_messages(&mut socket, engine.diff(frame.as_ref())).await {
                        break;
                    }
                }
            }
            change = controller_rx.recv() => {
                match change {
                    Ok(change) => {
                        let message = engine.message(ServerKind::Controller {
                            holder: change.holder,
                            since: change.since,
                        });
                        if !send_server(&mut socket, &message).await {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let message = engine.message(ServerKind::Controller {
                            holder: controller_of(&state.lease),
                            since: now_ms(),
                        });
                        if !send_server(&mut socket, &message).await {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = stop.changed() => break,
        }
    }

    release_lease(&state, id);
    audit(&format!("client {id} disconnected"));
}

async fn handle_client_text(
    socket: &mut WebSocket,
    engine: &mut DiffEngine,
    state: &HostState,
    role: Role,
    read_only_audited: &mut bool,
    limiter: &mut RateLimiter,
    text: &str,
) -> bool {
    if text.len() > MAX_CLIENT_MESSAGE {
        audit("client message rejected: too large");
        return fatal(socket, engine, "too_large", "message exceeds 64 KiB").await;
    }
    if !limiter.allow() {
        audit("client message rejected: rate limit");
        return fatal(
            socket,
            engine,
            "rate_limited",
            "more than 200 messages per second",
        )
        .await;
    }
    let Ok(message) = ClientMessage::decode(text) else {
        return notice(
            socket,
            engine,
            "bad_message",
            "message is not valid protocol JSON",
        )
        .await;
    };

    match message.kind {
        ClientKind::Input { events } => {
            if events.len() > MAX_EVENTS_PER_MESSAGE {
                return fatal(
                    socket,
                    engine,
                    "too_many_events",
                    "more than 512 events in one message",
                )
                .await;
            }
            if role != Role::Controller {
                if !*read_only_audited {
                    *read_only_audited = true;
                    audit("viewer input rejected (read-only)");
                }
                return notice(socket, engine, "read_only", "client is a read-only viewer").await;
            }
            for event in input::map_events(&events, state.base_metric) {
                if state.input.send(event).is_err() {
                    return false;
                }
            }
            true
        }
        ClientKind::Ping { t } => {
            let message = engine.message(ServerKind::Pong { t });
            send_server(socket, &message).await
        }
        ClientKind::ResyncRequest { .. } => {
            let newest = stamped_frame(state);
            send_messages(socket, engine.resync(&newest, "client request")).await
        }
        // ClientInfo, Resize and Ack are hints; they never change authority.
        _ => true,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Outbound helpers
// ─────────────────────────────────────────────────────────────────────────────

async fn send_server(socket: &mut WebSocket, message: &ServerMessage) -> bool {
    let Ok(text) = message.encode() else {
        audit("failed to encode a server message");
        return false;
    };
    socket.send(Message::Text(text.into())).await.is_ok()
}

async fn send_messages(socket: &mut WebSocket, messages: Vec<ServerMessage>) -> bool {
    for message in messages {
        if !send_server(socket, &message).await {
            return false;
        }
    }
    true
}

async fn notice(
    socket: &mut WebSocket,
    engine: &mut DiffEngine,
    code: &str,
    message: &str,
) -> bool {
    let message = engine.message(ServerKind::Error {
        code: code.to_owned(),
        message: message.to_owned(),
        fatal: false,
    });
    send_server(socket, &message).await
}

async fn fatal(socket: &mut WebSocket, engine: &mut DiffEngine, code: &str, message: &str) -> bool {
    let message = engine.message(ServerKind::Error {
        code: code.to_owned(),
        message: message.to_owned(),
        fatal: true,
    });
    let _ = send_server(socket, &message).await;
    let _ = socket.send(Message::Close(None)).await;
    false
}

// ─────────────────────────────────────────────────────────────────────────────
// Rate limiting
// ─────────────────────────────────────────────────────────────────────────────

struct RateLimiter {
    window: Instant,
    count: u32,
}

impl RateLimiter {
    fn new() -> Self {
        Self {
            window: Instant::now(),
            count: 0,
        }
    }

    fn allow(&mut self) -> bool {
        let now = Instant::now();
        if now.duration_since(self.window) >= Duration::from_secs(1) {
            self.window = now;
            self.count = 0;
        }
        self.count = self.count.saturating_add(1);
        self.count <= MAX_MESSAGES_PER_SECOND
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_token_is_32_lowercase_hex_and_unique() {
        let first = generate_token();
        let second = generate_token();
        assert_eq!(first.len(), 32);
        assert!(first
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)));
        assert_ne!(first, second);
    }

    #[test]
    fn test_tokens_equal_matches_and_handles_lengths() {
        assert!(tokens_equal("same-token", "same-token"));
        assert!(!tokens_equal("same-token", "same-tokeN"));
        assert!(!tokens_equal("short", "much-longer-token"));
        assert!(!tokens_equal("", "non-empty"));
        assert!(!tokens_equal("non-empty", ""));
        assert!(tokens_equal("", ""));
    }

    #[test]
    fn test_origin_allowed_matrix() {
        assert!(origin_allowed(None));
        assert!(origin_allowed(Some("http://127.0.0.1:7878")));
        assert!(origin_allowed(Some("http://localhost:3000")));
        assert!(origin_allowed(Some("https://[::1]:9")));
        assert!(origin_allowed(Some("http://localhost")));
        // Scheme and host matching is case-insensitive.
        assert!(origin_allowed(Some("HTTP://LOCALHOST:1234")));
        assert!(origin_allowed(Some("HtTpS://127.0.0.1")));
        // Full-form IPv6 loopback is accepted next to the compressed form.
        assert!(origin_allowed(Some("http://[0:0:0:0:0:0:0:1]:7878")));
        assert!(origin_allowed(Some("http://[0:0:0:0:0:0:0:1]")));
        // Reject foreign hosts, look-alikes, userinfo, schemes and garbage.
        assert!(!origin_allowed(Some("http://evil.example")));
        assert!(!origin_allowed(Some("http://localhost.evil.com")));
        assert!(!origin_allowed(Some("http://evil@localhost")));
        assert!(!origin_allowed(Some("https://localhost:abc")));
        assert!(!origin_allowed(Some("file:///etc/passwd")));
        assert!(!origin_allowed(Some("definitely not an origin")));
        assert!(!origin_allowed(Some("http://127.0.0.1/path")));
        assert!(!origin_allowed(Some("http://[::2]:7878")));
        assert!(!origin_allowed(Some("")));
    }

    #[test]
    fn test_host_starts_on_loopback_and_serves_healthz() {
        let (mut host, _bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");
        assert!(host.addr().ip().is_loopback());
        assert!(host.url().contains(&host.addr().port().to_string()));
        assert_eq!(host.url(), format!("http://{}/", host.addr()));

        let response = get_healthz(host.addr());
        assert!(
            response.starts_with("HTTP/1.1 200"),
            "unexpected response: {response}"
        );
        assert!(response.contains("ok"));
        let headers = response.to_ascii_lowercase();
        assert!(
            headers.contains("content-security-policy:"),
            "healthz must carry the CSP: {response}"
        );
        assert!(
            headers.contains("cache-control: no-store"),
            "healthz must not be cached: {response}"
        );

        host.shutdown();
        host.shutdown();
    }

    #[test]
    fn test_non_loopback_bind_is_refused() {
        let config = WebConfig {
            bind: SocketAddr::from(([0, 0, 0, 0], 0)),
            ..WebConfig::default()
        };
        assert!(matches!(
            WebHost::start(config),
            Err(WebHostError::NonLoopback(_))
        ));
    }

    #[test]
    fn test_invalid_tokens_are_refused() {
        for token in ["with space", "short"] {
            let config = WebConfig::localhost(0).with_token(token);
            assert!(
                matches!(WebHost::start(config), Err(WebHostError::InvalidToken(_))),
                "token {token:?} should be rejected"
            );
        }
    }

    #[test]
    fn test_fnv1a_64_known_vectors() {
        assert_eq!(fnv1a_64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a_64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a_64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn test_access_url_uses_ipv4_loopback_and_token_fragment() {
        let (mut host, _bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");
        assert!(host.url().contains("127.0.0.1"));
        assert!(!host.url().contains("localhost"));
        assert!(host.access_url().starts_with(&host.url()));
        assert!(host
            .access_url()
            .ends_with(&format!("#token={}", host.token())));

        let info = host.info();
        assert_eq!(info.url, host.url());
        assert_eq!(info.access_url, host.access_url());
        assert_eq!(info.token, host.token());
        assert_eq!(
            info.url_file,
            host.url_file().map(std::path::Path::to_path_buf)
        );

        host.shutdown();
    }

    #[test]
    fn test_url_file_written_mode_0600_and_removed_on_shutdown() {
        let path = std::env::temp_dir().join(format!(
            "turbo-tui-web-{}-{}.url",
            std::process::id(),
            generate_token()
        ));
        let config = WebConfig::localhost(0).with_url_file(Some(path.clone()));
        let (mut host, _bridge) = WebHost::start(config).expect("host starts");

        assert_eq!(host.url_file(), Some(path.as_path()));
        assert!(path.exists(), "URL file must exist while the host runs");
        let content = std::fs::read_to_string(&path).expect("read URL file");
        assert!(content.starts_with("http://127.0.0.1:"));
        assert!(content.contains(&format!("#token={}", host.token())));
        assert_eq!(content, format!("{}\n", host.access_url()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("stat URL file")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "URL file must be owner-only");
        }

        host.shutdown();
        host.shutdown();
        assert!(!path.exists(), "URL file must be removed on shutdown");
    }

    #[test]
    fn test_loopback_bind_also_listens_on_ipv6() {
        let (mut host, _bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");
        match host.ipv6_addr() {
            Some(addr) => {
                assert!(addr.ip().is_loopback(), "IPv6 sibling must be loopback");
                let response = http_get(addr, "/healthz");
                assert!(
                    response.starts_with("HTTP/1.1 200"),
                    "IPv6 sibling did not answer: {response}"
                );
            }
            None => eprintln!("IPv6 loopback unavailable; IPv6 listener test skipped"),
        }
        host.shutdown();
    }

    #[test]
    fn test_asset_cache_headers_are_immutable_for_hashed_urls() {
        let (mut host, _bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");
        let index = http_get(host.addr(), "/");
        assert!(
            index
                .to_ascii_lowercase()
                .contains("cache-control: no-store"),
            "index must not be cached: {index}"
        );

        let js_url = extract_asset_url(&index, "/client.js").expect("hashed client.js URL");
        let css_url = extract_asset_url(&index, "/style.css").expect("hashed style.css URL");
        assert_ne!(js_url, "/client.js");
        assert_ne!(css_url, "/style.css");

        let hashed_js = http_get(host.addr(), &js_url).to_ascii_lowercase();
        assert!(hashed_js.contains("cache-control: public, max-age=31536000, immutable"));
        let plain_js = http_get(host.addr(), "/client.js").to_ascii_lowercase();
        assert!(plain_js.contains("cache-control: no-store"));

        let hashed_css = http_get(host.addr(), &css_url).to_ascii_lowercase();
        assert!(hashed_css.contains("cache-control: public, max-age=31536000, immutable"));
        let plain_css = http_get(host.addr(), "/style.css").to_ascii_lowercase();
        assert!(plain_css.contains("cache-control: no-store"));

        host.shutdown();
    }

    fn http_get(addr: SocketAddr, path: &str) -> String {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(addr).expect("connect");
        stream
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .expect("write request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read response");
        response
    }

    fn get_healthz(addr: SocketAddr) -> String {
        http_get(addr, "/healthz")
    }

    /// Extracts a `base?v=...` path from the HTML, up to the closing quote.
    fn extract_asset_url(html: &str, base: &str) -> Option<String> {
        let needle = format!("{base}?v=");
        let start = html.find(&needle)?;
        let end = html[start..].find('"')? + start;
        Some(html[start..end].to_owned())
    }
}
