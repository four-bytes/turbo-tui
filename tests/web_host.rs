//! End-to-end integration tests for the local web host (#43).
//!
//! Exercises the loopback axum server and the `turbo-tui.v1` WebSocket
//! protocol: token and origin authentication, the welcome/snapshot handshake,
//! viewer read-only rejection, bidirectional drag (browser input becomes app
//! state, app state becomes a browser frame), resync, controller lease
//! transfer, the bytes-per-action measurement from #42 addendum point 11, and
//! the static asset headers.

#![cfg(feature = "web")]

use std::collections::BTreeSet;
use std::net::{SocketAddr, TcpStream};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crossterm::event::{MouseButton, MouseEventKind};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream as TokioTcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::http::header;
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use turbo_tui::application::Application;
use turbo_tui::core::Rect;
use turbo_tui::input_line::InputLine;
use turbo_tui::theme::{self, Theme};
use turbo_tui::view::{Event, EventKind};
use turbo_tui::web::host::{WebBridge, WebConfig, WebHost};
use turbo_tui::web::protocol::{
    BaseMetric, CellPos, CellRect, ClientInputEvent, ClientKind, ClientMessage, Frame, KeyCodeWire,
    Pointer, PointerButton, Role, ServerKind, ServerMessage, WireOffset, SUBPROTOCOL,
};
use turbo_tui::window::Window;

/// Hard upper bound for any single protocol step, so a hang is a failure.
const TIMEOUT: Duration = Duration::from_secs(5);
/// Idle window used to decide that a burst of frames is complete.
const IDLE: Duration = Duration::from_millis(300);
/// Upper bound for a shutdown that has to force-close an open WebSocket.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(6);

type Ws = WebSocketStream<MaybeTlsStream<TokioTcpStream>>;

/// Serialises tests that mutate the process-wide theme registry.
///
/// `theme::set` writes shared state, so parallel tests that build an
/// `Application` must not overlap. A Tokio mutex is used because the guard is
/// held across `.await` points and never poisons on a panicking test.
fn theme_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

// ─────────────────────────────────────────────────────────────────────────────
// Transport helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Opens a WebSocket to the host, authenticating through the subprotocol.
///
/// An empty `token` sends only the subprotocol name (the "missing token" case);
/// a non-empty one appends `token.<token>`.
async fn connect(
    host: &WebHost,
    token: &str,
    origin: Option<&str>,
) -> Result<Ws, tungstenite::Error> {
    let url = format!("ws://{}/ws", host.addr());
    let mut request = url.into_client_request()?;
    let protocols = if token.is_empty() {
        SUBPROTOCOL.to_owned()
    } else {
        format!("{SUBPROTOCOL}, token.{token}")
    };
    request.headers_mut().insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        protocols.parse().expect("valid subprotocol header"),
    );
    if let Some(origin) = origin {
        request
            .headers_mut()
            .insert(header::ORIGIN, origin.parse().expect("valid origin header"));
    }
    connect_async(request)
        .await
        .map(|(stream, _response)| stream)
}

/// Reads the next protocol message, skipping control frames.
async fn next_message(ws: &mut Ws) -> ServerMessage {
    loop {
        let frame = timeout(TIMEOUT, ws.next())
            .await
            .expect("timed out waiting for a server message")
            .expect("connection closed before a server message arrived")
            .expect("websocket error while waiting for a server message");
        match frame {
            Message::Text(text) => {
                return ServerMessage::decode(text.as_str())
                    .expect("server sent a frame that is not protocol v1 JSON");
            }
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("unexpected non-text frame: {other:?}"),
        }
    }
}

/// Reads the next message that is not a controller-lease notice.
async fn next_non_controller(ws: &mut Ws) -> ServerMessage {
    loop {
        let message = next_message(ws).await;
        if !matches!(message.kind, ServerKind::Controller { .. }) {
            return message;
        }
    }
}

/// Sends one client message as a text frame.
async fn send(ws: &mut Ws, message: &ClientMessage) {
    let text = message.encode().expect("encode client message");
    ws.send(Message::Text(text.into()))
        .await
        .expect("send client message");
}

