//! Canvas abstraction for view rendering.
//!
//! A [`Canvas`] is the drawing surface a view renders onto. The design keeps
//! the rendering API independent from the concrete backing store: the
//! current implementation ([`CellCanvas`]) draws into a [`Buffer`], while
//! future canvases (e.g. a sub-cell graphics canvas) can expose a different
//! [`Canvas::metric`] without changing any view code.

use crate::core::{Buffer, LayerOrigin, Link, Position, Rect, Style};
use crate::view::ViewId;

// ============================================================================
// Semantic drawing types
// ============================================================================
//
// These types are deliberately neutral: they contain no theme, style or
// cell-encoding data, so they can move to a shared crate without an API break.
// All character/theme behaviour lives in the crate-internal `cell_skin` module.

/// Visual elevation of a bevel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bevel {
    /// The surface appears to rise out of the background.
    Raised,
    /// The surface appears to sink into the background.
    Recessed,
}

/// A direction used by arrow gadgets and scrollbars.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Upwards.
    Up,
    /// Downwards.
    Down,
    /// Towards the left.
    Left,
    /// Towards the right.
    Right,
}

/// A small frame control rendered on the title bar or border.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gadget {
    /// Close button.
    Close,
    /// Maximize/zoom button.
    Zoom,
    /// Minimize/depth button.
    Depth,
    /// Resize grip in the bottom-right corner.
    Size,
    /// Directional arrow.
    Arrow(Direction),
}

/// Interaction state of a single gadget.
///
/// Exactly the three interaction states of `foursix_look::GadgetState`. Focus
/// (`active`) and dragging are window state and live on [`FrameSpec`], so the
/// cell look resolves inactive and drag-time styles from
/// [`FrameSpec::active`] / [`FrameSpec::dragging`] instead of a gadget variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GadgetState {
    /// Idle and focused.
    #[default]
    Normal,
    /// Currently hovered by the pointer.
    Hover,
    /// Currently pressed.
    Pressed,
}

/// Orientation of a scrollbar (or another one-dimensional element).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Orientation {
    /// Vertical orientation.
    Vertical,
    /// Horizontal orientation.
    Horizontal,
}

/// Which scrollbar element is hovered.
///
/// turbo-tui models hover per part (`Start`/`End`/`Track`/`Thumb`, see #83) so
/// only the hovered arrow lights up. `foursix-look` still collapses the two
/// arrows into `Arrow`; this enum is the finer form and will be the one
/// re-exported once the look crate adopts per-part hover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollHover {
    /// Nothing is hovered.
    #[default]
    None,
    /// The start arrow (up for vertical, left for horizontal) is hovered.
    Start,
    /// The end arrow (down for vertical, right for horizontal) is hovered.
    End,
    /// The empty track is hovered.
    Track,
    /// The thumb is hovered.
    Thumb,
}

/// The kind of frame to render.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameKind {
    /// Regular overlapping window.
    Window,
    /// Modal dialog.
    Dialog,
    /// Single-line group/panel frame.
    Single,
}

/// Presence and state of the interactive frame gadgets.
///
/// `None` means the gadget is not shown at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameGadgets {
    /// Close button.
    pub close: Option<GadgetState>,
    /// Minimize button.
    pub minimize: Option<GadgetState>,
    /// Maximize/zoom button.
    pub maximize: Option<GadgetState>,
    /// Resize grip in the bottom-right corner.
    pub resize_grip: Option<GadgetState>,
}

/// Which scrollbars of a frame are visible.
///
/// Mirrors `foursix_look::FrameScrollbars`. The cell look draws its scrollbars
/// on the frame border, so the requested side is reserved there rather than
/// carved out of the client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FrameScrollbars {
    /// A vertical scrollbar on the right frame edge.
    pub vertical: bool,
    /// A horizontal scrollbar on the bottom frame edge.
    pub horizontal: bool,
}

impl FrameScrollbars {
    /// No scrollbar.
    pub const NONE: Self = Self::new(false, false);
    /// Both scrollbars.
    pub const BOTH: Self = Self::new(true, true);

    /// Builds a scrollbar presence pair.
    #[must_use]
    pub const fn new(vertical: bool, horizontal: bool) -> Self {
        Self {
            vertical,
            horizontal,
        }
    }
}

/// Semantic description of a frame border, title and gadgets.
///
/// This is the neutral input to [`Canvas::draw_frame`] and to the look-owned
/// `frame_layout`, which returns the geometry used by drawing *and*
/// hit-testing (see [`FrameLayout`]). It mirrors `foursix_look::FrameSpec`:
/// focus and drag are frame state, never gadget state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameSpec<'a> {
    /// Frame title (without the surrounding spaces).
    pub title: &'a str,
    /// Frame kind.
    pub kind: FrameKind,
    /// Whether the owning window is focused.
    pub active: bool,
    /// Whether the owning window is being dragged or resized.
    pub dragging: bool,
    /// Presence and state of the frame gadgets.
    pub gadgets: FrameGadgets,
    /// Which scrollbars the frame shows.
    pub scrollbars: FrameScrollbars,
}

