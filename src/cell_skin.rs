//! Cell-based fallback rendering for the semantic [`Canvas`] primitives.
//!
//! This module owns every theme lookup and every character glyph used by the
//! primitive defaults. It is deliberately crate-internal: the public primitive
//! types in [`crate::canvas`] stay free of theme and cell-encoding details so
//! they can later move into a shared crate without an API break.

use crate::canvas::{
    Canvas, Direction, FrameKind, FrameLayout, FrameSpec, Gadget, GadgetState, Orientation,
    ScrollHover, ScrollSpec,
};
use crate::core::{Color, Rect, Style};
#[cfg(test)]
use crate::frame::FrameHover;
use crate::theme::{self, ButtonSide, ScrollbarInactive, Theme};

// ============================================================================
// Scrollbar glyphs (cell fallback)
// ============================================================================

/// Vertical scrollbar: up arrow.
pub(crate) const V_UP: char = '▲';
/// Vertical scrollbar: down arrow.
pub(crate) const V_DOWN: char = '▼';
/// Vertical scrollbar: track (empty area).
pub(crate) const V_TRACK: char = '░';
/// Vertical scrollbar: thumb.
pub(crate) const V_THUMB: char = '█';
/// Horizontal scrollbar: left arrow.
pub(crate) const H_LEFT: char = '◄';
/// Horizontal scrollbar: right arrow.
pub(crate) const H_RIGHT: char = '►';
/// Horizontal scrollbar: track (empty area).
pub(crate) const H_TRACK: char = '░';
/// Horizontal scrollbar: thumb.
pub(crate) const H_THUMB: char = '█';

// ============================================================================
// ButtonTray — single source of truth for title-bar button positions
// ============================================================================

/// Computed button layout for the title bar.
///
/// Built once from theme config and the presence of gadgets, then used for
/// hit-testing, drawing, and title clamping. All positions are absolute screen
/// coordinates.
pub(crate) struct ButtonTray {
    /// Close button position: `(start_col, char_count)`. `None` if not present.
    pub(crate) close: Option<(u16, u16)>,
    /// Minimize button position. `None` if not present or no text.
    pub(crate) minimize: Option<(u16, u16)>,
    /// Maximize button position. `None` if not present or no text.
    pub(crate) maximize: Option<(u16, u16)>,
    /// First column available for the title (after all left-side buttons).
    pub(crate) title_start: u16,
    /// First column occupied by right-side buttons (title must stop before this).
    pub(crate) title_end: u16,
}

impl ButtonTray {
    /// Build the button tray from gadget presence and theme.
    ///
    /// Layout rules:
    /// - Each side (left/right) has buttons stacked from the edge inward
    /// - Left side: buttons go left-to-right starting at `x + margin_left`
    /// - Right side: buttons go right-to-left starting at `x + width - margin_right`
    /// - Close button is placed closest to its configured corner
    /// - Controls (minimize, maximize) stack after close on their side
    #[allow(clippy::cast_possible_truncation)]
    pub(crate) fn build(
        b: Rect,
        closeable: bool,
        minimizable: bool,
        maximizable: bool,
        t: &Theme,
    ) -> Self {
        let close_len: u16 = if closeable {
            t.close_button_text.chars().count() as u16
        } else {
            0
        };
        let min_len: u16 = if minimizable && !t.minimize_button_text.is_empty() {
            t.minimize_button_text.chars().count() as u16
        } else {
            0
        };
        let max_len: u16 = if maximizable && !t.maximize_button_text.is_empty() {
            t.maximize_button_text.chars().count() as u16
        } else {
            0
        };

        // Left cursor starts after left corner + margin
        let mut left_cursor = b.x + t.button_margin_left;
        // Right cursor starts before right corner - margin (first usable col from right)
        let mut right_cursor = b.x + b.width.saturating_sub(t.button_margin_right);

        let mut close_pos: Option<(u16, u16)> = None;
        let mut min_pos: Option<(u16, u16)> = None;
        let mut max_pos: Option<(u16, u16)> = None;

        // Place close button (it goes on close_button_side, closest to corner)
        if closeable && close_len > 0 {
            match t.close_button_side {
                ButtonSide::Left => {
                    close_pos = Some((left_cursor, close_len));
                    left_cursor += close_len;
                }
                ButtonSide::Right => {
                    right_cursor = right_cursor.saturating_sub(close_len);
                    close_pos = Some((right_cursor, close_len));
                }
            }
        }

        // Place controls (minimize, then maximize) on controls_side.
        // Right side order (rightmost = closest to corner):
        //   ... [minimize][maximize] [close] margin |
        //   cursor moves leftward: close first, then max, then min
        //
        // Left side order (leftmost = closest to corner):
        //   | margin [close] [minimize][maximize] ...
        //   cursor moves rightward: close first, then min, then max
        match t.controls_side {
            ButtonSide::Left => {
                if min_len > 0 {
                    min_pos = Some((left_cursor, min_len));
                    left_cursor += min_len;
                }
                if max_len > 0 {
                    max_pos = Some((left_cursor, max_len));
                    left_cursor += max_len;
                }
            }
            ButtonSide::Right => {
                // Place maximize first (closer to corner), then minimize
                if max_len > 0 {
                    right_cursor = right_cursor.saturating_sub(max_len);
                    max_pos = Some((right_cursor, max_len));
                }
                if min_len > 0 {
                    right_cursor = right_cursor.saturating_sub(min_len);
                    min_pos = Some((right_cursor, min_len));
                }
            }
        }

        Self {
            close: close_pos,
            minimize: min_pos,
            maximize: max_pos,
            title_start: left_cursor,
            title_end: right_cursor,
        }
    }

