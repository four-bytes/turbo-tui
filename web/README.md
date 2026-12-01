# turbo-tui web client

The browser frontend for the dual-UI host. It speaks **protocol v1** (see
[`docs/ADR-dual-ui.md`](../docs/ADR-dual-ui.md)) over one WebSocket and paints
the host's semantic display list on a Canvas 2D surface.

The host serves three static assets and never runs Deno:

| URL | File |
|---|---|
| `/` | `web/dist/index.html` |
| `/client.js` | `web/dist/client.js` |
| `/style.css` | `web/dist/style.css` |

They are embedded into the Rust binary with `include_bytes!`. There is no
bundler, no runtime dependency and no network request other than the same-origin
WebSocket, so the host can send `Content-Security-Policy: default-src 'self'`.

## Build and checks

The client is plain JavaScript (ES2022) and needs no build step. Deno is used
only for formatting, linting and type-checking the committed files:

```bash
deno check web/dist/client.js
deno lint web/dist/client.js
deno fmt web/dist/client.js web/dist/index.html web/dist/style.css
deno fmt --check web/dist/client.js web/dist/index.html web/dist/style.css
```

Deno is never needed for `cargo build` and never runs in production. The files
in `web/dist/` are the source of truth; the Rust build must not regenerate them.

## Connection and authentication

The token is entered once in the password field (or comes from the access URL).
It is stored in `sessionStorage` under `turbo-tui.token` and used only as a
WebSocket subprotocol:

```text
new WebSocket(
  (location.protocol === "https:" ? "wss" : "ws") + "://" + location.host + "/ws",
  ["turbo-tui.v1", "token." + token],
)
```

- The host writes an **access URL** with the token in the fragment
  (`http://127.0.0.1:7878/#token=<token>`). The client reads it once, stores it
  in `sessionStorage`, and strips it with `history.replaceState` before opening
  the socket. A fragment is never sent to the server, so it cannot appear in a
  request, a Referer or a server access log; removing it before the socket also
  keeps it out of the visible address bar for the rest of the session.
- With a fragment token the page connects immediately; a token merely restored
  from `sessionStorage` only prefills the field, so a click is still deliberate.
- The token never goes into a query string or a cookie. It has to consist of
  RFC 6455 token characters (letters, digits, `-._~+/` and similar); a token
  with spaces or control characters cannot be sent as a subprotocol and is
  rejected by the browser.
- The server compares the token in constant time and rejects a missing, wrong
  or foreign `Origin` (Stage L security in the ADR).
- The first connection logs one `console.info("[web] connect timing", { … })`
  line with `wsUpgradeMs`, `welcomeMs`, `snapshotMs` and `firstPaintMs`. It
  contains no token and no session data.

After the upgrade the server sends `welcome` and then a full `snapshot`. The
client answers `welcome` with:

```json
{ "type": "client_info", "name": "turbo-tui-web",
  "viewport": { "cols": 120, "rows": 40 }, "dpr": 2 }
```

`client_info`, `resize` and `ping` are diagnostics. The desktop size starts from
`welcome.desktop` and is updated by `wm.desktop` / `snapshot.desktop` when the
terminal resizes; the server stays authoritative.

### Reconnect, resync and read-only

- A dropped socket triggers exponential backoff: 250 ms, 500 ms, 1 s … capped
  at 8 s, with ±25 % jitter and unbounded retries. A successful `welcome`
  resets the backoff.
- The client remembers the last applied `seq`. On reconnect it sends
  `{ "type": "resync_request", "since_seq": <last seq> }` immediately after the
  socket opens. The host also sends a full `snapshot` on every connect, so a
  reconnect is always a complete resync.
- Server messages with `seq <= lastSeq` are discarded; the first `snapshot` of
  each connection is exempt because the new connection starts a new sequence
  space. Unknown message types and unknown ops are ignored.
- `error` with `fatal: true` stops reconnecting and shows the message.
  `error` with `code: "read_only"` shows the read-only badge and the client
  stops sending input (the server remains the enforcement point).
- The **Disconnect** button closes the socket and stops the retry loop.

## Controls

The client sends normalized `input` events only while the role is
`controller`, the connection is open, no fatal error occurred and the controller
lease is free or held by this client (`welcome.client` / `holder`).

| Input | Sent as |
|---|---|
| Left/right/middle press, drag, release on the canvas | `pointer_down` / `pointer_move` / `pointer_up` with `interaction: "c-<random>"` held from press to release, buttons and modifiers |
| Wheel | `wheel` with whole ticks; protocol `delta.y` positive = **up**, so the client sends the opposite sign of DOM `deltaY` (`delta.x` stays as DOM `deltaX`) |
| Printable key | `key` with `{ "code": "char", "ch": "…" }`, `text` and modifiers |
| Enter, Tab, Backspace, Esc, Delete, Insert, Home, End, PageUp/Down, arrows | `key` with the matching named code (`enter`, `page_up`, `up`, …) |
| F1–F12 | `key` with `{ "code": "function", "n": n }` |
| Paste | `paste` with the clipboard text (the token field is excluded) |