/// Semantic description of a scrollbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollSpec {
    /// Offset from the minimum (`value - min`).
    pub position: i32,
    /// Scroll range (`max - min`), at least zero.
    pub total: i32,
    /// Page/visible size; semantic only, not used by the cell fallback.
    pub visible: i32,
    /// Whether the owning window is focused.
    pub active: bool,
    /// Which element the pointer currently hovers.
    pub hover: ScrollHover,
    /// Whether the owning window is being dragged.
    pub dragging: bool,
}

/// Geometry of a look-owned frame, shared by drawing and hit-testing.
///
/// Mirrors `foursix_look::FrameLayout`. The cell look fills it from the theme's
/// button tray, so the rectangles a frame draws and the rectangles it hits are
/// the same by construction. `title_bar` is the full title row including the
/// gadget boxes; `title_text` is the clamped area available to the centered
/// title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameLayout {
    /// The full frame rectangle.
    pub outer: Rect,
    /// The title bar, including its gadgets.
    pub title_bar: Rect,
    /// The area for the title text, clipped by the gadget boxes.
    pub title_text: Rect,
    /// The interior content rectangle.
    pub client: Rect,
    /// Positioned gadget rectangles.
    pub gadgets: Vec<(Gadget, Rect)>,
    /// Resize grip in the bottom-right corner.
    pub resize_grip: Option<Rect>,
    /// Scrollbar rectangles as `[vertical, horizontal]`.
    pub scrollbars: [Option<Rect>; 2],
}

impl FrameLayout {
    /// An empty layout anchored at the frame position.
    #[must_use]
    pub fn empty(outer: Rect) -> Self {
        let empty = Rect::new(outer.x, outer.y, 0, 0);
        Self {
            outer,
            title_bar: empty,
            title_text: empty,
            client: empty,
            gadgets: Vec::new(),
            resize_grip: None,
            scrollbars: [None, None],
        }
    }

    /// The rectangle of a positioned gadget.
    #[must_use]
    pub fn gadget(&self, kind: Gadget) -> Option<Rect> {
        self.gadgets
            .iter()
            .find_map(|(candidate, rect)| (*candidate == kind).then_some(*rect))
    }

    /// The rectangle of one scrollbar, if the frame shows it.
    #[must_use]
    pub fn scrollbar(&self, orientation: Orientation) -> Option<Rect> {
        match orientation {
            Orientation::Vertical => self.scrollbars[0],
            Orientation::Horizontal => self.scrollbars[1],
        }
    }

    /// Classifies a single point as a gadget, grip, scrollbar, client or title.
    ///
    /// Gadgets win over the title on overlap, so the drawn control is always the
    /// one a click reaches.
    #[must_use]
    pub fn hit(&self, point: Position) -> Option<FrameHit> {
        if !self.outer.contains(point) {
            return None;
        }
        for (kind, rect) in &self.gadgets {
            if rect.contains(point) {
                return Some(FrameHit::Gadget(*kind));
            }
        }
        if self.resize_grip.is_some_and(|rect| rect.contains(point)) {
            return Some(FrameHit::ResizeGrip);
        }
        for (index, rect) in self.scrollbars.iter().enumerate() {
            if rect.is_some_and(|rect| rect.contains(point)) {
                let orientation = if index == 0 {
                    Orientation::Vertical
                } else {
                    Orientation::Horizontal
                };
                return Some(FrameHit::Scrollbar(orientation));
            }
        }
        if self.client.contains(point) {
            return Some(FrameHit::Client);
        }
        if self.title_bar.contains(point) {
            return Some(FrameHit::Title);
        }
        None
    }
}

/// Which part of a frame a point hits.
///
/// Mirrors `foursix_look::FrameHit`; the cell look exposes the same parts to
/// the frame's hit-testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameHit {
    /// The title bar outside the gadgets.
    Title,
    /// The interior content area.
    Client,
    /// One of the title-bar or size gadgets.
    Gadget(Gadget),
    /// The resize grip.
    ResizeGrip,
    /// A scrollbar.
    Scrollbar(Orientation),
}

/// A drawing surface for views.
///
/// Coordinates are expressed in canvas units. For [`CellCanvas`] one unit is
/// exactly one terminal cell, so all coordinates are plain terminal columns
/// and rows.
pub trait Canvas {
    /// Width and height of one character in canvas units.
    ///
    /// [`CellCanvas`] returns `(1, 1)`.
    fn metric(&self) -> (u16, u16) {
        (1, 1)
    }