    /// Hit-test: which button (if any) is at the given column?
    ///
    /// Only checks column — caller must verify row == title bar row. Kept for
    /// the button-tray unit tests; frame hit-testing goes through
    /// [`frame_layout`] and [`crate::canvas::FrameLayout`] instead.
    #[cfg(test)]
    pub(crate) fn hit_test(&self, col: u16) -> FrameHover {
        if let Some((start, len)) = self.close {
            if col >= start && col < start + len {
                return FrameHover::CloseButton;
            }
        }
        if let Some((start, len)) = self.minimize {
            if col >= start && col < start + len {
                return FrameHover::MinimizeButton;
            }
        }
        if let Some((start, len)) = self.maximize {
            if col >= start && col < start + len {
                return FrameHover::MaximizeButton;
            }
        }
        FrameHover::None
    }
}

// ============================================================================
// Shared helpers
// ============================================================================

/// Computes the thumb offset and length in track cells for a scrollbar.
///
/// `position` is `value - min`, `total` is `max - min`, `track_size` is the
/// number of cells between the two arrow buttons and `min_len` is the theme's
/// minimum thumb length. The length is clamped to the track; the offset is
/// clamped to `0..=track_size - length`, so at `position == total` the thumb
/// ends on the last track cell. A non-positive track size yields `(0, 0)`.
#[must_use]
pub(crate) fn scroll_thumb_geometry(
    position: i32,
    total: i32,
    track_size: i32,
    min_len: i32,
) -> (usize, usize) {
    if track_size <= 0 {
        return (0, 0);
    }
    let len = min_len.max(1).min(track_size);
    let travel = track_size - len;
    let range = total.max(1);
    let pos = if travel == 0 {
        0
    } else {
        // i64 keeps position * travel inside range for every i32 position.
        let scaled = i64::from(position.max(0)) * i64::from(travel) / i64::from(range);
        i32::try_from(scaled).unwrap_or(travel).clamp(0, travel)
    };
    (
        usize::try_from(pos).unwrap_or(0),
        usize::try_from(len).unwrap_or(1),
    )
}

/// The style used for everything on a window while it is being dragged/resized.
fn dragging_style(t: &Theme) -> Style {
    Style::default()
        .fg(t.window_frame_dragging.fg.unwrap_or(Color::White))
        .bg(t.window_frame_dragging.bg.unwrap_or(Color::Black))
}

/// Resolves the border and title styles for a frame.
fn frame_styles(t: &Theme, kind: FrameKind, active: bool, dragging: bool) -> (Style, Style) {
    match kind {
        FrameKind::Window => {
            if dragging {
                // Title inherits the dragging frame's background.
                let title_during_drag = Style::default()
                    .fg(t.window_title_active.fg.unwrap_or(Color::White))
                    .bg(t.window_frame_dragging.bg.unwrap_or(Color::Black))
                    .add_modifier(t.window_title_active.add_modifier);
                (t.window_frame_dragging, title_during_drag)
            } else if active {
                (t.window_frame_active, t.window_title_active)
            } else {
                (t.window_frame_inactive, t.window_title_inactive)
            }
        }
        FrameKind::Dialog => (t.dialog_frame, t.dialog_title),
        FrameKind::Single => (t.single_frame, t.single_frame),
    }
}

