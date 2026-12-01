# Dual UI Web Host (#43)

How to run turbo-tui's Dual UI — one session rendered by the terminal and the
browser at the same time — and what Stage L security actually does.

## What it is

Dual UI Stage L (issue #43, epic #39, per [ADR-dual-ui.md](ADR-dual-ui.md)):
one session, one view tree and one window manager, rendered natively by two
frontends at once — the terminal and a browser. Input from either side changes
the same state: dragging a window in the browser moves it in the terminal and
vice versa; typing and key input flow the same way.

The browser renders the host's semantic **display list** natively on a Canvas 2D
surface. There is no terminal streaming: views describe *what* to draw, each
renderer decides *how*.

Everything is behind the cargo feature `web` and **off by default** — the
default build gains no dependencies.

## Quick start

```bash
cargo run --example demo --features web
```

The demo prints a one-time startup block to stderr (the two `[web] listening`
audit lines are printed by the host before it):

```text
[web] Dual UI ready: http://127.0.0.1:7878/
[web] token: <token>
[web] role: read-only (pass --web-control to allow browser input)
[web] access URL: http://127.0.0.1:7878/#token=<token>
[web] URL file: /run/user/1000/turbo-tui/web-1234.url (mode 0600)
```

Open the printed `127.0.0.1` URL — never `localhost`. Opening the **access URL**
carries the token in the fragment and connects without a paste; the client reads
it, stores it in `sessionStorage` and removes it from the address bar with
`history.replaceState` before the socket opens, so it never reaches a request,
a server log or the browser history. Without the fragment, paste the token into
the page's token field once. The token is used only as a WebSocket subprotocol.

Flags (all optional):

| Flag | Meaning |
|---|---|
| `--web-port <n>` | Loopback port to bind (default `7878`; `0` picks a free port) |
| `--web-token <token>` | Explicit token, 8–128 characters of `[A-Za-z0-9._~-]` (default: random 32-hex generated at startup) |
| `--web-control` | Grants the browser the controller lease; default is read-only |

Without `--web-control` the browser is a **viewer**: it renders everything but
its input is dropped by the server. With it, the first control-enabled
connection holds one controller lease — move a window in the browser and it
moves in the terminal, type in the browser and the focused terminal widget
receives the keys, and the other way round.

## URL and token visibility

A line printed before the TUI starts is overwritten by the alternate screen, so
the URL and token are also available where they stay usable:

- **In the TUI.** The demo adds a **Web** entry to the status bar and
  Help → "Web access…". It opens a small window with the plain URL, the token,
  the access URL (token in the fragment) and the URL-file path. The text is
  ordinary rendered text (mouse-selectable in the terminal); the *Copy URL* and
  *Copy token* buttons write through the internal clipboard and, where the
  terminal supports it, OSC 52 (`TURBO_TUI_CLIPBOARD=on|off|auto` overrides the
  detection, exactly as for `Memo`/`Editor` copy).
- **A file.** `WebHost::start` writes the access URL to
  `$XDG_RUNTIME_DIR/turbo-tui/web-<pid>.url` (fallback `~/.cache/turbo-tui/`),
  creating the directory, with mode `0600` on Unix. It contains one line:
  `http://127.0.0.1:<port>/#token=<token>`. The file is removed on a graceful
  exit (`WebHost::shutdown`/`Drop`). A process killed with `SIGKILL` cannot run
  that cleanup and leaves a stale file; the token in it is already dead, and
  the next run uses a new pid-based name. `$XDG_RUNTIME_DIR` is normally wiped
  at logout.
- **On exit.** After the alternate screen is gone, the demo prints the access
  URL and the token once more to stderr, so they survive in a log:
  `[web] session ended — reopen: …` and `[web] token: …`.
- **Library API.** `WebHost::url()`, `WebHost::access_url()`,
  `WebHost::url_file()`, `WebHost::ipv6_addr()` and `WebHost::info()` (an owned
  `WebInfo { url, access_url, token, url_file }`) let an application show the
  connection details its own way. `WebHost::url()` renders the address the host
  is actually bound to; the demo binds IPv4 loopback, so its URL is always
  `127.0.0.1` and never `localhost` (an explicit `[::1]` bind shows `[::1]`).
- The token is printed in exactly those places: the startup banner, the access
  URL/file, the in-TUI window, the exit line, and the `token.<tok>` WebSocket
  subprotocol. No audit/trace line contains it.

## Open from Windows (WSL2)

WSL2 in NAT mode forwards Windows `localhost` to the WSL side, but Windows
browsers try `::1` first while the relay is IPv4. That failed first attempt is
the most likely cause of a "slow first connect" from a Windows browser.

What the host does now:

- It prints and writes only `127.0.0.1` URLs.
- When bound to IPv4 loopback it **also listens on `[::1]`** on the same port.
  A missing IPv6 stack is not fatal (the listener is skipped), and no
  non-loopback address is ever bound — that stays #45.
- The asset URL is `/client.js?v=<crate version>-<16-hex content hash>`. The
  hashed URL is served with `Cache-Control: public, max-age=31536000, immutable`,
  so a reload does not re-fetch the ~80 KB client over the WSL relay, while
  `index.html`/HTML stays `no-store` and always points at the current hash.
  `style.css` uses the same scheme.

Verification, run from inside this WSL2 instance against the demo on a free WSL
port (WSL localhost forwarding, NAT mode):

| Probe from WSL via `powershell.exe` | Result |
|---|---|
| `Invoke-WebRequest http://127.0.0.1:<port>/healthz` | **200** |
| `Invoke-WebRequest http://localhost:<port>/healthz` | **200** |
| `Invoke-WebRequest http://[::1]:<port>/healthz` | **200** |
| `curl http://[::1]:<port>/healthz` (inside WSL) | **200** |

So on this machine Windows reaches the port through both address families via
the relay, and binding the IPv6 loopback removes the failing first attempt.
If forwarding is disabled or an enterprise firewall blocks it:

- **Mirrored networking (recommended):** add to `%UserProfile%\.wslconfig`
  ```ini
  [wsl2]
  networkingMode=mirrored
  ```
  `wsl --shutdown` and restart. Windows and WSL then share `127.0.0.1`
  directly, and the localhost-only default stays intact.
- Alternatively open the WSL IP (`hostname -I`) — that requires a
  non-loopback bind, which is deliberately **not** part of Stage L (#45).

## Security defaults (Stage L)

Stage L is the local stage of the ADR's two-stage security model (Stage O,
remote access, is #45). What the host enforces today:

- **Loopback-only bind.** A non-loopback bind address is refused with
  `WebHostError::NonLoopback` at startup. Opening the port for remote access is
  #45.
- **Token required.** A random 32-hex token at startup, or `--web-token`. The
  comparison is constant-time (`tokens_equal`). The token never goes into a
  query string or a cookie and is never sent to the server in a URL. The access
  URL carries it in the **fragment** (`#token=…`), which browsers do not send;
  the client strips it with `history.replaceState` before opening the socket.
- **Token transport.** A WebSocket subprotocol entry `token.<token>` — the
  browser `WebSocket` API cannot set headers — or an `Authorization: Bearer`
  header for CLI clients. The server selects the subprotocol `turbo-tui.v1`.
- **Origin check.** Only `http`/`https` origins with host `127.0.0.1`,
  `localhost` or `[::1]` are accepted (any port). A missing `Origin` is allowed
  for non-browser clients; a foreign origin is rejected with `403`.
- **Roles enforced server-side.** Viewer input is dropped and answered with
  `error code=read_only` (`fatal: false`). Hiding controls in the client is
  convenience, not security.
- **One controller lease at a time.** Granted to the first control-enabled
  connection, released on disconnect, and broadcast to all clients via a
  `controller` message.
- **Limits.** 64 KiB per client message, 512 input events per message, 200
  messages per second, at most 8 concurrent clients. Exceeding a limit drops
  the connection or rejects the message.
- **HTTP headers.** `Content-Security-Policy: default-src 'self'` (plus
  `script-src`/`style-src`/`connect-src 'self'`, `img-src 'self' data:`,
  `base-uri 'none'`, `frame-ancestors 'none'`) on every response. `/` stays
  `Cache-Control: no-store`; `/client.js` and `/style.css` are `no-store` at
  their bare URL and `public, max-age=31536000, immutable` only when the query
  matches the current `<crate version>-<16-hex content hash>`
  (`?v=<version>-<hash>`).
- **Audit.** Connect/disconnect, auth failures, role changes and rejected
  messages are logged to stderr as `[web] …` lines — without the token. The
  token is only printed where a human needs it (startup banner, access URL,
  URL file, Web window, exit line).

## SSH tunnel recipe

The host binds loopback, so remote use goes through an SSH tunnel on a machine
that has an sshd:

```bash
# on the server
cargo run --example demo --features web

# on the client
ssh -L 7878:127.0.0.1:7878 user@host
# then open http://127.0.0.1:7878/ and paste the server's token
```

The browser page shows an **RTT badge** in its stats line: the measured
round-trip time of the protocol `ping`/`pong` probe over the WebSocket. On a
direct loopback connection it is sub-millisecond; through a tunnel it shows the
tunnel's RTT, which is the number that matters for input feel. If it grows,
input still arrives in order (the host serializes it), but the visual feedback
is delayed by that round trip.

## Protocol additions in #43

All additive within `protocol: 1` (see the ADR's protocol sketch and the #42
addendum for everything else):

- `welcome.client` — the connection's own client id (`Option<u64>`), so a
  client can tell whether it holds the controller lease.
- `snapshot.desktop` and `wm.desktop` — the desktop size in cells
  (`Option<CellSize>`), so a terminal resize reaches clients through deltas and
  not only through the next snapshot.
- `DiffEngine::message` — stamps `seq` and wraps host-originated messages
  (`welcome`, `snapshot`, `error`, `controller`, `pong`, …) that do not come
  from a frame diff.

Everything else is #42's v1. Point of record:
[ADR-dual-ui.md](ADR-dual-ui.md) including "Addendum (#42)" and
"Addendum (#43)".

## Architecture

The host runs its own **background Tokio runtime thread** (two worker threads,
axum with graceful shutdown); the terminal event loop stays synchronous and
does not touch sockets. The bridge between the two (`WebBridge`) is:

- **Frames: latest-frame-wins.** The UI loop publishes each recorded `Frame`
  through a `watch` slot. A slow client's encoder simply skips intermediate
  versions — there is no unbounded queue. One `DiffEngine` per connection turns
  the newest frame into `wm`/`layer`/`cursor` deltas on its own schedule.
- **Input: a channel.** Mapped browser input events are drained from an `mpsc`
  receiver at the top of the terminal loop and dispatched like terminal events,
  so browser and terminal input share one ordered state machine.
- **`record_frame` preserves the terminal dirty rect.** The recording pass draws
  the full desktop into a `RecordingCanvas` (a recorded layer must be complete —
  v1 replaces layers wholesale), but it saves and restores the application's
  partial-invalidation rectangle, so the web recording never widens the
  terminal's next repaint.
- **Browser input invalidates only its region.** The terminal path still marks
  the full screen on a key/mouse event; the browser path calls
  `Application::invalidate_event_region` instead, which targets the focused
  window for keys and the topmost window under the pointer for mouse events
  (menu bar/status line/desktop background keep the full-screen fallback).
  `dispatch` still unions every rect a view marked itself, so a live chart
  stays tight. A keystroke in one window therefore repaints that window, not
  every window behind it.

## Measurements

Method and numbers, all measured on the build machine (loopback, this repo).

### First connect: phase breakdown before/after

Same Deno harness, same machine, demo on `--web-port 0` with a tmux TTY, five
fresh connections, median of the runs. "Total" is WS construction → first
`snapshot`; the HTTP fetches happen before the socket opens.

| Phase | Before | After | Note |
|---|---|---|---|
| `GET /` | 0.83 ms / 1,559 B | 0.59 ms / 1,597 B | HTML now carries `?v=<hash>` |
| `/client.js` | 0.78 ms / 79,290 B, `no-store` | 0.88 ms / 81,565 B, `immutable` | +~2 KB timing/auto-connect code |
| `/style.css` | 0.53 ms / 4,884 B, `no-store` | 0.72 ms / 4,884 B, `immutable` | same bytes |
| WebSocket upgrade (`open`) | 0.87 ms | 0.94 ms | cold first run: 7.25 ms |
| `open` → `welcome` | 0.09 ms | 0.19 ms | |
| `welcome` → `snapshot` | 1.97 ms | 2.77 ms | snapshot 32,763 B (was 33,357 B) |
| `JSON.parse(snapshot)` | 0.27 ms | 0.41 ms | |
| **total to snapshot** | **3.26 ms** | **4.26 ms** | min 2.54 / 3.32 ms |
| first paint (client log) | not instrumented | `console.info("[web] connect timing", …)` | see below |

The loopback steady-state numbers are within run-to-run noise; the connect is
dominated by the WebSocket upgrade and the snapshot serialization, not by the
bundle. The changes that address the reported "slow initial connect from
Windows" are therefore:

- **`localhost` no longer loses the first attempt.** Windows browsers resolve
  `localhost` to `::1` first; the host bound only `127.0.0.1` before. It now
  also listens on `[::1]` (verified from Windows: both families return 200).
- **The bundle is cacheable.** A reload served from the immutable cache skips
  the ~80 KB `/client.js` over the WSL relay entirely; before, every load was
  `no-store` and re-downloaded it.
- **No blocking font.** The client uses the platform monospace stack
  (`ui-monospace, SFMono-Regular, Menlo, Consolas, "DejaVu Sans Mono", …`);
  there is no web-font request to wait for, and no `document.fonts.ready`
  barrier before the first paint.
- **The snapshot is sent immediately after auth** — `welcome` then `snapshot`
  on the same connection task, before the per-frame loop starts. Server-side
  `TURBO_TUI_WEB_TIMING=1` measured `welcome 32–107 µs`, `snapshot diff+encode
  2.46–3.31 ms` (32,763 B).
- **Client timing marks** (`[web] connect timing` in the browser console)
  record `wsUpgradeMs`, `welcomeMs`, `snapshotMs` and `firstPaintMs` per
  connection; they are the browser-side half of this table.

### Payload over a real WebSocket

Measured in
`tests/web_host.rs::test_ws_bytes_per_keystroke_and_drag_over_websocket`: a
60×12 window with one `InputLine` on an 80×24 desktop, driven through an actual
WebSocket connection; the number is the sum of the received text frames.

| Action | Bytes over WebSocket | Composition | #42 in-process baseline |
|---|---|---|---|
| One keystroke | **1,322** | one `layer` + one `cursor` | 1,322 |
| One window drag (down/move/up, one drag step) | **1,587** | one `wm` + one `layer` | 1,556 |

The WebSocket envelope adds a few bytes per message; the payload itself is
identical to #42's in-process measurement. Repeated runs vary by a few bytes
because the per-connection `seq` field grows in decimal digits (observed
1,322–1,323 per keystroke and 1,587–1,590 per drag). Whole-layer JSON v1 is
the ADR's known trade-off (a large editor layer is re-sent per keystroke), and the v2
`layer_patch` capability remains the documented escape hatch.

### Latency `ping` → `pong` over the real WebSocket

Against the demo host on loopback: 20 pings at a 197 ms cadence gave
min 0.522 ms, p50 **0.589 ms**, p95 0.853 ms, max 4.262 ms — all 20 round trips
under 5 ms.

A second run with 60 pings at a 20 ms cadence showed a p50 of 0.66 ms but a p95
of ~21.6 ms. That tail is **not** transport latency: the send cadence aliases
with the UI tick, so some pings wait for the next tick before the `pong` goes
out. The slow-cadence run is the honest transport number; the fast-cadence tail
is scheduler aliasing.

### `ssh -L` tunnel latency

**Not measured on this machine.** The build machine has no sshd on port 22
(`Connection refused`, rc 255), so no tunnel could be established and there is
no tunnel number in the table above. To reproduce on a host with sshd:

1. Run the demo on the server: `cargo run --example demo --features web`.
2. From the client: `ssh -L 7878:127.0.0.1:7878 user@host`.
3. Open `http://127.0.0.1:7878/`, paste the server's token.
4. Read the RTT in the client stats line (the `ping`/`pong` probe), or run an
   explicit `ping`/`pong` probe against `/ws` and report min/p50/p95/max.

## Browser client

`web/README.md` has the full reference. In short:

- Plain **ES2022 JavaScript**, no build step, no framework, no CDN. The files in
  `web/dist/` are the source of truth and are embedded into the binary with
  `include_bytes!` — the Rust build never needs Deno.
- **Deno** is used only as the checker: `deno check`, `deno lint`,
  `deno fmt` (never Node).
- One **canvas**, painted in device pixels with integer cell metrics and an
  identity transform, letterboxed to fit the shared desktop; real monospace
  text on the cell grid. Block/box glyphs and the frame outline are geometry,
  so adjacent cells have no seam.
- **Semantic ops** rendered natively: frames with server-computed layouts,
  bevels, gadgets, scrollbars; charts and gauges are drawn from their data as
  vectors at the client's resolution.
- **Input mapping**: pointer gestures with an interaction id, keys, wheel, paste
  — normalized to the protocol's session coordinates.
- **Reconnect with full resync**: exponential backoff, `resync_request`, and a
  fresh `snapshot` from the host on every connect.
- Known **approximations** (style recolouring, bevel/gadget colours, blink)
  are listed in `web/README.md` § "Deliberate approximations".

## Tests

`tests/web_host.rs` (integration, real HTTP + WebSocket):

- token rejection (missing/wrong) and foreign-origin rejection,
- `welcome` (seq 0, own client id) followed by a full `snapshot`,
- viewer input rejected with `error code=read_only`,
- bidirectional window drag (browser input moves the window; the next frame
  shows it),
- `resync_request` → `resync` + `snapshot`,
- controller lease transfer on disconnect,
- the byte measurement described above,
- HTTP headers: CSP on every asset, `no-store` on `/` and on bare asset URLs,
  `immutable` for the content-hashed `?v=` bundle URLs,
- the access URL (`127.0.0.1`, `#token=` fragment) and `WebInfo`,
- the URL file: content, mode `0600`, and removal on `shutdown()`,
- the `[::1]` listener answering `/healthz` next to `127.0.0.1`.

`tests/web_browser.rs` + `tests/e2e/browser.mjs` (real headless Chromium,
opt-in via `TURBO_TUI_BROWSER_E2E=1` and `TURBO_TUI_PLAYWRIGHT_DIR`) checks
per-cell dominant colours, seam-free blank cells, click-to-front and a title
drag against the terminal buffer.

Unit tests in `src/web/host.rs`: token generation/validation,
constant-time compare, the origin-allowance matrix, loopback bind +
`/healthz`, non-loopback bind refusal and invalid-token refusal; plus the
URL-file lifecycle, the IPv6 sibling listener, the asset cache matrix and the
FNV-1a content hash. `src/application.rs` covers the scoped invalidation
(key → focused window, mouse → topmost window, bar row → full screen).

## Out of scope (Stage L)

Deliberately not here — all of it is #45 (open-port stage) or later:

- TLS,
- roles per token (Stage L has exactly one role decision: `--web-control`),
- an origin allowlist beyond loopback hosts,
- rate/size hardening beyond the Stage L caps above.