    /// The rectangle covered by this canvas.
    fn area(&self) -> Rect;
    /// Whether this canvas renders sub-cell layer positions exactly.
    ///
    /// Cell canvases snap to the cell grid (`false`); pixel and recording
    /// canvases apply the layer offset (`true`).
    fn supports_subcell(&self) -> bool {
        false
    }

    /// Whether the canvas needs a complete frame instead of the dirty region.
    ///
    /// `CellCanvas` benefits from partial repaints, so it returns `false`.
    /// A recording canvas returns `true`: its layers must be complete so a
    /// client can replace them wholesale (see the Dual UI ADR).
    fn requires_full_frame(&self) -> bool {
        false
    }

    /// Starts a new top-level layer at `origin`.
    ///
    /// Only layer roots (windows, bars, overlays) call this; nested views
    /// inherit the layer. Cell canvases ignore it, recording canvases group
    /// their ops by `id`. See `docs/ADR-pixel-geometry.md` (slice 1).
    fn begin_layer(&mut self, _id: ViewId, _origin: LayerOrigin) {}

    /// Ends the layer started by [`Canvas::begin_layer`].
    fn end_layer(&mut self) {}

    /// Draws `text` starting at `(x, y)`, clipped to `clip`.
    fn draw_text(&mut self, x: u16, y: u16, text: &str, style: Style, clip: Rect);

    /// Draws `text` as a link, clipped to `clip`.
    ///
    /// The default implementation draws plain styled text and ignores `link`;
    /// canvases that can carry link ids override it.
    fn draw_text_link(
        &mut self,
        x: u16,
        y: u16,
        text: &str,
        style: Style,
        link: &Link,
        clip: Rect,
    ) {
        let _ = link;
        self.draw_text(x, y, text, style, clip);
    }

    /// Draws a single character at `(x, y)` if it lies inside `clip`.
    fn put_char(&mut self, x: u16, y: u16, ch: char, style: Style, clip: Rect);

    /// Writes a multi-character symbol (e.g. grapheme cluster) at `(x, y)` if
    /// it lies inside `clip`.
    fn put_symbol(&mut self, x: u16, y: u16, symbol: &str, style: Style, clip: Rect);

    /// Fills `rect` with `ch`, clamping to the canvas area.
    fn fill(&mut self, rect: Rect, ch: char, style: Style);

    /// Applies `style` to every cell inside `rect`, patching what is already
    /// there: colors in `style` override, `None` keeps the cell's color, and
    /// modifiers are added/removed rather than replaced. Use it for overlays
    /// (selection over syntax highlighting, hover bands), not for full-cell
    /// writes — see [`Cell::set_style`](crate::core::Cell::set_style).
    fn set_style(&mut self, rect: Rect, style: Style);

    /// Places the terminal cursor, or hides it when `None`.
    fn set_cursor(&mut self, pos: Option<Position>);

    /// Draws a frame border, title and gadgets.
    ///
    /// The default implementation delegates to the crate-internal cell skin,
    /// which reproduces the historical character output byte-for-byte. Pixel
    /// canvases override this to render semantically.
    fn draw_frame(&mut self, rect: Rect, spec: &FrameSpec<'_>, clip: Rect) {
        crate::cell_skin::draw_frame(self, rect, spec, clip);
    }

    /// Draws a bevel.
    ///
    /// Cell-based canvases have no three-dimensional elevation and encode it in
    /// styles and text instead, so the default implementation is a no-op that
    /// keeps existing cell output byte-identical. Pixel canvases override this
    /// to draw actual shading.
    fn draw_bevel(&mut self, _rect: Rect, _bevel: Bevel, _clip: Rect) {}

    /// Draws a single [`Gadget`] at `rect` in `state`.
    ///
    /// The default implementation delegates to the crate-internal cell skin,
    /// which resolves the glyphs and style from the current theme and clips
    /// every write to `clip`. A standalone gadget has no frame context, so
    /// [`GadgetState::Normal`] uses the normal pen and `Hover`/`Pressed` use the
    /// hover pen; frame drawing resolves inactive and drag styles from the
    /// [`FrameSpec`] instead.
    fn draw_gadget(&mut self, rect: Rect, gadget: Gadget, state: GadgetState, clip: Rect) {
        crate::cell_skin::draw_gadget(self, rect, gadget, state, clip);
    }