/// Drains text frames until the socket has been idle for [`IDLE`].
async fn drain_text_frames(ws: &mut Ws) -> Vec<(usize, ServerMessage)> {
    let mut frames = Vec::new();
    loop {
        match timeout(IDLE, ws.next()).await {
            Err(_) | Ok(None) => break,
            Ok(Some(Err(error))) => panic!("websocket error while draining: {error}"),
            Ok(Some(Ok(Message::Text(text)))) => {
                let bytes = text.len();
                let message =
                    ServerMessage::decode(text.as_str()).expect("drained server frame decodes");
                frames.push((bytes, message));
            }
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            Ok(Some(Ok(other))) => panic!("unexpected frame while draining: {other:?}"),
        }
    }
    frames
}

/// Asserts that an upgrade attempt failed with the expected HTTP status.
fn assert_http_status(result: Result<Ws, tungstenite::Error>, expected: u16) {
    match result {
        Err(tungstenite::Error::Http(response)) => {
            assert_eq!(
                response.status().as_u16(),
                expected,
                "unexpected upgrade status"
            );
        }
        Err(other) => panic!("expected an HTTP {expected} error, got {other}"),
        Ok(_) => panic!("expected an HTTP {expected} error, got a successful upgrade"),
    }
}

/// Performs a blocking HTTP/1.1 GET and returns the raw response text.
fn http_get(addr: SocketAddr, path: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = TcpStream::connect(addr).expect("connect to the host");
    let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).expect("write request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read response");
    response
}

// ─────────────────────────────────────────────────────────────────────────────
// Application helpers
// ─────────────────────────────────────────────────────────────────────────────

/// A bare application on an `80x24` desktop with one window at
/// `(10, 4, 60, 20)`.
fn test_app() -> Application {
    app_with_screen(Rect::new(0, 0, 80, 24))
}

/// A bare application on `screen` with one window at `(10, 4, 60, 20)`.
fn app_with_screen(screen: Rect) -> Application {
    theme::set(Theme::turbo_vision());
    let mut app = Application::new(screen);
    app.add_window(Window::new(Rect::new(10, 4, 60, 20), "Test"));
    app
}

/// Records the current application state as a protocol frame.
fn record(app: &mut Application) -> Frame {
    app.record_frame(BaseMetric::default())
}