/// Maps a gadget interaction state plus the owning frame's state to a style.
///
/// Focus and drag live on the [`FrameSpec`], so a gadget is only ever
/// `Normal`/`Hover`/`Pressed`. The inactive-window and drag-time pens that used
/// to be extra [`GadgetState`] variants are folded in here: dragging wins, then
/// hover, then focus decides between the normal and inactive pens.
fn gadget_style(
    state: GadgetState,
    active: bool,
    dragging: bool,
    inactive: Style,
    normal: Style,
    hover: Style,
    t: &Theme,
) -> Style {
    if dragging {
        return dragging_style(t);
    }
    match state {
        GadgetState::Hover | GadgetState::Pressed => hover,
        GadgetState::Normal => {
            if active {
                normal
            } else {
                inactive
            }
        }
    }
}

/// Resolves the glyphs and style for one gadget.
fn gadget_cell(
    t: &Theme,
    gadget: Gadget,
    state: GadgetState,
    active: bool,
    dragging: bool,
) -> ([char; 8], usize, Style) {
    let mut chars = ['\0'; 8];
    let mut len = 0usize;
    let mut push = |ch: char| {
        if len < 8 {
            chars[len] = ch;
            len += 1;
        }
    };

    let style = match gadget {
        Gadget::Close => {
            for ch in t.close_button_text.chars().take(8) {
                push(ch);
            }
            gadget_style(
                state,
                active,
                dragging,
                t.window_close_button_inactive,
                t.window_close_button,
                t.window_close_button_hover,
                t,
            )
        }
        Gadget::Zoom => {
            for ch in t.maximize_button_text.chars().take(8) {
                push(ch);
            }
            gadget_style(
                state,
                active,
                dragging,
                t.window_maximize_button_inactive,
                t.window_maximize_button,
                t.window_maximize_button_hover,
                t,
            )
        }
        Gadget::Depth => {
            for ch in t.minimize_button_text.chars().take(8) {
                push(ch);
            }
            gadget_style(
                state,
                active,
                dragging,
                t.window_minimize_button_inactive,
                t.window_minimize_button,
                t.window_minimize_button_hover,
                t,
            )
        }
        Gadget::Size => {
            push(t.resize_grip_char);
            gadget_style(
                state,
                active,
                dragging,
                t.window_resize_handle_inactive,
                t.window_resize_handle,
                t.window_resize_handle_hover,
                t,
            )
        }
        Gadget::Arrow(direction) => {
            push(match direction {
                Direction::Up => V_UP,
                Direction::Down => V_DOWN,
                Direction::Left => H_LEFT,
                Direction::Right => H_RIGHT,
            });
            gadget_style(
                state,
                active,
                dragging,
                t.scrollbar_arrows_inactive,
                t.scrollbar_arrows,
                t.scrollbar_arrows_hover,
                t,
            )
        }
    };

    (chars, len, style)
}

// ============================================================================
// Semantic primitive defaults
// ============================================================================

/// Owned paint data resolved during one theme access.
struct FramePaint {
    frame_style: Style,
    title_style: Style,
    title_bar_bg: Option<Style>,
    tl: char,
    tr: char,
    bl: char,
    br: char,
    h: char,
    v: char,
}