Pointer coordinates are converted from CSS pixels to canvas device pixels
through the same integer cell grid the paint uses. The browser reports the
containing cell (`floor`) plus the sub-cell offset, clamped inside the desktop;
the server uses that reported cell directly as the hit cell — there is no
sub-cell snap, so a click always hits what is drawn. Pointer moves are coalesced
to one message per animation frame. Keyboard listeners sit on the window, so no hidden
element has to be focused; the canvas shows a focus ring while the page is
focused and connected. The token form swallows keys while it is focused.

Browser-owned shortcuts (Ctrl+R, Ctrl+W, Ctrl+T, Ctrl+N, Ctrl+L, Ctrl+P,
Ctrl+Shift+…, F5, F11, F12, Alt+Left/Right, Cmd+Left/Right) are left to the
browser. Ctrl+V/Cmd+V are left to the `paste` event so text is not delivered
twice.

Links (`link` ops) show a hover cursor and open on click with
`window.open(url, "_blank", "noopener")`; only `http:`, `https:` and `mailto:`
targets are opened.

## Rendering notes

- The canvas backing store is sized in **device pixels**
  (`round(cssSize × devicePixelRatio)`) and the client paints with an identity
  transform. Cell metrics are integers (`floor(base.width × fit)` by
  `floor(base.height × fit)`), so every cell edge is a whole device pixel and
  two adjacent cells cannot leave an anti-aliased seam. The desktop is centred
  (letterboxed) inside that integer grid.
- Block and box-drawing glyphs are painted as geometry snapped to the cell
  grid, not with `fillText`. The window frame outline is the terminal's border
  glyphs (cell-aligned double-line ink) and is painted last; title and gadget
  cells own their cells, so no glyph gets a border line running through it and
  no border cell is half covered.
- The canvas is redrawn when the size, the DPR or the display list changes. The
  cursor blinks and the focus ring are composited on top of a cached scene
  canvas, so blinking does not repaint the whole layer stack.
- Text is drawn per grapheme on the cell grid with the system monospace stack
  (`ui-monospace, SFMono-Regular, Menlo, Consolas, "DejaVu Sans Mono",
  monospace`), `textBaseline = "middle"` and no fractional glyph origins. Wide
  (CJK/emoji) clusters occupy two cells.
- `WireColor` resolves to a Turbo-Vision–ish 16-colour palette; `indexed`
  resolves through the standard xterm 256-colour cube, and `reset` falls back
  to the theme default. No skin is required: every op carries resolved colours.
- The optional `snapshot.skin` is read defensively for the desktop background,
  frame/title/interior, scrollbar and chart colours (axis/grid/label pens and
  the series palette). Missing keys keep the built-in defaults. A later `skin`
  message replaces it and repaints.
- Window-manager state (z-order, titles, focus, modal flags, controller) is
  shown in a text strip below the canvas, never over the session.
- The client identifies itself via `welcome.client` and tracks the lease from
  `welcome.controller`, `wm.controller` and every `controller` message. It holds
  the lease when the holder is free or equals its own id; the role badge and the
  read-only overlay follow that state, so a revoked lease disables input at once.

### Deliberate approximations

- `style` cannot recolour glyphs already painted in canvas 2D. The client
  approximates the patch with a translucent composite of the style background
  (or, without a background, of the foreground).
- A `bevel` op carries no colours. The client uses a neutral face with
  light/dark 2-base-pixel edges.
- `gadget` also carries no colours; standalone gadgets use the neutral bevel
  face.
- The frame border and frame-gadget glyph sets are the Turbo Vision ones
  (`╔═╗║`, `[■]`, `□`, `_`) because the protocol carries geometry and colours
  but not the theme's glyph characters. Carrying them in the skin is part of the
  GUI-chrome follow-up (#98).
- Blink attributes (`slow_blink`, `rapid_blink`) are ignored; the cursor has
  its own blink.
- Charts and gauges are drawn from their data, not from rasterised cells.
  Colours come from the skin's chart section when present, otherwise from the
  built-in chart palette.

### Protocol gaps in this version

- The ADR mentions an optional `range` band for charts, but `ChartData` has no
  such field (only explicit `x_range` / `y_range` axis ranges). No band is
  drawn.
- `GadgetWire::Arrow` loses the arrow direction that the terminal renderer had,
  so a standalone arrow gadget falls back to an upward triangle. Scrollbar
  arrows are unaffected because the scrollbar op knows its orientation.

## Browser end-to-end test

`tests/web_browser.rs` starts a local host, records the terminal buffer as the
expected cell grid and drives the embedded client in headless Chromium through
`tests/e2e/browser.mjs`. The script reads every canvas pixel once, checks the
dominant colour of each cell, scans shared edges of blank cells for seam pixels
and exercises real pointer input (click-to-front and a title drag). It is
opt-in because it needs Node.js and Playwright + Chromium:

```bash
TURBO_TUI_BROWSER_E2E=1 TURBO_TUI_PLAYWRIGHT_DIR=/path/to/pw \
  cargo test --features web --test web_browser -- --nocapture
```

Without `TURBO_TUI_BROWSER_E2E=1` the test prints a skip line and returns, so a
normal `cargo test` never needs a browser.

## Accessibility

- `<canvas role="img" aria-label="turbo-tui session">`.
- Visible connection state, role badge, read-only overlay, reconnect banner and
  a `role="status"` banner element.
- The token field has a real `<label>`; the window-manager strip is selectable
  text outside the canvas.
- A hidden DOM text mirror for screen readers and text selection is a follow-up
  from the ADR, not part of v1.