/// Polls the bridge for at least `want` mapped events.
async fn collect_input(bridge: &WebBridge, want: usize) -> Vec<Event> {
    let mut collected = Vec::new();
    for _ in 0..20 {
        collected.extend(bridge.drain_input());
        if collected.len() >= want {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    collected
}

fn pointer(x: u16, y: u16) -> Pointer {
    Pointer {
        cell: CellPos { x, y },
        offset: WireOffset { x: 0, y: 0 },
    }
}

fn pointer_down(x: u16, y: u16) -> ClientInputEvent {
    ClientInputEvent::PointerDown {
        interaction: "c-test".to_owned(),
        pointer: pointer(x, y),
        button: PointerButton::Left,
        modifiers: Vec::new(),
    }
}

fn pointer_move(x: u16, y: u16) -> ClientInputEvent {
    ClientInputEvent::PointerMove {
        interaction: "c-test".to_owned(),
        pointer: pointer(x, y),
        buttons: vec![PointerButton::Left],
        modifiers: Vec::new(),
    }
}

fn pointer_up(x: u16, y: u16) -> ClientInputEvent {
    ClientInputEvent::PointerUp {
        interaction: "c-test".to_owned(),
        pointer: pointer(x, y),
        button: PointerButton::Left,
        modifiers: Vec::new(),
    }
}

fn key_event(ch: char) -> ClientInputEvent {
    ClientInputEvent::Key {
        code: KeyCodeWire::Char { ch },
        text: Some(ch.to_string()),
        modifiers: Vec::new(),
    }
}

/// Asserts that `event` is the expected mouse event at the given cell.
fn assert_mouse(event: &Event, expected: MouseEventKind, column: u16, row: u16) {
    match &event.kind {
        EventKind::Mouse(mouse) => {
            assert_eq!(mouse.kind, expected, "unexpected mouse event kind");
            assert_eq!(
                (mouse.column, mouse.row),
                (column, row),
                "unexpected mouse position"
            );
        }
        other => panic!("expected a mouse event, got {other:?}"),
    }
}

/// Waits until the browser has both the window manager state and the window
/// layer for the first published application frame.
async fn await_initial_window(ws: &mut Ws, window_id: u64, expected: CellRect) {
    let mut wm_seen = false;
    let mut layer_seen = false;
    for _ in 0..10 {
        if wm_seen && layer_seen {
            return;
        }
        match next_non_controller(ws).await.kind {
            ServerKind::Wm { windows, .. } => {
                assert_eq!(windows[0].bounds, expected, "wrong initial bounds");
                wm_seen = true;
            }
            ServerKind::Layer { layer } if layer.id == window_id => layer_seen = true,
            _ => {}
        }
    }
    panic!("did not receive both the wm and the window layer for {window_id}");
}

/// Waits until the browser sees the moved window, as `wm` bounds or a layer
/// origin.
async fn await_moved_window(ws: &mut Ws, window_id: u64, expected: CellRect) {
    for _ in 0..10 {
        match next_non_controller(ws).await.kind {
            ServerKind::Wm { windows, .. } if windows[0].bounds == expected => return,
            ServerKind::Layer { layer }
                if layer.id == window_id
                    && layer.origin.cell.x == expected.x
                    && layer.origin.cell.y == expected.y =>
            {
                return;
            }
            _ => {}
        }
    }
    panic!("the browser never received the moved window state");
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn test_ws_rejects_missing_and_wrong_token() {
    let (host, _bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");

    assert_http_status(connect(&host, "", None).await, 401);
    assert_http_status(connect(&host, "deadbeefdeadbeef", None).await, 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_ws_rejects_foreign_origin() {
    let (host, _bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");
    let token = host.token().to_owned();

    assert_http_status(
        connect(&host, &token, Some("http://evil.example")).await,
        403,
    );

    let mut ws = connect(&host, &token, Some("http://127.0.0.1:7878"))
        .await
        .expect("a loopback origin is accepted");
    let welcome = next_message(&mut ws).await;
    assert!(
        matches!(welcome.kind, ServerKind::Welcome { .. }),
        "expected a welcome on the accepted origin"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_shutdown_returns_with_open_websocket() {
    let (mut host, _bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");
    let token = host.token().to_owned();
    let mut ws = connect(&host, &token, None).await.expect("viewer connects");
    let _welcome = next_message(&mut ws).await;
    let _snapshot = next_message(&mut ws).await;

    // `shutdown()` blocks while joining the host thread, so run it off the
    // async workers and require it to finish even with a live WebSocket.
    let started = Instant::now();
    let join = tokio::task::spawn_blocking(move || host.shutdown());
    timeout(SHUTDOWN_TIMEOUT, join)
        .await
        .expect("shutdown must return with an open WebSocket")
        .expect("the shutdown task must not panic");
    assert!(
        started.elapsed() < SHUTDOWN_TIMEOUT,
        "shutdown took {:?}",
        started.elapsed()
    );

    drop(ws);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_ws_welcome_then_snapshot() {
    let config = WebConfig::localhost(0).with_desktop(80, 24);
    let desktop = config.desktop;
    let (host, _bridge) = WebHost::start(config).expect("host starts");
    let token = host.token().to_owned();

    let mut ws = connect(&host, &token, None).await.expect("viewer connects");

    let welcome = next_message(&mut ws).await;
    assert_eq!(welcome.seq, 0, "welcome is always sequence zero");
    assert_eq!(welcome.protocol, 1);
    match &welcome.kind {
        ServerKind::Welcome {
            role,
            client,
            controller,
            desktop: announced,
            ..
        } => {
            assert_eq!(*role, Role::Viewer);
            assert_eq!(*client, Some(1), "each connection learns its own id");
            assert_eq!(*controller, None, "no controller without the lease");
            assert_eq!(*announced, desktop, "desktop matches the config");
        }
        other => panic!("expected a welcome, got {other:?}"),
    }

    let snapshot = next_message(&mut ws).await;
    assert_eq!(snapshot.protocol, 1);
    assert!(
        snapshot.seq > welcome.seq,
        "sequences must strictly increase: welcome={} snapshot={}",
        welcome.seq,
        snapshot.seq
    );
    match &snapshot.kind {
        ServerKind::Snapshot {
            desktop: snapshot_desktop,
            ..
        } => assert_eq!(*snapshot_desktop, Some(desktop)),
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_ws_viewer_input_is_rejected() {
    let (host, bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");
    let token = host.token().to_owned();
    let mut ws = connect(&host, &token, None).await.expect("viewer connects");

    let welcome = next_message(&mut ws).await;
    match &welcome.kind {
        ServerKind::Welcome { role, .. } => assert_eq!(*role, Role::Viewer),
        other => panic!("expected a welcome, got {other:?}"),
    }
    let _snapshot = next_message(&mut ws).await;

    send(
        &mut ws,
        &ClientMessage::new(
            1,
            ClientKind::Input {
                events: vec![pointer_down(30, 4)],
            },
        ),
    )
    .await;

    let error = next_message(&mut ws).await;
    match error.kind {
        ServerKind::Error { code, fatal, .. } => {
            assert_eq!(code, "read_only", "viewer input is rejected as read-only");
            assert!(!fatal, "a rejected viewer input is not fatal");
        }
        other => panic!("expected a read_only error, got {other:?}"),
    }

    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            bridge.drain_input().is_empty(),
            "viewer input must never reach the bridge"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_ws_protocol_bidirectional_drag_moves_window() {
    let _theme = theme_lock().lock().await;
    let config = WebConfig::localhost(0)
        .with_control(true)
        .with_desktop(80, 24);
    let (host, bridge) = WebHost::start(config).expect("host starts");
    let token = host.token().to_owned();
    let mut ws = connect(&host, &token, None)
        .await
        .expect("controller connects");

    let welcome = next_message(&mut ws).await;
    match &welcome.kind {
        ServerKind::Welcome { role, .. } => assert_eq!(*role, Role::Controller),
        other => panic!("expected a welcome, got {other:?}"),
    }
    let snapshot = next_message(&mut ws).await;
    assert!(matches!(snapshot.kind, ServerKind::Snapshot { .. }));

    // A taller desktop: on 80x24 a 20-row window at y=4 is already on the
    // bottom drag-limit, so y could never increase.
    let mut app = app_with_screen(Rect::new(0, 0, 120, 40));
    let initial = record(&mut app);
    let old_bounds = initial.wm.windows[0].bounds;
    let window_id = initial.wm.windows[0].id;
    bridge.publish(initial);
    await_initial_window(&mut ws, window_id, old_bounds).await;

    let down = ClientMessage::new(
        1,
        ClientKind::Input {
            events: vec![pointer_down(30, 4)],
        },
    );
    send(&mut ws, &down).await;
    let mut events = collect_input(&bridge, 1).await;
    assert_eq!(events.len(), 1, "pointer_down maps to one event");
    assert_mouse(&events[0], MouseEventKind::Down(MouseButton::Left), 30, 4);
    app.dispatch(&mut events[0]);

    let drag = ClientMessage::new(
        2,
        ClientKind::Input {
            events: vec![pointer_move(32, 6)],
        },
    );
    send(&mut ws, &drag).await;
    let mut events = collect_input(&bridge, 1).await;
    assert_eq!(events.len(), 1, "pointer_move maps to one event");
    assert_mouse(&events[0], MouseEventKind::Drag(MouseButton::Left), 32, 6);
    app.dispatch(&mut events[0]);

    let up = ClientMessage::new(
        3,
        ClientKind::Input {
            events: vec![pointer_up(32, 6)],
        },
    );
    send(&mut ws, &up).await;
    let mut events = collect_input(&bridge, 1).await;
    assert_eq!(events.len(), 1, "pointer_up maps to one event");
    assert_mouse(&events[0], MouseEventKind::Up(MouseButton::Left), 32, 6);
    app.dispatch(&mut events[0]);

    let moved = record(&mut app);
    let new_bounds = moved.wm.windows[0].bounds;
    assert_ne!(new_bounds, old_bounds, "the drag must move the window");
    assert!(
        new_bounds.x > old_bounds.x && new_bounds.y > old_bounds.y,
        "the drag must move down-right: {old_bounds:?} -> {new_bounds:?}"
    );

    bridge.publish(moved);
    await_moved_window(&mut ws, window_id, new_bounds).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_ws_resync_request_returns_resync_then_snapshot() {
    let _theme = theme_lock().lock().await;
    let (host, bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");
    let token = host.token().to_owned();

    let mut app = test_app();
    let published = record(&mut app);
    let expected_ids: BTreeSet<u64> = published.layers.iter().map(|layer| layer.id).collect();
    bridge.publish(published);

    let mut ws = connect(&host, &token, None).await.expect("viewer connects");
    let welcome = next_message(&mut ws).await;
    assert_eq!(welcome.seq, 0);
    let snapshot = next_message(&mut ws).await;
    let last_seq = snapshot.seq;
    assert!(matches!(snapshot.kind, ServerKind::Snapshot { .. }));

    send(
        &mut ws,
        &ClientMessage::new(1, ClientKind::ResyncRequest { since_seq: 1 }),
    )
    .await;

    let resync = next_message(&mut ws).await;
    assert!(
        resync.seq > last_seq,
        "resync seq {} must follow {last_seq}",
        resync.seq
    );
    match &resync.kind {
        ServerKind::Resync { reason } => assert!(!reason.is_empty(), "resync needs a reason"),
        other => panic!("expected a resync, got {other:?}"),
    }

    let refreshed = next_message(&mut ws).await;
    assert!(
        refreshed.seq > resync.seq,
        "snapshot seq {} must follow {}",
        refreshed.seq,
        resync.seq
    );
    match refreshed.kind {
        ServerKind::Snapshot { layers, .. } => {
            let ids: BTreeSet<u64> = layers.iter().map(|layer| layer.id).collect();
            assert_eq!(
                ids, expected_ids,
                "resync snapshot must match the last frame"
            );
        }
        other => panic!("expected a snapshot after resync, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_ws_controller_lease_transfers_on_disconnect() {
    let _theme = theme_lock().lock().await;
    let config = WebConfig::localhost(0).with_control(true);
    let (host, bridge) = WebHost::start(config).expect("host starts");
    let token = host.token().to_owned();

    let mut controller = connect(&host, &token, None)
        .await
        .expect("first client connects");
    let welcome = next_message(&mut controller).await;
    match &welcome.kind {
        ServerKind::Welcome { role, .. } => assert_eq!(*role, Role::Controller),
        other => panic!("expected a welcome, got {other:?}"),
    }
    let _snapshot = next_message(&mut controller).await;

    let mut viewer = connect(&host, &token, None)
        .await
        .expect("second client connects");
    let welcome = next_message(&mut viewer).await;
    match &welcome.kind {
        ServerKind::Welcome {
            role, controller, ..
        } => {
            assert_eq!(*role, Role::Viewer);
            assert!(controller.is_some(), "the first client holds the lease");
        }
        other => panic!("expected a welcome, got {other:?}"),
    }
    let _snapshot = next_message(&mut viewer).await;

    drop(controller);

    let mut released = false;
    for _ in 0..5 {
        if let ServerKind::Controller { holder, .. } = next_message(&mut viewer).await.kind {
            if holder.is_none() {
                released = true;
                break;
            }
        }
    }
    assert!(released, "the viewer must be told the lease was released");

    let mut app = test_app();
    let frame = record(&mut app);
    bridge.publish(frame);
    let mut no_controller = false;
    for _ in 0..10 {
        if let ServerKind::Wm {
            controller: holder, ..
        } = next_message(&mut viewer).await.kind
        {
            no_controller = holder.is_none();
            break;
        }
    }
    assert!(
        no_controller,
        "a frame published after release carries no controller"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_ws_bytes_per_keystroke_and_drag_over_websocket() {
    let _theme = theme_lock().lock().await;
    let config = WebConfig::localhost(0)
        .with_control(true)
        .with_desktop(80, 24);
    let (host, bridge) = WebHost::start(config).expect("host starts");
    let token = host.token().to_owned();
    let mut ws = connect(&host, &token, None)
        .await
        .expect("controller connects");

    let _welcome = next_message(&mut ws).await;
    let _snapshot = next_message(&mut ws).await;
    let _ = drain_text_frames(&mut ws).await;

    let mut app = Application::new(Rect::new(0, 0, 80, 24));
    let mut window = Window::new(Rect::new(2, 2, 60, 12), "Input");
    window.add(Box::new(InputLine::new(Rect::new(1, 1, 56, 1))));
    app.add_window(window);
    bridge.publish(record(&mut app));
    let _ = drain_text_frames(&mut ws).await;

    send(
        &mut ws,
        &ClientMessage::new(
            1,
            ClientKind::Input {
                events: vec![key_event('a')],
            },
        ),
    )
    .await;
    let mut events = collect_input(&bridge, 1).await;
    assert_eq!(events.len(), 1, "one keystroke maps to one event");
    app.dispatch(&mut events[0]);
    bridge.publish(record(&mut app));
    let keystroke_bytes: usize = drain_text_frames(&mut ws)
        .await
        .iter()
        .map(|(bytes, _message)| *bytes)
        .sum();

    send(
        &mut ws,
        &ClientMessage::new(
            2,
            ClientKind::Input {
                events: vec![pointer_down(2, 2), pointer_move(4, 4), pointer_up(4, 4)],
            },
        ),
    )
    .await;
    let mut events = collect_input(&bridge, 3).await;
    assert_eq!(events.len(), 3, "one drag maps to down/move/up");
    for event in &mut events {
        app.dispatch(event);
    }
    bridge.publish(record(&mut app));
    let drag_bytes: usize = drain_text_frames(&mut ws)
        .await
        .iter()
        .map(|(bytes, _message)| *bytes)
        .sum();

    println!("web host bytes over websocket: keystroke={keystroke_bytes} drag={drag_bytes}");
    assert!(keystroke_bytes > 0, "a keystroke must send some bytes");
    assert!(drag_bytes > 0, "a drag must send some bytes");
    assert!(
        keystroke_bytes < 64 * 1024,
        "keystroke frame unexpectedly large: {keystroke_bytes}"
    );
    assert!(
        drag_bytes < 64 * 1024,
        "drag frame unexpectedly large: {drag_bytes}"
    );
}

#[test]
fn test_http_index_has_csp_and_no_store() {
    let (host, _bridge) = WebHost::start(WebConfig::localhost(0)).expect("host starts");

    let index = http_get(host.addr(), "/");
    assert!(index.starts_with("HTTP/1.1 200"), "index is served");
    let headers = index.to_ascii_lowercase();
    assert!(
        headers.contains("content-security-policy: default-src 'self'"),
        "index must carry the strict CSP"
    );
    assert!(
        headers.contains("cache-control: no-store"),
        "index must not be cached"
    );
    assert!(
        index.contains("/client.js"),
        "index must reference the browser client"
    );
    let version_prefix = format!("?v={}-", env!("CARGO_PKG_VERSION"));
    assert!(
        index.contains(&format!("/client.js{version_prefix}")),
        "index must cache-bust client.js with the crate version and asset hash: {index}"
    );

    let client = http_get(host.addr(), "/client.js");
    assert!(client.starts_with("HTTP/1.1 200"), "client.js is served");
    let headers = client.to_ascii_lowercase();
    assert!(
        headers.contains("content-type: text/javascript"),
        "client.js has a javascript content type"
    );
    assert!(
        headers.contains("cache-control: no-store"),
        "client.js must not be cached"
    );

    let style = http_get(host.addr(), "/style.css");
    assert!(style.starts_with("HTTP/1.1 200"), "style.css is served");
    let headers = style.to_ascii_lowercase();
    assert!(
        headers.contains("content-type: text/css"),
        "style.css has a css content type"
    );
}