/// Look-owned frame geometry for the cell `turbo-vision`/`dos-flat` look.
///
/// This is the single source of truth for frame drawing and hit-testing: the
/// [`Canvas::draw_frame`] default places every glyph from the returned
/// [`FrameLayout`], and `Frame`'s hit-testing queries the same rectangles. The
/// cell look keeps the historical geometry: gadgets on the title row, the
/// resize grip in the bottom-right corner and scrollbars on the border.
#[must_use]
pub(crate) fn frame_layout(rect: Rect, spec: &FrameSpec<'_>) -> FrameLayout {
    if rect.width == 0 || rect.height == 0 {
        return FrameLayout::empty(rect);
    }

    let tray = theme::with_current(|t| {
        ButtonTray::build(
            rect,
            spec.gadgets.close.is_some(),
            spec.gadgets.minimize.is_some(),
            spec.gadgets.maximize.is_some(),
            t,
        )
    });

    let title_bar = Rect::new(rect.x, rect.y, rect.width, 1);

    let mut gadgets = Vec::new();
    if let Some((start, len)) = spec.gadgets.close.and(tray.close) {
        gadgets.push((Gadget::Close, Rect::new(start, rect.y, len, 1)));
    }
    if let Some((start, len)) = spec.gadgets.minimize.and(tray.minimize) {
        gadgets.push((Gadget::Depth, Rect::new(start, rect.y, len, 1)));
    }
    if let Some((start, len)) = spec.gadgets.maximize.and(tray.maximize) {
        gadgets.push((Gadget::Zoom, Rect::new(start, rect.y, len, 1)));
    }

    let title_text = Rect::new(
        tray.title_start,
        rect.y,
        tray.title_end.saturating_sub(tray.title_start),
        1,
    );

    // One-cell border on every side; a frame too small for it has no client.
    let client = if rect.width >= 3 && rect.height >= 3 {
        Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2)
    } else {
        Rect::default()
    };

    // Only a regular window offers a resize grip, and only with a bottom row.
    let resize_grip =
        if spec.kind == FrameKind::Window && rect.height >= 2 && spec.gadgets.resize_grip.is_some()
        {
            Some(Rect::new(
                rect.x + rect.width.saturating_sub(1),
                rect.y + rect.height - 1,
                1,
                1,
            ))
        } else {
            None
        };

    // Cell scrollbars sit on the border, not inside the client.
    let scrollbars = [
        if spec.scrollbars.vertical && rect.height >= 2 {
            Some(Rect::new(
                rect.x + rect.width.saturating_sub(1),
                rect.y + 1,
                1,
                rect.height - 2,
            ))
        } else {
            None
        },
        if spec.scrollbars.horizontal && rect.height >= 2 && rect.width >= 2 {
            Some(Rect::new(
                rect.x + 1,
                rect.y + rect.height - 1,
                rect.width - 2,
                1,
            ))
        } else {
            None
        },
    ];

    FrameLayout {
        outer: rect,
        title_bar,
        title_text,
        client,
        gadgets,
        resize_grip,
        scrollbars,
    }
}

/// Paints one gadget, folding the owning frame's focus/drag state into the pen.
fn paint_gadget<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    gadget: Gadget,
    state: GadgetState,
    active: bool,
    dragging: bool,
    clip: Rect,
) {
    let (chars, len, style) =
        theme::with_current(|t| gadget_cell(t, gadget, state, active, dragging));

    for (i, &ch) in chars.iter().take(len).enumerate() {
        let col = rect.x + u16::try_from(i).unwrap_or(0);
        canvas.put_char(col, rect.y, ch, style, clip);
    }
}

