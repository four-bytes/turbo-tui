# Text cursor shape (DECSCUSR)

In cell mode the terminal draws the text cursor, so turbo-tui can choose its
**shape** and whether it **blinks** — not its pixel width. Pixel mode (#34) will
draw the caret itself and use `cursor.width_px`.

## Theme and JSON fields

| Field | Type | Default | Meaning |
|-------|------|---------|---------|
| `cursor_shape` / `cursor.shape` | `block` \| `underline` \| `bar` | `block` | DECSCUSR shape |
| `cursor_blink` / `cursor.blink` | `bool` | `true` | Blinking (odd code) or steady (even code) |
| `cursor_width_px` / `cursor.width_px` | `u16` | `2` | Caret width in pixel mode (#34) |

Rust:

```rust
use turbo_tui::cursor::{CursorShape, CursorStyle};

let style: CursorStyle = turbo_tui::theme::with_current(|t| t.cursor_style());
let bar = style.with_shape(CursorShape::Bar);
```

JSON theme (optional — legacy themes without a `cursor` section keep the
defaults above):

```json
"cursor": { "shape": "bar", "blink": true, "width_px": 2 }
```

## DECSCUSR codes

The sequence is `CSI n SP q` (`ESC [ n SP q`):

| Code | Shape | Blink |
|------|-------|-------|
| 1 | block | blinking |
| 2 | block | steady |
| 3 | underline | blinking |
| 4 | underline | steady |
| 5 | bar | blinking |
| 6 | bar | steady |
| 0 | terminal default | — |

`CursorStyle::bytes()` produces the 5-byte sequence; sending `CSI 0 SP q`
(`DECSCUSR_DEFAULT`) restores the terminal's own setting.

## Per-context override

`View::cursor_shape()` may return a shape for the focused view. The application
resolves the final style as:

1. theme `cursor_shape` + `cursor_blink`, then
2. the focused view's `cursor_shape()` (when no overlay is active).

`Memo`/`Editor` return `bar` in insert mode and `block` in overwrite mode; the
`Insert` key toggles between them (Borland editor convention). Ctrl+Insert
(copy) and Shift+Insert (paste) are unchanged.

```rust
let style = app.cursor_style();
terminal.set_cursor_style(style);
terminal.draw(|buf| app.draw(&mut CellCanvas::new(buf)))?;
```

## Restore on exit

The style is emitted only while a cursor is visible. After the event loop,
show the cursor and then reset the style — in that order, so the reset is not
overwritten by a later show:

```rust
terminal.show_cursor()?;
terminal.reset_cursor_style()?;
```

`reset_cursor_style()` writes `CSI 0 SP q`, so the terminal returns to its own
cursor preference. Call it as the last cursor operation before leaving the
alternate screen.

## Terminals

### Windows Terminal

- `"cursorShape": "bar"` (Settings → Profiles → Defaults → Appearance → Cursor
  shape) selects DECSCUSR 5/6. turbo-tui's theme/context override then switches
  between bar and block as usual.
- Windows Terminal has **no bar-width/thickness setting** (open request
  [microsoft/terminal#9680](https://github.com/microsoft/terminal/issues/9680)).
  Its `cursorHeight` (1–100) only applies to `cursorShape: "vintage"`.
  A 2 px bar is therefore not configurable in WT cell mode — that is exactly
  what `cursor.width_px` (default 2) will control in pixel mode (#34), where
  turbo-tui draws the caret itself.

### WezTerm

WezTerm can set the bar thickness directly:

```lua
config.default_cursor_style = "SteadyBar"   -- or "BlinkingBar"
config.cursor_thickness = "2px"
```