    /// Draws a scrollbar.
    ///
    /// The default implementation delegates to the crate-internal cell skin:
    /// the first and last cells become arrow buttons, the cell at the thumb
    /// offset is the thumb and everything else is track. Empty rectangles are
    /// ignored.
    fn draw_scrollbar(
        &mut self,
        rect: Rect,
        orientation: Orientation,
        spec: &ScrollSpec,
        clip: Rect,
    ) {
        crate::cell_skin::draw_scrollbar(self, rect, orientation, spec, clip);
    }

    /// Draws a chart from its data description.
    ///
    /// The default implementation is the text fallback: braille polylines
    /// (2 × 4 dots per cell) for line charts, block bars, a block sparkline and
    /// axis/legend text, all clipped to `clip`. Pixel and browser renderers
    /// override this to draw the same [`ChartSpec`] at their own resolution.
    ///
    /// [`ChartSpec`]: crate::data::ChartSpec
    fn draw_chart(&mut self, rect: Rect, spec: &crate::data::ChartSpec, clip: Rect) {
        crate::chart_text::draw_chart(self, rect, spec, clip);
    }

    /// Draws a gauge from its data description.
    ///
    /// The default implementation is the text fallback: block bar tracks and
    /// fills, or a braille semi-circle with a needle for
    /// [`GaugeStyle::Barometer`](crate::data::GaugeStyle::Barometer).
    fn draw_gauge(&mut self, rect: Rect, spec: &crate::data::GaugeSpec, clip: Rect) {
        crate::chart_text::draw_gauge(self, rect, spec, clip);
    }
}

/// A [`Canvas`] backed by a mutable [`Buffer`].
///
/// This is the concrete canvas used by the terminal renderer: every draw call
/// resolves to cell writes on the borrowed buffer.
pub struct CellCanvas<'a> {
    buffer: &'a mut Buffer,
    cursor: Option<Position>,
}

impl<'a> CellCanvas<'a> {
    /// Wraps an existing buffer as a canvas.
    #[must_use]
    pub fn new(buffer: &'a mut Buffer) -> Self {
        Self {
            buffer,
            cursor: None,
        }
    }

    /// Returns the cursor position previously set via [`Canvas::set_cursor`].
    #[must_use]
    pub fn cursor(&self) -> Option<Position> {
        self.cursor
    }
}