/// Cell fallback for [`Canvas::draw_frame`].
#[allow(clippy::too_many_lines)]
pub(crate) fn draw_frame<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    spec: &FrameSpec<'_>,
    clip: Rect,
) {
    if rect.width < 2 || rect.height < 1 {
        return;
    }
    let draw_area = rect.intersection(clip);
    if draw_area.width == 0 || draw_area.height == 0 {
        return;
    }

    let layout = frame_layout(rect, spec);

    // Resolve styles and border glyphs in one theme access.
    let paint = theme::with_current(|t| {
        let (frame_style, title_style) = frame_styles(t, spec.kind, spec.active, spec.dragging);
        FramePaint {
            frame_style,
            title_style,
            title_bar_bg: t.title_bar_bg,
            tl: t.border_tl,
            tr: t.border_tr,
            bl: t.border_bl,
            br: t.border_br,
            h: t.border_h,
            v: t.border_v,
        }
    });

    // Optional title-bar background fills the whole top row.
    if let Some(bg) = paint.title_bar_bg {
        for col in (rect.x + 1)..(rect.x + rect.width - 1) {
            canvas.put_char(col, rect.y, ' ', bg, clip);
        }
    }

    // Top corners.
    canvas.put_char(rect.x, rect.y, paint.tl, paint.frame_style, clip);
    canvas.put_char(
        rect.x + rect.width - 1,
        rect.y,
        paint.tr,
        paint.frame_style,
        clip,
    );

    // Top horizontal edge.
    for col in (rect.x + 1)..(rect.x + rect.width - 1) {
        canvas.put_char(col, rect.y, paint.h, paint.frame_style, clip);
    }

    // Title-bar gadgets, positioned by the look-owned layout.
    for &(gadget, gadget_rect) in &layout.gadgets {
        let state = match gadget {
            Gadget::Close => spec.gadgets.close,
            Gadget::Depth => spec.gadgets.minimize,
            Gadget::Zoom => spec.gadgets.maximize,
            Gadget::Size => spec.gadgets.resize_grip,
            Gadget::Arrow(_) => None,
        };
        if let Some(state) = state {
            paint_gadget(
                canvas,
                gadget_rect,
                gadget,
                state,
                spec.active,
                spec.dragging,
                clip,
            );
        }
    }

    // Title, centered within the full frame width and clipped to the layout.
    if !spec.title.is_empty() {
        let title_full = format!(" {} ", spec.title);
        let title_chars: Vec<char> = title_full.chars().collect();
        #[allow(clippy::cast_possible_truncation)]
        let title_len = title_chars.len() as u16;
        let title_start = layout.title_text.x;
        let title_end = layout.title_text.right();
        let available = layout.title_text.width;

        if available >= 2 {
            let ideal_start = rect.x + (rect.width.saturating_sub(title_len)) / 2;
            let clamped_start = ideal_start.max(title_start);

            let vis_start = clamped_start;
            let vis_end = (clamped_start + title_len).min(title_end);

            if vis_end > vis_start {
                #[allow(clippy::cast_possible_truncation)]
                let vis_count = (vis_end - vis_start) as usize;

                let truncated_right = (clamped_start + title_len) > title_end;

                for (i, &ch) in title_chars.iter().take(vis_count).enumerate() {
                    #[allow(clippy::cast_possible_truncation)]
                    let col = vis_start + i as u16;
                    let draw_ch = if truncated_right && i == vis_count - 1 {
                        '…'
                    } else {
                        ch
                    };
                    canvas.put_char(col, rect.y, draw_ch, paint.title_style, clip);
                }
            }
        }
    }

    if rect.height >= 2 {
        // Side borders (both columns). A visible scrollbar is drawn later by
        // the view and overwrites the right column cell-for-cell.
        for row in (rect.y + 1)..(rect.y + rect.height - 1) {
            canvas.put_char(rect.x, row, paint.v, paint.frame_style, clip);
            canvas.put_char(
                rect.x + rect.width - 1,
                row,
                paint.v,
                paint.frame_style,
                clip,
            );
        }

        // Bottom corners and horizontal edge.
        let bottom = rect.y + rect.height - 1;
        canvas.put_char(rect.x, bottom, paint.bl, paint.frame_style, clip);
        for col in (rect.x + 1)..(rect.x + rect.width - 1) {
            canvas.put_char(col, bottom, paint.h, paint.frame_style, clip);
        }

        // Bottom-right corner, replaced by the resize grip when present.
        if let (Some(grip), Some(state)) = (layout.resize_grip, spec.gadgets.resize_grip) {
            paint_gadget(
                canvas,
                grip,
                Gadget::Size,
                state,
                spec.active,
                spec.dragging,
                clip,
            );
        } else {
            canvas.put_char(
                rect.x + rect.width - 1,
                bottom,
                paint.br,
                paint.frame_style,
                clip,
            );
        }
    }
}

/// Cell fallback for [`Canvas::draw_gadget`].
pub(crate) fn draw_gadget<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    gadget: Gadget,
    state: GadgetState,
    clip: Rect,
) {
    paint_gadget(canvas, rect, gadget, state, true, false, clip);
}

