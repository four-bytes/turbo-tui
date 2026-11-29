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

The demo prints a one-time startup block to stderr:

```text
[web] Dual UI ready: http://127.0.0.1:7878/
[web] token: <token>
[web] role: read-only (pass --web-control to allow browser input)
```

Open the URL and paste the token into the page's token field. The token is
stored in `sessionStorage` and used only as a WebSocket subprotocol — never in
the URL.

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

## Security defaults (Stage L)

Stage L is the local stage of the ADR's two-stage security model (Stage O,
remote access, is #45). What the host enforces today:

- **Loopback-only bind.** A non-loopback bind address is refused with
  `WebHostError::NonLoopback` at startup. Opening the port for remote access is
  #45.
- **Token required.** A random 32-hex token at startup, or `--web-token`. The
  comparison is constant-time (`tokens_equal`). The token is never placed in a
  URL, a query string or a cookie.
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
  `base-uri 'none'`, `frame-ancestors 'none'`) and `Cache-Control: no-store` on
  the served assets.
- **Audit.** Connect/disconnect, auth failures, role changes and rejected
  messages are logged to stderr as `[web] …` lines — without the token. The
  token itself is printed exactly once, in the demo's startup banner.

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

## Measurements

Method and numbers, all measured on the build machine (loopback, this repo).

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
- One **canvas**, `devicePixelRatio`-aware, letterboxed to fit the shared
  desktop; real monospace text on the cell grid.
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
- HTTP headers: CSP and `Cache-Control: no-store` on `/`.

Unit tests in `src/web/host.rs`: token generation/validation,
constant-time compare, the origin-allowance matrix, loopback bind +
`/healthz`, non-loopback bind refusal and invalid-token refusal.

## Out of scope (Stage L)

Deliberately not here — all of it is #45 (open-port stage) or later:

- TLS,
- roles per token (Stage L has exactly one role decision: `--web-control`),
- an origin allowlist beyond loopback hosts,
- rate/size hardening beyond the Stage L caps above.