impl Canvas for CellCanvas<'_> {
    fn area(&self) -> Rect {
        self.buffer.area
    }

    fn draw_text(&mut self, x: u16, y: u16, text: &str, style: Style, clip: Rect) {
        crate::clip::set_string_clipped(&mut *self.buffer, x, y, text, style, clip);
    }

    fn draw_text_link(
        &mut self,
        x: u16,
        y: u16,
        text: &str,
        style: Style,
        link: &Link,
        clip: Rect,
    ) {
        let id = self.buffer.links.insert(link);
        crate::clip::set_string_linked(&mut *self.buffer, x, y, text, style, id, clip);
    }

    fn put_char(&mut self, x: u16, y: u16, ch: char, style: Style, clip: Rect) {
        let pos = Position::new(x, y);
        if clip.contains(pos) {
            if let Some(cell) = self.buffer.cell_mut(pos) {
                cell.set_char(ch).set_style(style);
            }
        }
    }

    fn put_symbol(&mut self, x: u16, y: u16, symbol: &str, style: Style, clip: Rect) {
        let pos = Position::new(x, y);
        if clip.contains(pos) {
            if let Some(cell) = self.buffer.cell_mut(pos) {
                cell.set_symbol(symbol).set_style(style);
            }
        }
    }

    fn fill(&mut self, rect: Rect, ch: char, style: Style) {
        let area = rect.intersection(self.buffer.area);
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                if let Some(cell) = self.buffer.cell_mut(Position::new(x, y)) {
                    // A fill replaces the complete cell, including modifiers,
                    // underline color and link. Patching only colors left stale
                    // SGR 4 on cells a window had moved away from.
                    cell.reset();
                    cell.set_char(ch).set_style(style);
                }
            }
        }
    }

    fn set_style(&mut self, rect: Rect, style: Style) {
        self.buffer.set_style(rect, style);
    }

    fn set_cursor(&mut self, pos: Option<Position>) {
        self.cursor = pos;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Color, Modifier};

    #[test]
    fn test_cellcanvas_metric_is_one_by_one() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 5));
        let canvas = CellCanvas::new(&mut buf);
        assert_eq!(canvas.metric(), (1, 1));
    }

    #[test]
    fn test_cellcanvas_area() {
        let area = Rect::new(2, 3, 10, 5);
        let mut buf = Buffer::empty(area);
        let canvas = CellCanvas::new(&mut buf);
        assert_eq!(canvas.area(), area);
    }

    #[test]
    fn test_draw_text_respects_clip() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 5));
        {
            let mut canvas = CellCanvas::new(&mut buf);
            // Clip covers columns 5..10 on row 1 only.
            let clip = Rect::new(5, 1, 5, 1);
            canvas.draw_text(3, 1, "HelloWorld", Style::default(), clip);
        }

        // Columns 3 and 4 are left of the clip — untouched.
        assert_eq!(buf.cell(Position::new(3, 1)).unwrap().symbol(), " ");
        assert_eq!(buf.cell(Position::new(4, 1)).unwrap().symbol(), " ");
        // Columns 5..10 are inside the clip and receive the corresponding chars.
        assert_eq!(buf.cell(Position::new(5, 1)).unwrap().symbol(), "l");
        assert_eq!(buf.cell(Position::new(6, 1)).unwrap().symbol(), "l");
        assert_eq!(buf.cell(Position::new(7, 1)).unwrap().symbol(), "o");
        assert_eq!(buf.cell(Position::new(8, 1)).unwrap().symbol(), "W");
        assert_eq!(buf.cell(Position::new(9, 1)).unwrap().symbol(), "o");
        // Column 10 is past the clip — untouched.
        assert_eq!(buf.cell(Position::new(10, 1)).unwrap().symbol(), " ");
    }

    #[test]
    fn test_put_char_outside_clip_is_ignored() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 10));
        let clip = Rect::new(5, 5, 2, 2);
        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.put_char(0, 0, 'X', Style::default(), clip);
            canvas.put_char(5, 5, 'Y', Style::default(), clip);
        }

        // Outside the clip the character is ignored.
        assert_eq!(buf.cell(Position::new(0, 0)).unwrap().symbol(), " ");
        // Inside the clip the character is written.
        assert_eq!(buf.cell(Position::new(5, 5)).unwrap().symbol(), "Y");
    }

    #[test]
    fn test_put_symbol_writes_multi_char_symbol() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 5));
        let clip = Rect::new(2, 1, 3, 1);
        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.put_symbol(2, 1, "ab", Style::default(), clip);
            // Outside the clip nothing is written.
            canvas.put_symbol(0, 0, "cd", Style::default(), clip);
        }

        assert_eq!(buf.cell(Position::new(2, 1)).unwrap().symbol(), "ab");
        assert_eq!(buf.cell(Position::new(0, 0)).unwrap().symbol(), " ");
    }

    #[test]
    fn test_fill_clamps_to_buffer_area() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 3));
        {
            let mut canvas = CellCanvas::new(&mut buf);
            // Extends past the right and bottom edges of the 10x3 buffer.
            canvas.fill(Rect::new(8, 0, 10, 5), '#', Style::default());
        }

        assert_eq!(buf.cell(Position::new(7, 0)).unwrap().symbol(), " ");
        assert_eq!(buf.cell(Position::new(8, 0)).unwrap().symbol(), "#");
        assert_eq!(buf.cell(Position::new(9, 2)).unwrap().symbol(), "#");
    }

    #[test]
    fn test_fill_replaces_stale_modifiers() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        buf[(1, 0)]
            .set_symbol("X")
            .set_style(Style::default().add_modifier(Modifier::UNDERLINED));

        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.fill(Rect::new(0, 0, 4, 1), ' ', Style::default().fg(Color::Red));
        }

        assert_eq!(buf[(1, 0)].symbol(), " ");
        assert_eq!(buf[(1, 0)].fg, Color::Red);
        assert!(
            !buf[(1, 0)].modifier.contains(Modifier::UNDERLINED),
            "fill must not leave an underline from the previous cell content"
        );
    }

    #[test]
    fn test_set_style_applies_to_rect() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 5));
        {
            let mut canvas = CellCanvas::new(&mut buf);
            let style = Style::default().fg(Color::Red);
            canvas.set_style(Rect::new(1, 1, 3, 2), style);
        }

        assert_eq!(buf.cell(Position::new(1, 1)).unwrap().fg, Color::Red);
        assert_eq!(buf.cell(Position::new(3, 2)).unwrap().fg, Color::Red);
        assert_eq!(buf.cell(Position::new(0, 0)).unwrap().fg, Color::Reset);
    }

    #[test]
    fn test_set_cursor_is_stored() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 5));
        let mut canvas = CellCanvas::new(&mut buf);

        canvas.set_cursor(Some(Position::new(3, 2)));
        assert_eq!(canvas.cursor(), Some(Position::new(3, 2)));

        canvas.set_cursor(None);
        assert_eq!(canvas.cursor(), None);
    }

    fn sample_scroll_spec(position: i32) -> ScrollSpec {
        ScrollSpec {
            position,
            total: 100,
            visible: 1,
            active: true,
            hover: ScrollHover::None,
            dragging: false,
        }
    }

    fn setup_default_theme() {
        crate::theme::set(crate::theme::Theme::turbo_vision());
    }

    fn no_gadgets() -> FrameGadgets {
        FrameGadgets {
            close: None,
            minimize: None,
            maximize: None,
            resize_grip: None,
        }
    }

    #[test]
    fn test_draw_gadget_writes_glyphs_and_respects_clip() {
        setup_default_theme();
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 3));
        {
            let mut canvas = CellCanvas::new(&mut buf);
            // Default close text is "[■]"; clip covers only the first two cells.
            canvas.draw_gadget(
                Rect::new(2, 1, 3, 1),
                Gadget::Close,
                GadgetState::Normal,
                Rect::new(2, 1, 2, 1),
            );
        }

        assert_eq!(buf.cell(Position::new(2, 1)).unwrap().symbol(), "[");
        assert_eq!(buf.cell(Position::new(3, 1)).unwrap().symbol(), "■");
        assert_eq!(buf.cell(Position::new(4, 1)).unwrap().symbol(), " ");
    }

    #[test]
    fn test_draw_scrollbar_vertical_arrows_and_thumb() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 6));
        let spec = sample_scroll_spec(50);
        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.draw_scrollbar(
                Rect::new(0, 0, 1, 6),
                Orientation::Vertical,
                &spec,
                Rect::new(0, 0, 1, 6),
            );
        }

        // track_size = 4, min thumb 1 → travel 3, position 50 → 50 * 3 / 100 = 1.
        assert_eq!(buf.cell(Position::new(0, 0)).unwrap().symbol(), "▲");
        assert_eq!(buf.cell(Position::new(0, 5)).unwrap().symbol(), "▼");
        assert_eq!(buf.cell(Position::new(0, 1)).unwrap().symbol(), "░");
        assert_eq!(buf.cell(Position::new(0, 2)).unwrap().symbol(), "█");
    }

    #[test]
    fn test_draw_scrollbar_horizontal_arrows_and_thumb() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 1));
        let spec = sample_scroll_spec(50);
        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.draw_scrollbar(
                Rect::new(0, 0, 6, 1),
                Orientation::Horizontal,
                &spec,
                Rect::new(0, 0, 6, 1),
            );
        }

        // track_size = 4, min thumb 1 → travel 3, position 50 → 50 * 3 / 100 = 1.
        assert_eq!(buf.cell(Position::new(0, 0)).unwrap().symbol(), "◄");
        assert_eq!(buf.cell(Position::new(5, 0)).unwrap().symbol(), "►");
        assert_eq!(buf.cell(Position::new(2, 0)).unwrap().symbol(), "█");
    }

    /// Cell writes always store `underline_color = Some(Reset)`, while theme
    /// pens leave it `None`. Ignore that field when comparing pens.
    fn normalize_pen(mut style: Style) -> Style {
        style.underline_color = None;
        style
    }

    fn scroll_pens() -> (Style, Style, Style, Style, Style, Style) {
        crate::theme::with_current(|t| {
            (
                normalize_pen(t.scrollbar_track),
                normalize_pen(t.scrollbar_thumb),
                normalize_pen(t.scrollbar_arrows),
                normalize_pen(t.scrollbar_track_hover),
                normalize_pen(t.scrollbar_thumb_hover),
                normalize_pen(t.scrollbar_arrows_hover),
            )
        })
    }

    fn draw_scrollbar_with_hover(
        rect: Rect,
        orientation: Orientation,
        hover: ScrollHover,
    ) -> Buffer {
        setup_default_theme();
        let mut spec = sample_scroll_spec(50);
        spec.hover = hover;
        let mut buf = Buffer::empty(rect);
        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.draw_scrollbar(rect, orientation, &spec, rect);
        }
        buf
    }

    fn style_at(buf: &Buffer, x: u16, y: u16) -> Style {
        normalize_pen(buf.cell(Position::new(x, y)).unwrap().style())
    }

    #[test]
    fn test_draw_scrollbar_vertical_start_hover_highlights_only_up_arrow() {
        let buf = draw_scrollbar_with_hover(
            Rect::new(0, 0, 1, 6),
            Orientation::Vertical,
            ScrollHover::Start,
        );
        let (track, thumb, arrows, _, _, arrows_hover) = scroll_pens();

        // track_size = 4, min thumb 1 → travel 3, position 50 → thumb at row 1 + 1.
        assert_eq!(
            style_at(&buf, 0, 0),
            arrows_hover,
            "up arrow must be hovered"
        );
        assert_eq!(style_at(&buf, 0, 5), arrows, "down arrow must stay normal");
        assert_eq!(style_at(&buf, 0, 1), track, "track must stay normal");
        assert_eq!(style_at(&buf, 0, 2), thumb, "thumb must stay normal");
    }

    #[test]
    fn test_draw_scrollbar_vertical_end_hover_highlights_only_down_arrow() {
        let buf = draw_scrollbar_with_hover(
            Rect::new(0, 0, 1, 6),
            Orientation::Vertical,
            ScrollHover::End,
        );
        let (track, thumb, arrows, _, _, arrows_hover) = scroll_pens();

        assert_eq!(style_at(&buf, 0, 0), arrows, "up arrow must stay normal");
        assert_eq!(
            style_at(&buf, 0, 5),
            arrows_hover,
            "down arrow must be hovered"
        );
        assert_eq!(style_at(&buf, 0, 1), track, "track must stay normal");
        assert_eq!(style_at(&buf, 0, 2), thumb, "thumb must stay normal");
    }

    #[test]
    fn test_draw_scrollbar_vertical_track_hover_highlights_only_track() {
        let buf = draw_scrollbar_with_hover(
            Rect::new(0, 0, 1, 6),
            Orientation::Vertical,
            ScrollHover::Track,
        );
        let (_, _, arrows, track_hover, _, _) = scroll_pens();

        assert_eq!(style_at(&buf, 0, 1), track_hover, "track must be hovered");
        assert_eq!(style_at(&buf, 0, 0), arrows, "up arrow must stay normal");
        assert_eq!(style_at(&buf, 0, 5), arrows, "down arrow must stay normal");
    }

    #[test]
    fn test_draw_scrollbar_vertical_thumb_hover_highlights_only_thumb() {
        let buf = draw_scrollbar_with_hover(
            Rect::new(0, 0, 1, 6),
            Orientation::Vertical,
            ScrollHover::Thumb,
        );
        let (_, _, arrows, _, thumb_hover, _) = scroll_pens();

        assert_eq!(style_at(&buf, 0, 2), thumb_hover, "thumb must be hovered");
        assert_eq!(style_at(&buf, 0, 0), arrows, "up arrow must stay normal");
        assert_eq!(style_at(&buf, 0, 5), arrows, "down arrow must stay normal");
    }

    #[test]
    fn test_draw_scrollbar_horizontal_start_hover_highlights_only_left_arrow() {
        let buf = draw_scrollbar_with_hover(
            Rect::new(0, 0, 6, 1),
            Orientation::Horizontal,
            ScrollHover::Start,
        );
        let (track, thumb, arrows, _, _, arrows_hover) = scroll_pens();

        // track_size = 4, min thumb 1 → travel 3, position 50 → thumb at column 1 + 1.
        assert_eq!(
            style_at(&buf, 0, 0),
            arrows_hover,
            "left arrow must be hovered"
        );
        assert_eq!(style_at(&buf, 5, 0), arrows, "right arrow must stay normal");
        assert_eq!(style_at(&buf, 1, 0), track, "track must stay normal");
        assert_eq!(style_at(&buf, 2, 0), thumb, "thumb must stay normal");
    }

    #[test]
    fn test_draw_scrollbar_horizontal_end_hover_highlights_only_right_arrow() {
        let buf = draw_scrollbar_with_hover(
            Rect::new(0, 0, 6, 1),
            Orientation::Horizontal,
            ScrollHover::End,
        );
        let (track, thumb, arrows, _, _, arrows_hover) = scroll_pens();

        assert_eq!(style_at(&buf, 0, 0), arrows, "left arrow must stay normal");
        assert_eq!(
            style_at(&buf, 5, 0),
            arrows_hover,
            "right arrow must be hovered"
        );
        assert_eq!(style_at(&buf, 1, 0), track, "track must stay normal");
        assert_eq!(style_at(&buf, 2, 0), thumb, "thumb must stay normal");
    }

    #[test]
    fn test_draw_primitives_empty_and_tiny_rect_do_not_panic() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        let spec = sample_scroll_spec(0);
        let frame_spec = FrameSpec {
            title: "",
            kind: FrameKind::Dialog,
            active: false,
            dragging: false,
            gadgets: no_gadgets(),
            scrollbars: FrameScrollbars::NONE,
        };
        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.draw_scrollbar(
                Rect::new(0, 0, 0, 0),
                Orientation::Vertical,
                &spec,
                Rect::new(0, 0, 4, 2),
            );
            canvas.draw_scrollbar(
                Rect::new(0, 0, 1, 1),
                Orientation::Vertical,
                &spec,
                Rect::new(0, 0, 4, 2),
            );
            // Width < 2 returns early.
            canvas.draw_frame(Rect::new(0, 0, 1, 1), &frame_spec, Rect::new(0, 0, 4, 2));
            canvas.draw_bevel(Rect::new(0, 0, 4, 2), Bevel::Raised, Rect::new(0, 0, 4, 2));
        }

        // A one-cell scrollbar renders only its start arrow.
        assert_eq!(buf.cell(Position::new(0, 0)).unwrap().symbol(), "▲");
        // The bevel is a no-op and the too-narrow frame draws nothing here.
        assert_eq!(buf.cell(Position::new(0, 1)).unwrap().symbol(), " ");
    }

    #[test]
    fn test_draw_frame_height_one_draws_only_top_row() {
        setup_default_theme();
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 3));
        let spec = FrameSpec {
            title: "",
            kind: FrameKind::Single,
            active: true,
            dragging: false,
            gadgets: no_gadgets(),
            scrollbars: FrameScrollbars::NONE,
        };
        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.draw_frame(Rect::new(0, 0, 4, 1), &spec, Rect::new(0, 0, 6, 3));
        }

        assert_eq!(buf.cell(Position::new(0, 0)).unwrap().symbol(), "╔");
        assert_eq!(buf.cell(Position::new(1, 0)).unwrap().symbol(), "═");
        assert_eq!(buf.cell(Position::new(3, 0)).unwrap().symbol(), "╗");
        // Rows below the single-row frame stay untouched.
        assert_eq!(buf.cell(Position::new(0, 1)).unwrap().symbol(), " ");
    }

    fn url_link(url: &str) -> Link {
        Link::new(crate::core::LinkTarget::Url(url.to_owned()))
    }

    #[test]
    fn test_draw_text_link_tags_cells_inside_clip() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 3));
        let link = url_link("https://example.com");
        {
            let mut canvas = CellCanvas::new(&mut buf);
            let clip = Rect::new(2, 1, 3, 1);
            canvas.draw_text_link(1, 1, "Hello", Style::default(), &link, clip);
        }

        // Cells outside the clip stay unlinked.
        assert_eq!(buf.cell(Position::new(1, 1)).unwrap().link(), None);
        assert_eq!(buf.cell(Position::new(5, 1)).unwrap().link(), None);
        // Cells inside the clip carry the id and resolve to the link.
        let id = buf.cell(Position::new(2, 1)).unwrap().link().unwrap();
        assert_eq!(buf.cell(Position::new(3, 1)).unwrap().link(), Some(id));
        assert_eq!(buf.cell(Position::new(4, 1)).unwrap().link(), Some(id));
        assert_eq!(buf.links.get(id), Some(&link));
    }

    #[test]
    fn test_draw_text_clears_link_after_linked_write() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 1));
        let link = url_link("https://example.com");
        {
            let mut canvas = CellCanvas::new(&mut buf);
            let clip = Rect::new(0, 0, 10, 1);
            canvas.draw_text_link(0, 0, "abc", Style::default(), &link, clip);
        }
        assert!(buf.cell(Position::new(0, 0)).unwrap().link().is_some());
        {
            let mut canvas = CellCanvas::new(&mut buf);
            canvas.draw_text(0, 0, "abc", Style::default(), Rect::new(0, 0, 10, 1));
        }
        assert_eq!(buf.cell(Position::new(0, 0)).unwrap().link(), None);
        assert_eq!(buf.cell(Position::new(2, 0)).unwrap().link(), None);
    }

    /// Minimal canvas that records `draw_text` calls to check the default
    /// `draw_text_link` delegation.
    struct RecordingCanvas {
        drawn: Vec<(u16, u16, String)>,
    }

    impl Canvas for RecordingCanvas {
        fn area(&self) -> Rect {
            Rect::new(0, 0, 20, 5)
        }

        fn draw_text(&mut self, x: u16, y: u16, text: &str, _style: Style, _clip: Rect) {
            self.drawn.push((x, y, text.to_owned()));
        }

        fn put_char(&mut self, _x: u16, _y: u16, _ch: char, _style: Style, _clip: Rect) {}

        fn put_symbol(&mut self, _x: u16, _y: u16, _symbol: &str, _style: Style, _clip: Rect) {}

        fn fill(&mut self, _rect: Rect, _ch: char, _style: Style) {}

        fn set_style(&mut self, _rect: Rect, _style: Style) {}

        fn set_cursor(&mut self, _pos: Option<Position>) {}
    }

    #[test]
    fn test_default_draw_text_link_delegates_to_draw_text() {
        let mut canvas = RecordingCanvas { drawn: Vec::new() };
        let link = url_link("https://example.com");
        canvas.draw_text_link(
            1,
            2,
            "hello",
            Style::default(),
            &link,
            Rect::new(0, 0, 20, 5),
        );
        assert_eq!(canvas.drawn, vec![(1, 2, "hello".to_owned())]);
    }
}
