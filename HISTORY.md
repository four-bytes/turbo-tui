## Unreleased

### Added
- Web host visibility and WSL2 reachability (#43): a **Web** status-bar entry and Help → "Web access…" in the demo open a small window with the plain `127.0.0.1` URL, the token, the token-bearing access URL (`#token=` fragment) and the URL-file path, with *Copy URL*/*Copy token* through the internal clipboard and OSC 52 where supported; `WebHost::start` writes the access URL to `$XDG_RUNTIME_DIR/turbo-tui/web-<pid>.url` (fallback `~/.cache/turbo-tui/`) with mode `0600` and removes it on a graceful shutdown, and the demo prints the access URL and token again to stderr after leaving the alternate screen. New `WebHost::access_url()`/`url_file()`/`ipv6_addr()`/`info()` (`WebInfo`) accessors. The host now also listens on `[::1]` when bound to IPv4 loopback (no non-loopback bind; #45); Windows `localhost` therefore no longer loses its first `::1` attempt. Verified from Windows via `powershell.exe`: `127.0.0.1`, `localhost` and `[::1]` all return 200.
- First-connect work (#43): content-hashed `?v=` URLs for `/client.js` and `/style.css` with `Cache-Control: public, max-age=31536000, immutable` (bare URLs and HTML stay `no-store`), server-side handshake timing behind `TURBO_TUI_WEB_TIMING`, and browser-side `[web] connect timing` marks (`wsUpgradeMs`, `welcomeMs`, `snapshotMs`, `firstPaintMs`). Snapshot still follows `welcome` immediately after auth; the client keeps the platform monospace stack and never blocks on a font. Baseline/after breakdown documented in `docs/WEB-HOST.md`.
- Browser input now redraws only its region (#43): `Application::invalidate_event_region` targets the focused window for keys and the topmost window under the pointer for mouse events (full-screen fallback for menu/status rows), and the demo's web path uses it instead of unconditionally invalidating the screen.
- Dual UI host + browser client (#43, epic #39): feature `web` (off by default) adds an axum/WebSocket host (`WebHost`/`WebBridge`, background Tokio runtime thread, sync terminal loop stays sync via latest-frame-wins `watch` frames and an input channel, one `DiffEngine` per connection) and an embedded plain-ES2022 browser client (`web/dist/`, `include_bytes!`, Deno check/lint/fmt only) that renders the semantic display list on one `devicePixelRatio`-aware canvas — frames/bevels/gadgets/scrollbars, charts/gauges from data as vectors, normalized pointer/key/wheel/paste input, reconnect with full resync. Stage L security: loopback-only bind (non-loopback refused), required token (random 32-hex or `--web-token`, constant-time compare, token in the access-URL fragment only) transported as WebSocket subprotocol `token.<token>` or `Authorization: Bearer`, `turbo-tui.v1` subprotocol, loopback Origin check, server-side roles with one controller lease (`--web-control`, viewer input answered `error code=read_only`), 64 KiB/512-event/200 msg/s/8-client limits, CSP `default-src 'self'` + `Cache-Control: no-store`, token-free audit lines. Demo flags `--web-port`/`--web-token`/`--web-control` with a `[web]` startup banner; bidirectional window drag and typing sync between terminal and browser; additive protocol fields `welcome.client`, `snapshot.desktop`/`wm.desktop` (`Option<CellSize>`) and `DiffEngine::message`; integration tests (token/origin/welcome/snapshot, role enforcement, bidirectional drag, resync, lease transfer, HTTP headers) plus unit tests; measured over a real WebSocket: 1,322 bytes per keystroke, 1,587 per drag, loopback ping/pong p50 0.589 ms (ssh-tunnel latency unmeasured — no sshd on the build machine). Documented in `docs/WEB-HOST.md`; decisions in `docs/ADR-dual-ui.md` "Addendum (#43)" (Issue #43)
- Dual UI server side (#42, epic #39): feature `web` (off by default, serialization deps stay optional) adds `RecordingCanvas`, which records the semantic `Canvas` primitives (frame + server-computed `FrameLayout`, bevel, gadget, scrollbar, text/link, fill, style) and the data-widget primitives (charts/gauges/sparklines as data ops, never cells) into one display list per top-level layer rooted at a stable `ViewId`. A versioned JSON protocol (`snapshot`, `wm`, `layer`, `layer_remove`, `cursor`, `resync`, `welcome`, client `input`/`resync_request`/`ack`/`ping`, `protocol: 1`) sits on `Canvas::begin_layer`/`LayerOrigin`, a per-layer diff engine with whole-layer replacement and monotonic revisions, latest-frame-wins single-slot backpressure (`LatestFrame`), and client input mapping (pointer `cell + offset` with the #36 snap rule, keys, wheel, paste). `Application::record_frame` produces the frame; tests cover a demo display-list snapshot, move/typing diffs, protocol round trips, the no-new-dependency guard and bytes per keystroke (1.3 kB) and drag (1.6 kB). Decisions the ADR left open are recorded in `docs/ADR-dual-ui.md` under "Addendum (#42)" (Issue #42)
- Sparkline vertical bars (#88): a multi-row sparkline now draws stacked block bars per column — full `█` blocks from the bottom plus one eighth-block top cell (`▁▂▃▄▅▆▇`, half step `▄`), eight levels per row instead of the braille band's four — by default; `ChartSpec::spark_style` / `Sparkline::with_style(SparkStyle::{Bars, Line})` selects it and `SparkStyle::Line` keeps the previous braille polyline. One-row sparklines and bottom-aligned multi-series bands are unchanged, and the demo's MEM sparkline uses bars (Issue #88)
- Data widgets (#44): `LineChart` (multi-series braille polylines with axes, labels, threshold lines and legend), `BarChart`, `Sparkline` and `Gauge` (bar and barometer), driven by the neutral `data` model (`Point`, `Series`, `ChartSpec`, `GaugeSpec`, `Threshold`, `Severity`) with no styles or glyphs in the spec. `Canvas::draw_chart` / `Canvas::draw_gauge` are semantic primitives with a cell fallback (braille 2×4 dots, block bars, braille barometer needle) that pixel and web canvases can override; chart pens and the series palette live in `Theme` (`chart_axis/grid/label/series/warning/critical/gauge_track`) with JSON defaults. Live updates arrive as `EventKind::Data` broadcast events addressed by key and mark only the matching widget dirty; `Application::invalidate_dirty_views` narrows the repaint to that rectangle so unrelated windows stay untouched. The demo gains a "System monitor" window fed from `/proc/stat` and `/proc/meminfo` (no new dependency); snapshot tests cover all four widgets and an opt-in tmux scenario asserts the window updates live.
- Look-owned frame geometry: public `FrameLayout`/`FrameHit`/`FrameScrollbars` in `canvas` and a crate-internal `cell_skin::frame_layout(rect, &FrameSpec)`. Frame drawing and every `Frame` hit-test (close/minimize/maximize, title bar, resize grip) plus scrollbar draw/hover/click now query the same layout, so click areas cannot drift from the pixels (Issue #51)
- Configurable text cursor shape via DECSCUSR: `Theme::cursor_shape`/`cursor_blink` (JSON `cursor.shape`/`cursor.blink`), `View::cursor_shape()` per-context override, `Terminal::set_cursor_style`/`reset_cursor_style` with restore-on-exit, Insert toggles bar/block in `Memo`/`Editor`, and `cursor.width_px` (default 2) for the pixel-mode caret (Issue #80)
- Scrollbar behaviour (#78): with a zero range (content fits) the bar draws no thumb, uses the new `scrollbar_track_disabled` / `scrollbar_thumb_disabled` / `scrollbar_arrows_disabled` pens and swallows clicks; the minimum thumb length is a theme setting (`scrollbar.thumb_min_h` / `thumb_min_v`, default 1) used by both the position maths and hit-testing, and `scrollbar_inactive: "dim" | "hidden"` hides unfocused scrollbars entirely so the frame border shows (Windows and Windows Classic themes use `hidden`, Turbo Vision keeps `dim`)
- Editor/Memo text selection: mouse (click, drag, double-click word, triple-click line, shift-click, edge auto-scroll), keyboard (Shift+arrows/Home/End/PgUp/PgDn, Ctrl+A), selection replace/delete, clipboard copy/cut/paste with the internal clipboard plus OSC 52 emission, and grapheme-safe boundaries; the selection pen patches over syntax colours and bold (Issue #72)
- New `Workbench` theme (`themes/workbench.json`) for text mode: Amiga OS 3.9 palette, single-line frames, left close gadget, Workbench menu/status/button/scrollbar look; all text pairs reach ≥ 4.5:1 contrast, covered by a unit test (Issue #37)
- Inline link model in `turbo_tui::core`: `Link`, `LinkId`, `LinkTarget`, `LinkTable`; `Cell` carries an optional link id; `Canvas::draw_text_link` with a plain-text default and `CellCanvas` link-aware writing (Issue #57, part of #54)
- OSC 8 hyperlink emission with URL sanitisation/scheme allowlist and capability detection (override, XTVERSION answer mapping, terminal env, tmux/screen) with an off-by-default safe fallback (Issue #58, part of #54)
- Link theme pens: `link`, `link_hover`, `link_visited` in `Theme`, JSON themes and all 7 shipped themes, with WCAG AA contrast tests (Issue #63, part of #54/#59)
- In-app link interaction: `LinkLabel`, link hover/activate events, `CM_OPEN_LINK`, `Application::take_open_link`, platform opener (xdg-open/open/wslview/cmd) and demo links (Issue #64, part of #54/#59)
- Opt-in tmux end-to-end harness (`tests/e2e.rs`, `tests/e2e/harness.rs`, `tests/e2e/scenarios.rs`): starts an isolated 80×24 tmux pane, parses `capture-pane -e` into a cell grid (SGR colours/attributes, wide graphemes, window frames, cursor) and drives mouse/keyboard input to cover drag underline streaks, scrollbar interaction, editor background after scrolling, per-theme cursor visibility and link activation; run with `TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored` (Issue #74)
- Turbo Vision `GrowMode` flags (`GROW_LO_X`/`GROW_LO_Y`/`GROW_HI_X`/`GROW_HI_Y`/`GROW_ALL`/`GROW_REL`) applied by `Container::set_bounds`: low and high edges follow the container delta independently, `GROW_ALL` keeps the size and translates with the resize (Turbo Vision `gfGrowAll`), `GROW_REL` maps proportionally; content views default to `GROW_HI_X | GROW_HI_Y`, and Builder Lite exposes `.with_grow_mode()` (Issue #77)
- The ListBox embedded scrollbar now reuses the shared `ScrollBar` (hover, active/inactive styling, arrows, track paging and thumb drag) instead of a hand-drawn bar (Issue #77)

### Changed
- Docs: the pixel engine is referred to by its public name, FourSix, throughout the documentation (Issue #107)
- Chart time axis (#88): `Sparkline` (bars and braille line) and `LineChart` now map the x range onto one time bucket per plot column instead of spreading the samples with `(width - 1)`, so widening a widget raises the resolution instead of stretching the time axis and opening gaps between bars. Samples that share a column are aggregated (max for bars, mean for lines), sparse columns hold the previous value, and columns before the first/after the last sample stay empty, so the plotted range never has a hole. New `ChartResolution` / `ChartSpec::resolution(bounds)` / widget `resolution()` report the column count and x step per column and follow a resize; the demo's System monitor samples at that step (bounded 100 ms..1 s) with a 60 s history, and e2e scenario 13 asserts the 0 s..60 s labels survive the resize with no blank bar column inside the range (Issue #88)
- `GadgetState` is now exactly `Normal`/`Hover`/`Pressed`, aligned 1:1 with `foursix-look`; window focus and drag moved onto `FrameSpec.active`/`FrameSpec.dragging` and the cell look folds them back into the inactive and drag-time pens. `FrameSpec` gained `scrollbars: FrameScrollbars`. Cell output stays byte-identical and no dependency on the private look crate was added (Issue #51)

### Fixed
- Real-browser rendering fixes (#97): the title run is clamped to the remaining characters (no repeated `undefined`), the canvas paints in integer device pixels with an identity transform (no cell seams), block/box glyphs are geometry, the frame outline is painted last and the bar chart's bars touch; cell hit testing uses the reported cell directly (no sub-cell snap); asset URLs are cache-busted with `?v=<crate version>-<16-hex content hash>` while HTML stays `no-store`; and a new opt-in headless-Chromium end-to-end test checks per-cell dominant colours, seam-free blank cells, click-to-front and a title drag against the terminal buffer.
- Chart bounds on resize (#93): `Container::set_bounds` now applies a child's per-edge `GrowMode` to a
  stored layout anchor (the child rectangle plus the container size it was laid out at) instead of
  incrementally to the current rectangle. Squeezing a container below a child's extent (tile/cascade,
  minimize/restore, a programmatic resize) clamped that child to zero, and the next grow added the full
  delta again, so the child ended up larger than its container: a `LineChart`/`BarChart`/`Sparkline` in
  the demo's System monitor laid out for a window bigger than the visible interior and its content was
  cut off at the frame edge. Shrink/grow cycles now restore every child's slot exactly, and a chart
  moved from outside the layout becomes the new anchor. New `tests/chart_bounds.rs` sweeps chart bounds
  from 0×0 to 90×1 and asserts nothing is drawn outside them, plus a window squeeze/regrow regression;
  container unit tests cover the clamped-regrow, both-axes, bottom-pinned and external-resize cases
  (Issue #93)
- Web UI rendering (#92): the recording surface is the full screen instead of the desktop area, so the
  menu bar and status bar contribute layers and the announced desktop size includes their rows (the old
  surface ended above the status row, so `Application::draw`'s full-frame clip dropped both bars and the
  client letterboxed a grid two rows short); geometric ops (frame, bevel, gadget, scrollbar, chart, gauge)
  now carry the server-side clip rectangle and the browser clips every op to it, so a window or chart
  partly off the desktop no longer overdraws neighbouring layers; the client composites window layers in
  the authoritative `wm.z` order, so a window raised by a drag is painted in front instead of behind the
  other window's title and frame. Adds `web::reference::render_frame` (headless decoder through the same
  cell skin) and `tests/web_render.rs` golden tests comparing the demo display list with the terminal
  buffer cell for cell (initial scene, after a real drag, after a resize, chart window partly off-area)
  (Issue #92)
- Data widgets (#44) now render their labels and units: gauge text like `MEM 62% (5.1/8 GB)`, chart titles plus x/y units, and a sparkline header with the current value; the demo keeps a rolling 60 s window (Issue #44)
- Data widget layout fixes (#44): charts grow on both axes and gauges only in width, the demo anchors the sparkline to the bottom, the multi-row bar gauge fills left to right per row instead of painting one partial block across the whole track, and the top y-axis label no longer disappears into the gutter; an opt-in tmux scenario resizes the window and asserts the chart widens (Issue #44)
- Data widgets (#44) fill their whole area with the theme window background before drawing (charts, sparklines and gauges no longer show black cells on partial data repaints), and a JSON theme that omits the chart or memo/editor pens now derives them from its window interior, selection and accent colours instead of the Turbo Vision palette — Modern-style themes get matching editor and chart backgrounds (Issue #44)
- Sparkline height (#44): a sparkline taller than one row per series now fills each series band with a braille polyline (2×4 dots per cell, keeping the threshold severity colour and bottom alignment) instead of leaving empty rows, so height adds vertical resolution; the demo's System monitor grows to 16 rows (min size 30×16) with a six-row CPU chart and a four-row MEM sparkline pinned to the bottom, keeping the layout overlap-free at minimum size, and the tmux scenario asserts the four sparkline rows stay pinned to the bottom (Issue #44)
- Scrollbar hover is now per part (`ScrollHover::{None, Start, End, Track, Thumb}`): only the hovered arrow, track or thumb receives the hover pen, instead of both arrows. Frame scrollbars and the embedded ListBox scrollbar share the fixed `cell_skin::draw_scrollbar` path; buffer-level unit tests cover every part in both orientations and an opt-in tmux scenario hovers each arrow and asserts that only that cell changes (Issue #82)
- Every built-in and JSON theme now has a visibly distinct hover pen for scrollbar arrows, track and thumb; Dark and Matrix reused their normal pen, and Turbo Vision's pen is now reverse video (Cyan on Blue). A JSON theme that omits `track_hover`, `thumb_hover` or `arrows_hover` derives it by inverting the matching idle pen, and the opt-in hover scenario runs for both Workbench and Turbo Vision (Issue #82)
- OSC 8 hyperlinks carry a stable `id=` parameter, close before every cursor move and at the end of each frame, and suppress the SGR underline when the terminal draws its own link decoration (Windows Terminal double-line and stale-region artefacts); emission is off by default in `Auto` mode while mouse capture is active, because Windows Terminal keeps its hover decoration on old cells — links keep the theme underline and in-app `CM_OPEN_LINK`, and `TURBO_TUI_HYPERLINKS=on` or `HyperlinkMode::On` forces emission; policy documented on `Terminal::set_hyperlinks` and in the README (Issue #68, part of #54)
- Fixed forced-OSC-8 rendering: clipped text now advances by display width for wide graphemes and resets their trailing cells, and the linked emission path uses the cursor-advance shortcut only for adjacent ASCII single-width linked cells — all plain and non-ASCII/wide cells are positioned absolutely, so wide or ambiguous-width characters and shorter-over-longer redraws no longer leave stale terminal cells (Issue #68)
- Fixed stale underline streaks after dragging windows: `Canvas::fill` now resets the complete cell before applying the fill pen, and `Cell::set_style` replaces the modifier set for full-cell writes (`set_string`, `put_char`, `put_symbol`, `fill`) instead of merging it, so back-buffer cells outside a moved window can no longer keep SGR 4 from their previous content. The region `set_style` on `Buffer`/`Canvas` still patches modifiers and colours, so overlays such as a selection band over syntax highlighting keep the underlying bold and foreground (Issue #68)
- Fixed window layout collapse: `Window::update_bounds` resized every child to the full interior, so adding a window to the desktop (`Container::add` → `Window::set_bounds`) or dragging it stacked all labels on the first row. Multi-child windows now keep their relative rows/sizes; only children that filled the old interior stretch. The captured trace confirmed the Links row was already corrupted in our back buffer (`OSC 8: on — forced ono-tui#54/turbo-tui`), which also made most of the visible URL non-clickable (Issue #68)
- `LinkLabel` no longer keeps the bold `link_hover` pen after the pointer leaves, the window moves, or focus changes; focus alone no longer selects the hover pen, so no cell keeps a stale hover underline/bold (Issue #68)
- Link activation now works with a plain click as well as Ctrl+click; the demo reports the opener result in the status bar (Issue #68)
- Added `TURBO_TUI_TRACE=<file>` framed terminal tracing (bytes + back-buffer symbols/modifiers/link ids) with a VT-model replay test and a `tests/fixtures/wt-trace.bin` capture hook; added a demo Control window with plain underlined text to separate Windows Terminal ghost underlines from turbo-tui bugs (Issue #68)
- Fixed the ListBox viewport after a window shrink: `Window::update_bounds` no longer stretches every child (#69), so a partial child kept a taller viewport than the window interior and its scrollbar and rows were clipped — the wheel then moved the selection off-screen and the list looked frozen. Layout children that fit the old interior are now clamped to the shrunk interior while oversized content children keep their size for frame scrolling; the embedded ListBox scrollbar gained mouse handling for its up/down arrows and track paging (Issue #77)
- Window focus now propagates to the interior container and its focused child, which activates embedded scrollbars and makes the Editor/Memo cursor and focus styling visible — this also fixes #71 (the opt-in e2e scenario 4 is promoted from expected-fail to a normal acceptance test). The previous "child filled the old interior" clamp heuristic is superseded: `GrowMode::NONE` children are no longer clamped when a window shrinks (they are clipped, but their logical bounds keep their size) (Issue #77)
- Editor interior repaint: `Editor::draw_highlighted` now fills the complete visible interior with the editor background before drawing text, so empty lines and rows below the last buffer line no longer keep the window background after a resize or scroll. Previously both paths filled only `bounds.height` columns; a unit test with a 30×10 landscape interior and e2e scenario 8 (grip grow/shrink, then scroll to the end and maximize) assert every interior cell keeps the focused memo background. This also fixes #73, so e2e scenario 3 is promoted from expected-fail to a normal acceptance test (Issue #77)
- **Editor frame scrollbar inert (#70):** the window now derives the scrollbar range from the self-scrolling child's `content_size_hint()` and mirrors the child's `scroll_position()` into the frame scrollbars after every event, so arrow, track and thumb clicks drive the Editor and keyboard/wheel scrolling moves the thumb (both axes). The demo no longer pins the editor content size to the interior. `View::is_self_scrolling()` marks a viewport-owning child explicitly, independent of the child's position; `set_scroll_offset()` forwards to it like a scrollbar interaction.

## v0.5.0 — 2026-11-27

### Added
- Semantic `Canvas` drawing primitives: `draw_frame`, `draw_bevel`, `draw_gadget`, `draw_scrollbar` with neutral spec types (`FrameSpec`, `FrameKind`, `FrameGadgets`, `Gadget`, `GadgetState`, `Bevel`, `ScrollSpec`, `ScrollHover`, `Orientation`) and cell rendering in the internal `cell_skin` look module; frame, scrollbar and button draw through them, cell output byte-identical (Issue #35)

### Changed
- Relicensed from MIT to Apache-2.0; versions up to and including v0.4.0 remain MIT (Issue #38)

### Docs
- New `VISION.md`: product vision with the stack (FourSix → turbo-tui → four-code/four-office), principles, target groups, milestones M1–M4 and non-goals; linked from README, ROADMAP and AGENTS.md (Issue #46)
- Backend plan marked as implemented in v0.4.0 (Issue #23)

## v0.4.0 — 2026-11-27

### Performance
- Event coalescing in the event loop against drag/mouse lag (Issue #7)
  - New `Application::handle_crossterm_events(&[crossterm::Event])` batch API; the existing single-event `handle_crossterm_event()` is unchanged (no API break)
  - Pure, terminal-free `coalesce_mouse_motion_events()` collapses consecutive `Moved`/`Drag` runs to their last event; keys, button (`Down`/`Up`), scroll and resize events are preserved complete and in order
  - Demo now drains the pending queue (`poll(Duration::ZERO)`) and draws a single frame per batch, capped at ~60 fps — window drag/resize no longer trails the mouse

### Refactor
- Core type seam: new `turbo_tui::core` module re-exporting `Buffer`, `Cell`, `Position`, `Rect`, `Color`, `Modifier`, `Style`; all crate/test/example imports now go through it (prepares the own backend, epic #10, issue #13)
- Own core types: `turbo_tui::core` now provides its own `Rect`, `Position`, `Color`, `Modifier`, `Style`, `Cell` and `Buffer` (Ratatui-compatible API subset, wide-character aware via `unicode-width` + `unicode-segmentation`), used directly throughout the crate (epic #10, issue #14)
- New `turbo_tui::canvas` module: `Canvas` trait (`metric`, `area`, `draw_text`, `put_char`, `fill`, `set_style`, `set_cursor`) and `CellCanvas` wrapping `&mut Buffer`, with a temporary `buffer_mut()` escape hatch (epic #10, issue #16)
- S5a: core views (frame, window, desktop) draw via `Canvas` primitives; the temporary `buffer_mut()` escape hatch is gone from the core view group (epic #10, issue #17)
- S5b: bars and menus (horizontal_bar, menu_box) draw via `Canvas` primitives; the `buffer_mut()` escape hatch is gone from this group (epic #10, issue #18)
- S5c: widgets (button, static_text, input_line, listbox, scrollbar) draw via `Canvas` primitives; the `buffer_mut()` escape hatch is gone from this group (epic #10, issue #19)
- S5d: editor/memo draw via `Canvas` primitives; the `buffer_mut()` escape hatch is now unused by all views (epic #10, issue #20)

### Changed (BREAKING)
- Own terminal backend: `turbo_tui::terminal::Terminal<W: Write>` (persistent front/back buffers, cell diff via crossterm, cursor handling) and `TestTerminal` replace Ratatui's `Terminal`/`Frame` and `TestBackend`.
- `Application::draw(&mut dyn Canvas) -> Option<Position>` replaces `Application::draw(&mut ratatui::Frame)` (returns the cursor position). Part of the v0.4.0 breaking release. (The S3 intermediate used `&mut core::Buffer`; superseded by the S4 `Canvas` form.)
- `View::draw(&self, canvas: &mut dyn Canvas, clip: Rect)` replaces the `&mut Buffer` signature; `Application::draw` now takes `&mut dyn Canvas`. All views were migrated to `Canvas` primitives across S5a–S5d; the `buffer_mut()` escape hatch was removed in S6.

### Migration (v0.4.0)
- **Core types moved:** `Buffer`, `Cell`, `Position`, `Rect`, `Color`, `Modifier` and `Style` now live in `turbo_tui::core` with turbo-tui's own implementations (Ratatui-compatible API). Replace `use ratatui::{buffer,layout,style}::…` with `use turbo_tui::core::…`.
- **Application rendering:** `Application::draw(&mut self, canvas: &mut dyn Canvas) -> Option<Position>` replaces `Application::draw(&mut ratatui::Frame)`. The application no longer owns a terminal; callers supply the canvas.
- **View rendering:** `View::draw(&self, canvas: &mut dyn Canvas, clip: Rect)` replaces the `&mut Buffer` signature. The temporary `Canvas::buffer_mut()` escape hatch has been removed.
- **Terminal backend:** `turbo_tui::terminal::Terminal<W: Write>` and `TestTerminal` replace Ratatui's `Terminal`/`CrosstermBackend`/`TestBackend`.
- **Dependency:** The `ratatui` dependency is removed; rendering now runs on turbo-tui's own cell backend.

## v0.3.2 — 2026-05-26

### Added
- Integration tests restored and rewritten for v0.3.1+ API
  - Overlay dismiss tests (Escape, outside click)
  - Window drag lifecycle tests using `Window::is_dragging()` flag
  - Drop target routing test

### Notes
- 431 unit tests + 8 integration tests + 3 doc tests, all passing

## v0.1.0 (2026-03-21)

### Initial Setup
- Project created: Borland Turbo Vision windowing patterns for Ratatui
- Command system: `CommandId` (u16), `CommandSet` (bitfield), standard command constants
- Standard commands: CM_QUIT, CM_OK, CM_CANCEL, CM_YES, CM_NO, CM_CLOSE, CM_SAVE, etc.
- INTERNAL_COMMAND_BASE (1000) convention: commands >= 1000 don't close dialogs
- 4 tests passing
- ADR-002 written in four-code documenting architecture decisions
- Pattern reference: [turbo-vision-4-rust](https://github.com/aovestdipaperino/turbo-vision-4-rust) (MIT licensed)

### Complete Widget Library
- view.rs: View trait, ViewId (atomic counter), StateFlags, OptionFlags, Event system
- group.rs: Container with Z-order management, three-phase event dispatch
- frame.rs: Window borders with 3 frame types (Window, Dialog, Single), Ratatui rendering
- window.rs: Overlapping windows with drag, resize, zoom toggle
- desktop.rs: Window manager with tile, cascade, click-to-focus
- dialog.rs: Modal dialogs with Escape/Enter handling, INTERNAL_COMMAND_BASE convention
- menu_bar.rs: Horizontal menu bar with dropdown activation, ~X~ hotkeys, Alt+letter
- menu_box.rs: Dropdown menu box with keyboard navigation
- status_line.rs: Context-sensitive status bar with OF_PRE_PROCESS, clickable shortcuts
- scrollbar.rs: Vertical/horizontal scrollbar with draggable thumb
- button.rs: Clickable button with Space/Enter/mouse support
- static_text.rs: Non-interactive text label (left-aligned or centered)
- msgbox.rs: Pre-built message_box, confirm_box, confirm_cancel_box, error_box factories
- 157 tests passing, clippy pedantic clean, zero unsafe code

## v0.2.0-dev (2026-03-21)

### Architecture Rebuild
- **Container:** Renamed `Group` → `Container`, split into submodules (`container/mod.rs`, `dispatch.rs`, `draw.rs`)
- **View trait:** Added deferred event queue (`Event.deferred: Vec<Event>`, `Event::post()`), lifecycle hooks (`on_insert`, `on_remove`, `on_resize`)
- **Frame:** New Smart Border with optional `ScrollBar` integration (no `Box<dyn View>`), hit-test methods
- **Window:** Drag/resize state machine, zoom toggle, interior fill, SF_FOCUSED propagation to Frame
- **Desktop:** Window manager with click-to-front, tile, cascade, background rendering
- **Overlay:** OverlayManager with dismiss-on-escape/click, `calculate_overlay_bounds()` for overflow detection
- **Application:** Central orchestrator — dispatch chain (Overlay→MenuBar→StatusLine→Desktop), deferred event processing, screen resize handling
- **Dialog:** Modal window with Escape→CM_CANCEL, Enter→CM_OK, commands<1000 close dialog

### MsgBox + Demo
- msgbox.rs: Factory functions `message_box()`, `confirm_box()`, `confirm_cancel_box()`, `error_box()`
- demo.rs: Interactive demo using Application struct, MenuBar, StatusLine, 3 windows with buttons

### Stats
- 222 tests passing, clippy pedantic clean, zero unsafe code
- 18 source files, ~8,500+ lines

### Deferred
- MenuBar→Overlay dropdown refactor (using Overlay system instead of self-draw) — planned for v0.2.1

### HorizontalBar Unification (2026-03-22)
- **NEW** `src/horizontal_bar.rs`: Unified `HorizontalBar` struct replacing separate `MenuBar` and `StatusLine`
  - `BarEntry` enum: `Action` (direct command) or `Dropdown` (opens menu box)
  - `DropDirection`: reuses `overlay::DropDirection` — `Down` for menu bar, `Up` for status bar
  - Supports mixed entries: menu bars can have direct actions, status bars can have dropdowns
  - Full keyboard (F10, Esc, arrows, Enter, Alt+letter, key codes) + mouse handling
  - 26 tests
- **Refactored** `menu_bar.rs` → thin backward-compat wrapper (1070→276 lines)
  - `MenuItem`, `Menu` types retained
  - `pub type MenuBar = HorizontalBar` alias
  - `From<Menu> for BarEntry`, `menu_bar_from_menus()` convenience constructor
- **Refactored** `status_line.rs` → thin backward-compat wrapper (664→325 lines)
  - `StatusItem`, `KB_*` constants, `key_matches()` retained
  - `pub type StatusLine = HorizontalBar` alias
  - `From<StatusItem> for BarEntry`, `status_line_from_items()` convenience constructor
- Updated `application.rs` and `examples/demo.rs` to use new API
- Design doc: `docs/DESIGN-horizontal-bar.md`
- 255 tests passing, clippy pedantic clean, zero unsafe code

### Theme Loading Report + Resize Grip Fix (2026-03-22)
- **NEW** `ThemeLoadReport` struct in `theme.rs` — per-file success/error tracking for JSON theme loading
  - `has_errors()`, `loaded_count()`, `error_summary()` helpers
  - `Display` impl for formatted output
- **BREAKING** `load_themes_from_dir()` now returns `Result<ThemeLoadReport, io::Error>` instead of `usize`
  - Directory read failures are propagated as `Err` (no longer silently swallowed)
  - Individual file parse errors collected in `ThemeLoadReport::errors`
  - Theme loading never fails silently anymore
- **FIX** Resize grip character: changed default from '⋱' (U+22F1) to '◢' (U+25E2) everywhere
  - Built-in `turbo_vision()` theme
  - `default_resize_grip_char()` in `theme_json.rs`
  - Fallback in `to_theme()` conversion
  - All 6 JSON theme files already used '◢'
- **NEW** Integration tests: `test_load_dark_json_from_disk`, `test_load_all_theme_files_from_disk`
- Demo updated: `panic!` on theme load failures instead of silent fallback
- 280 tests passing, clippy pedantic clean

### Scrollbar Fixes + Reference Analysis (2026-03-22)
- **Phase 1:** Scrollbar inactive styling
  - 3 new theme fields: `scrollbar_track_inactive`, `scrollbar_thumb_inactive`, `scrollbar_arrows_inactive`
  - `ScrollBar::set_active(bool)` / `is_active()` — controls active vs inactive rendering
  - `Window::set_state()` propagates `SF_FOCUSED` to frame scrollbars via `set_active()`
  - `theme_json.rs`: `ScrollbarSection` gets 3 `#[serde(default)]` inactive fields + `Default` impl for `StyleValue`
- **Phase 2:** Scrollbar hover fix
  - `Frame::update_scrollbar_hover(col, row)` — forwards MouseMoved to scrollbars with correct bounds
  - `Frame::clear_scrollbar_hover()` — clears hover on all scrollbars
  - `Frame::handle_scrollbar_click(col, row, event) -> bool` — handles Down/Drag on scrollbars
  - `Window::handle_event` routes Moved, Down, Drag to frame scrollbars
- **Reference Analysis:** Reviewed Ratatui Component Architecture, Event Handling, Widgets, Builder Lite, TachyonFX, tui-rs demo, gping
  - Architecture decision: View trait stays unified (NOT split into Widget + EventHandler)
  - Adopted: Builder Lite pattern for Window/FrameConfig construction
  - Saved to `docs/RES-0002-reference-projects-architecture.md`
- **Documentation:** Created ARCHITECTURE.md, STANDARDS.md, TESTING.md, ROADMAP.md, PLAN-v0.2.1.md
- 284 tests passing, clippy pedantic clean

### Scrollbar Inactive Fix + Task Bar Shelf (2026-03-22)
- **Scrollbar Inactive Fix:** JSON theme files were missing `track_inactive`, `thumb_inactive`, `arrows_inactive` fields
  - Serde defaults hard-coded Turbo Vision colors (Blue background) — broke all non-TV themes
  - Added proper inactive scrollbar colors to all 6 JSON theme files matching each theme's palette
  - Fixed color typos: `dark.json` `#3c3c3cOD` → `#3c3c3c`, `matrix.json` `#ff505` → `#ff5050`
- **Phase 3: Task Bar Shelf** (PLAN-v0.2.1)
  - Desktop gets `task_shelf_height: u16` — tracks shelf rows for minimized windows
  - `Desktop::recalculate_shelf()` — positions minimized windows left-to-right at desktop bottom
  - Shelf wraps to multiple rows if minimized windows overflow one row
  - `Desktop::effective_area()` — returns desktop bounds minus shelf rows
  - `Window::minimize()` simplified — no longer self-positions, Desktop manages shelf layout
  - `Window::minimized_width()` — public helper for shelf layout calculation
  - `tile()` and `cascade()` skip minimized windows, use `effective_area()`
  - `recalculate_shelf()` called after add_window, close_window, and all event handling
  - 8 new tests: shelf empty, one minimized, multiple tiled, restore, close, tile/cascade skip, effective area
- 292 tests passing, clippy pedantic clean

### Phase 4 + 5: Builder Lite + Lifecycle Hooks (2026-03-22)
- **Phase 4a: FrameConfig struct** (`src/frame.rs`)
  - `FrameConfig` struct with `frame_type`, `closeable`, `resizable`, `minimizable`, `maximizable`, `v_scrollbar`, `h_scrollbar`
  - Named constructors: `FrameConfig::window()`, `FrameConfig::dialog()`, `FrameConfig::panel()`
  - Builder methods: `with_v_scrollbar()`, `with_h_scrollbar()`, `with_closeable()`, `with_resizable()`, `with_minimizable()`, `with_maximizable()`
  - `Frame::from_config(bounds, title, config)` — creates Frame from FrameConfig
  - `Default` impl returns `window()` config
  - Exported in prelude
- **Phase 4b: Window Builder Lite** (`src/window.rs`)
  - `Window::with_config(bounds, title, config)` — constructor from FrameConfig
  - Self-consuming builder methods: `with_min_size()`, `with_drag_limits()`, `with_scrollbars()`, `with_closeable()`, `with_resizable()`, `with_minimized_max_width()`
  - Existing `set_*()` mutators retained for runtime changes
- **Phase 4c: Window Presets** (`src/window.rs`)
  - `Window::editor(bounds, title)` — vertical scrollbar, min 20×8
  - `Window::palette(bounds, title)` — not resizable, not closeable
  - `Window::tool(bounds, title)` — compact min 10×5
- **Phase 5: View Lifecycle Hooks** (`src/view.rs`, `src/container/mod.rs`)
  - `on_focus(&mut self)` — called when view receives focus (SF_FOCUSED set)
  - `on_blur(&mut self)` — called when view loses focus (SF_FOCUSED cleared)
  - Default implementations are no-ops
  - `Container::set_focus_to()` calls `on_blur()` on old child, `on_focus()` on new child
- **Phase 7: JSON Theme Files** — already complete (inactive scrollbar fields added in previous session)
- **Demo updated** to use Builder Lite, Window presets, and showcase scrollbar focus styling
- 313 tests passing, clippy pedantic clean

### Frame Title Centering Fix (2026-03-22)
- **FIX** Title now centers within full frame width, then clips to button tray boundaries
  - Previously centered within available tray space only — looked off-center with close/zoom buttons
  - Adds `'…'` ellipsis character when title is truncated on left or right edge
  - Handles edge cases: very narrow frames, titles shorter than available space
- 4 new tests: centered title, right-truncation ellipsis, no-ellipsis-when-fits, very-narrow-no-crash
- 321 tests passing, clippy pedantic clean

## v0.2.2-dev (2026-03-22)

### F1: MenuBar → Overlay Dropdown Refactor
- **REFACTOR** Dropdown rendering moved from `HorizontalBar` self-draw to `OverlayManager` + `MenuBox`
  - Dropdowns now render above all windows (not clipped by bar's clip area)
  - ~200 lines of duplicate drawing/event code removed from `HorizontalBar`
  - `MenuBox` used as the actual overlay view (already existed as standalone widget)
- **Phase 1: MenuBox Enhancement**
  - Added `owner_bar_id: Option<ViewId>` — when set, MenuBox emits commands via event system
  - `confirm_selection()` now sets `event.kind = EventKind::Command(cmd)` when owned by a bar
  - Left/Right arrows post `CM_DROPDOWN_NAVIGATE` deferred event (with direction stored in `navigate_direction`)
  - Backward compat: standalone `MenuBox::result()` still works for non-overlay usage
- **Phase 2: HorizontalBar Simplification**
  - Removed: `draw_dropdown()`, `draw_dropdown_border_row()`, `draw_dropdown_item_row()` (~170 lines)
  - Removed: `dropdown_width()`, `item_at_position()`, `move_down()`, `move_up()`, `selected_command()`, `first_selectable_item()`
  - Removed: `selected_item` field (dropdown item selection now handled by MenuBox)
  - Added: `request_dropdown()` posts `CM_OPEN_DROPDOWN` + stores `pending_dropdown` for Application
  - Added: `navigate_dropdown()` (public) replaces `move_entry()`, called by Application on `CM_DROPDOWN_NAVIGATE`
  - Added: `take_pending_dropdown()`, `dropdown_items_for()`, `dropdown_anchor()` public API for Application
  - F10/Escape/close now post `CM_DROPDOWN_CLOSED` so Application can clean up overlays
- **Phase 3: Application Orchestration**
  - Intercepts `CM_OPEN_DROPDOWN`: creates `MenuBox` overlay via `OverlayManager` with `calculate_overlay_bounds()`
  - Intercepts `CM_DROPDOWN_CLOSED`: pops overlay, resets bar state
  - Intercepts `CM_DROPDOWN_NAVIGATE`: reads direction from MenuBox, pops current overlay, navigates bar, opens next
  - Supports both MenuBar (drops down) and StatusLine (drops up)
- **Phase 4: OverlayManager Dismiss Callback**
  - Outside-click dismiss now posts `CM_DROPDOWN_CLOSED` so owning bar resets `active_dropdown`
  - Escape dismiss already posted `CM_DROPDOWN_CLOSED` (added in Phase 3)
  - Added `overlays_iter()` for Application to inspect overlay contents
- **New Commands:** `CM_OPEN_DROPDOWN` (1010), `CM_DROPDOWN_CLOSED` (1011), `CM_DROPDOWN_NAVIGATE` (1012)
- 331 tests passing (was 321), clippy pedantic clean
- Plan: `docs/PLAN-v0.2.2.md`

### F2: Minimized Window Tray Fix (2026-03-22)
- **FIX** Frame now draws at `height=1` — minimized windows visible in task shelf
  - `Frame::draw()` guard changed from `height < 2` to `height < 1`
  - 1-row frame: draws only top border (corners, horizontal line, close button, title)
  - Side borders, scrollbars, bottom border skipped at `height < 2`
- **FIX** `ButtonTray` suppresses minimize/maximize buttons at `height ≤ 1`
  - Both `draw()` and `build_button_tray()` (hit-testing) consistent
  - Minimized windows show only: `[■] Title [×]` (close + title)
- **FIX** Hit-test methods guard against `height ≤ 1`:
  - `is_minimize_button()`, `is_maximize_button()`, `is_resize_handle()` → return `false`
  - `is_close_button()` still works (close button valid at any height)
- Added `has_close_button()` public accessor on Frame
- 4 new tests: height=1 draw, no min/max buttons, close button works, title visible
- 335 tests passing, clippy pedantic clean

## v0.3-dev (2026-03-29)

### Ratatui 0.30 Upgrade
- Upgraded ratatui 0.29 → 0.30, crossterm 0.28 retained — zero API breaks

### Bug Fixes
- **Bug 1:** HorizontalBar Alt+Char fallthrough — `Alt+X` (and other Alt+letter combos) now falls through to `handle_key_code_match()` when no hotkey match found. Previously the Alt+Char arm matched but silently dropped the event.
- **Bug 2:** Window resize propagation — `update_bounds()` now resizes all interior children to fill the new interior rect. Previously `Container::set_bounds()` only propagated position deltas, not size changes.
- **Bug 3:** Container auto-focus — `Container::add()` now auto-focuses the first focusable child. Previously `self.focused` was never set, so Key events never reached any child.

### Cursor Position Support
- **View trait:** Added `cursor_position() -> Option<Position>` (default `None`)
- **Container:** `cursor_position()` queries focused child
- **Window:** View impl delegates `cursor_position()` to interior container
- **Desktop:** `cursor_position()` queries windows container
- **Application:** `draw()` calls `frame.set_cursor_position()` from desktop (only when no overlays active)
- **Window::editor() preset:** Changed to `with_scrollbars(true, true)` — both vertical and horizontal scrollbars

### Tests
- 353 tests passing (was 335), clippy pedantic clean
- New tests: `test_alt_x_falls_through_to_key_code_match`, `test_window_resize_updates_child_bounds`, `test_container_add_auto_focuses_first_focusable_child`, `test_container_add_non_focusable_child_does_not_set_focus`

### Desktop Drag Limits Fix (2026-03-29)
- **FIX** `Desktop::set_bounds()` now updates `drag_limits` on all existing windows when terminal resizes
  - Previously, windows created before a terminal resize kept stale drag limits (zero drag range if window filled entire desktop)
  - New test: `test_desktop_set_bounds_updates_drag_limits`
- 357 tests passing (was 353), clippy pedantic clean

## v0.3.1 (2026-05-26)

### Ratatui 0.30 Upgrade
- Upgraded ratatui 0.29 → 0.30, crossterm 0.28 retained — zero API breaks

### Scrollbar Auto-Visibility
- **NEW** `content_size_hint()` — View trait method for reporting content dimensions vs viewport size
- **NEW** `content_size` field on `Window` — stores interior content size hint
- **NEW** `Window::set_content_size()` / `content_size()` — set/get content dimensions for scrollbar auto-visibility
- **Auto-hide:** Scrollbars automatically hide when content fits within viewport (content_size ≤ bounds)
- **Show on scroll:** Scrollbars appear/pulse when content overflows and view scrolls

### Scrollbar Hover States
- **NEW** `scrollbar_track_hover` theme field — hover state for scrollbar track
- **Track hover state** — entire track shows hover state when mouse is over it (not just thumb)
- **Thumb drag support** — dragging thumb via mouse already implemented

### Scrollbar Thumb Sync
- **NEW** `View::scroll_position() -> Option<Position>` — queries current scroll position from interior view
- **NEW** `View::scroll_to()` — commands interior view to scroll to a specific position

### Windowing System Improvements
- **Desktop `set_bounds()` fix** — updates drag_limits on all existing windows on terminal resize
- **Frame auto-visibility** — frame border now draws (height=1) when scrollbars force visibility

### Bug Fixes
- **Bug 1:** HorizontalBar Alt+Char fallthrough — `Alt+X` falls through to `handle_key_code_match()` when no hotkey
- **Bug 2:** Window resize propagation — `update_bounds()` resizes all interior children to fill new interior rect
- **Bug 3:** Container auto-focus — `Container::add()` auto-focuses first focusable child
- **Bug 4:** Cursor position support — all views propagate `cursor_position()`

### Dropdown Close on Mouse
- Dropdown menus now close when clicking outside (via OverlayManager outside-click dismiss)

### Draw Border When Scrollbar Hidden (Auto Visibility)
- Frame now draws border even when scrollbar is hidden (respects auto-visibility state)
- Previously hidden scrollbar caused no border to be drawn

### Tests
- 360+ tests passing, clippy pedantic clean

## [0.2.2] - 2026-03-22

### Added
- **MenuBar → Overlay dropdown refactor:** Dropdown rendering moved from `HorizontalBar` self-draw to `OverlayManager` + `MenuBox`.
  - Dropdowns now render above all windows and are not clipped by the bar's clip area.
  - New commands: `CM_OPEN_DROPDOWN` (1010), `CM_DROPDOWN_CLOSED` (1011), `CM_DROPDOWN_NAVIGATE` (1012).
  - `MenuBox` emits commands via the event system when owned by a bar; supports Left/Right arrow navigation across dropdowns.
  - `OverlayManager` dismiss callback posts `CM_DROPDOWN_CLOSED` on outside-click.
  - ~170–200 lines of duplicate drawing/event code removed from `HorizontalBar`.
- 335 tests passing, clippy pedantic clean.

### Fixed
- **Minimized window tray visibility:** `Frame::draw()` now renders at `height = 1` (changed guard from `height < 2` to `height < 1`); draws top border, corners, close button, and title at 1-row height.
- **Minimized window buttons:** `ButtonTray` suppresses minimize/maximize buttons when `height ≤ 1`; hit-test methods (`is_minimize_button`, `is_maximize_button`, `is_resize_handle`) return `false` at `height ≤ 1`.
- **Close button on minimized windows:** `is_close_button()` remains functional at any height; `has_close_button()` accessor added to `Frame`.

[0.1.0]: https://github.com/four-bytes/turbo-tui/releases/tag/v0.1.0
[0.2.0]: https://github.com/four-bytes/turbo-tui/releases/tag/v0.2.0
[0.2.1]: https://github.com/four-bytes/turbo-tui/releases/tag/v0.2.1
[0.2.2]: https://github.com/four-bytes/turbo-tui/releases/tag/v0.2.2

## [0.2.3] - 2026-05-25

### Added
- `Application::post_event()` for background thread event injection into the running application loop.
- Updated demo to showcase scrollbar fix and `post_event()` usage.

### Fixed
- **Scrollbar thumb positioning:** mouse click now correctly maps to the middle of thumb positions; only the area between arrow buttons counts for thumb positioning.
- **Ratatui 0.30 upgrade:** upgraded from 0.29 to 0.30 with zero API breaks.

[0.2.3]: https://github.com/four-bytes/turbo-tui/releases/tag/v0.2.3

## [0.2.4] - 2026-05-26

### Added
- **Drag-and-drop state machine:** New drag-and-drop support with `CM_DRAG_START`, `CM_DRAG_MOVE`, `CM_DRAG_END` commands for tracking drag operations.
  - `Application::start_drag(origin, payload)` — starts a drag with an arbitrary `Box<dyn Any>` payload.
  - `Application::end_drag()` — ends the current drag and clears payload.
  - `Application::drag_payload()` — returns a reference to the current drag payload.
  - `Application::is_dragging()` — returns `true` while a drag is in progress.
  - `Application::drag_origin()` — returns the position where the drag started.
  - `Container::dispatch_event()` posts `CM_DRAG_START`/`CM_DRAG_MOVE`/`CM_DRAG_END` as deferred events on Left mouse button interactions.
  - 435 tests passing, clippy pedantic clean.

[0.2.4]: https://github.com/four-bytes/turbo-tui/releases/tag/v0.2.4

## [0.3.0] - 2026-05-26

### Added
- **Memo widget:** Multi-line text editor (`src/memo.rs`) with full keyboard navigation
  - Text insertion/deletion, Enter for newlines, Backspace/Delete
  - Cursor movement: Up/Down/Left/Right, Home/End, PageUp/PageDown
  - Mouse click to place cursor, auto-scrolling to keep cursor visible
  - `content_size_hint()` for parent window scrollbar support
  - `scroll_to()` / `scroll_position()` for external scrollbar sync
  - Terminal cursor placement via `cursor_position()` when focused
  - 22 tests, 0 unsafe code
- **Syntax highlighting system:** (`src/syntax.rs`)
  - `SyntaxHighlighter` trait with `highlight(&self, line) -> Vec<(Style, &str)>`
  - `PlainTextHighlighter` — no styling (default)
  - `RustHighlighter` — basic highlighting for Rust keywords, strings, comments,
    character literals, numbers, attributes, and built-in types
  - 8 tests, 0 unsafe code
- **Editor widget:** (`src/editor.rs`) — combines Memo + syntax + file I/O
  - `Editor::new(bounds)` — empty editor with default PlainTextHighlighter
  - `Editor::with_file(path)` — Builder Lite load from file
  - `load(path)` / `save()` / `save_as(path)` — file I/O operations
  - `set_highlighter(Box<dyn SyntaxHighlighter>)` — configurable highlighting
  - `search(query)` — find all occurrences, returns `Vec<(line, col)>`
  - `replace(query, replacement)` — replace all, returns count
  - Ctrl+S shortcut for save, delegates all other events to Memo
  - `content_size_hint()`, `scroll_to()`, `scroll_position()` forwarded to Memo
  - 10 tests, 0 unsafe code
- **Theme memo styles:** `memo_normal` (Yellow on Blue) and `memo_focused` (White on Blue, Bold)
  - Added to Theme struct with default Turbo Vision colors
  - Added to style-bg test to ensure no bleed-through
- **Demo updated:** Added editor window loading `examples/demo.rs` with RustHighlighter
  - Editor placed in scrollable window with both scrollbars
- **Public exports:** `pub mod memo`, `pub mod syntax`, `pub mod editor` in lib.rs
  - Prelude exports: `Memo`, `Editor`, `SyntaxHighlighter`, `PlainTextHighlighter`, `RustHighlighter`
- 397 tests passing, clippy pedantic clean, zero unsafe code

[0.3.0]: https://github.com/four-bytes/turbo-tui/releases/tag/v0.3.0