/// Cell fallback for [`Canvas::draw_scrollbar`].
#[allow(clippy::too_many_lines)]
pub(crate) fn draw_scrollbar<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    orientation: Orientation,
    spec: &ScrollSpec,
    clip: Rect,
) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let draw_area = rect.intersection(clip);
    if draw_area.width == 0 || draw_area.height == 0 {
        return;
    }

    // Hidden inactive scrollbars draw nothing at all: the frame border (or the
    // ListBox background) already covers the cell.
    if !spec.active && theme::with_current(|t| t.scrollbar_inactive == ScrollbarInactive::Hidden) {
        return;
    }

    // With a zero range there is nothing to scroll: no thumb, muted pens.
    let disabled = spec.total <= 0;

    // Resolve theme styles from the semantic scroll state. Hover is per part:
    // only the hovered arrow gets the hover pen, never both.
    let (track_style, thumb_style, start_style, end_style) = theme::with_current(|t| {
        if spec.dragging {
            let style = dragging_style(t);
            return (style, style, style, style);
        }
        if disabled {
            return (
                t.scrollbar_track_disabled,
                t.scrollbar_thumb_disabled,
                t.scrollbar_arrows_disabled,
                t.scrollbar_arrows_disabled,
            );
        }
        if !spec.active {
            return (
                t.scrollbar_track_inactive,
                t.scrollbar_thumb_inactive,
                t.scrollbar_arrows_inactive,
                t.scrollbar_arrows_inactive,
            );
        }
        let track = if spec.hover == ScrollHover::Track {
            t.scrollbar_track_hover
        } else {
            t.scrollbar_track
        };
        let thumb = if spec.hover == ScrollHover::Thumb {
            t.scrollbar_thumb_hover
        } else {
            t.scrollbar_thumb
        };
        let start = if spec.hover == ScrollHover::Start {
            t.scrollbar_arrows_hover
        } else {
            t.scrollbar_arrows
        };
        let end = if spec.hover == ScrollHover::End {
            t.scrollbar_arrows_hover
        } else {
            t.scrollbar_arrows
        };
        (track, thumb, start, end)
    });

    let track_size = match orientation {
        Orientation::Vertical => i32::from(rect.height.saturating_sub(2)),
        Orientation::Horizontal => i32::from(rect.width.saturating_sub(2)),
    };
    let (thumb_pos, thumb_len) = theme::with_current(|t| {
        let min_len = match orientation {
            Orientation::Vertical => t.scrollbar_thumb_min_v,
            Orientation::Horizontal => t.scrollbar_thumb_min_h,
        };
        scroll_thumb_geometry(spec.position, spec.total, track_size, i32::from(min_len))
    });
    let in_thumb = |offset: usize| {
        !disabled && offset >= thumb_pos && offset < thumb_pos.saturating_add(thumb_len)
    };

    match orientation {
        Orientation::Vertical => {
            let height = rect.height as usize;
            for row in 0..height {
                let buf_row = rect.y + u16::try_from(row).unwrap_or(0);
                let (ch, style) = if row == 0 {
                    (V_UP, start_style)
                } else if row >= height.saturating_sub(1) {
                    (V_DOWN, end_style)
                } else if in_thumb(row - 1) {
                    (V_THUMB, thumb_style)
                } else {
                    (V_TRACK, track_style)
                };
                canvas.put_char(rect.x, buf_row, ch, style, clip);
            }
        }
        Orientation::Horizontal => {
            let width = rect.width as usize;
            for col in 0..width {
                let buf_col = rect.x + u16::try_from(col).unwrap_or(0);
                let (ch, style) = if col == 0 {
                    (H_LEFT, start_style)
                } else if col >= width.saturating_sub(1) {
                    (H_RIGHT, end_style)
                } else if in_thumb(col - 1) {
                    (H_THUMB, thumb_style)
                } else {
                    (H_TRACK, track_style)
                };
                canvas.put_char(buf_col, rect.y, ch, style, clip);
            }
        }
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::scroll_thumb_geometry;

    #[test]
    fn test_scroll_thumb_geometry_default_single_cell() {
        // Min length 1 → travel 9 on a 10-cell track.
        assert_eq!(scroll_thumb_geometry(0, 100, 10, 1), (0, 1));
        assert_eq!(scroll_thumb_geometry(50, 100, 10, 1), (4, 1));
        assert_eq!(scroll_thumb_geometry(100, 100, 10, 1), (9, 1));
    }

    #[test]
    fn test_scroll_thumb_geometry_min_length_at_edges() {
        // Min length 3 → travel 7, so the last cell is always covered.
        assert_eq!(scroll_thumb_geometry(0, 100, 10, 3), (0, 3));
        assert_eq!(scroll_thumb_geometry(50, 100, 10, 3), (3, 3));
        assert_eq!(scroll_thumb_geometry(100, 100, 10, 3), (7, 3));
    }

    #[test]
    fn test_scroll_thumb_geometry_clamps() {
        // A minimum longer than the track fills it and cannot travel.
        assert_eq!(scroll_thumb_geometry(50, 100, 2, 5), (0, 2));
        // No track means no thumb at all.
        assert_eq!(scroll_thumb_geometry(0, 0, 0, 3), (0, 0));
        // Out-of-range positions clamp instead of overflowing.
        assert_eq!(scroll_thumb_geometry(i32::MAX, 100, 10, 3), (7, 3));
    }
}
