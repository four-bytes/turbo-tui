//! `ScrollBar` widget — draggable scrollbar with arrows and thumb.
//!
//! Classic Borland Turbo Vision-style scrollbar with:
//! - Arrow buttons for line stepping
//! - Track area for page stepping
//! - Draggable thumb for direct positioning

use crate::canvas::{Canvas, ScrollHover, ScrollSpec};
use crate::cell_skin::scroll_thumb_geometry;
use crate::core::Rect;
use crate::theme::{self, ScrollbarInactive};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use std::any::Any;

use crate::command::CM_SCROLL_CHANGED;
use crate::view::{Event, EventKind, GrowMode, View, ViewBase};

// Keep `turbo_tui::scrollbar::Orientation` working; the enum now lives on the
// neutral canvas layer.
pub use crate::canvas::Orientation;

/// Which part of the scrollbar is hovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollBarHover {
    /// Nothing hovered.
    None,
    /// The start arrow (up for vertical, left for horizontal) is hovered.
    Start,
    /// The end arrow (down for vertical, right for horizontal) is hovered.
    End,
    /// The thumb is hovered.
    Thumb,
    /// The track (empty area) is hovered.
    Track,
}

/// Scrollbar visibility mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollBarVisibility {
    /// Always visible when present.
    #[default]
    Always,
    /// Visible only when content exceeds the viewport (`max_val` > 0).
    Auto,
    /// Never visible (hidden).
    Hidden,
}

// ============================================================================
// ScrollBar
// ============================================================================

/// Scrollbar widget with draggable thumb.
///
/// Classic Turbo Vision-style scrollbar supporting:
/// - Arrow clicks for small increments
/// - Track clicks for page increments
/// - Thumb dragging for direct positioning
///
/// # Example
///
/// ```ignore
/// use turbo_tui::scrollbar::{ScrollBar, Orientation};
/// use turbo_tui::core::Rect;
///
/// let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 10));
/// scrollbar.set_params(50, 0, 100, 10, 1);
///
/// let value = scrollbar.value();
/// ```
#[derive(Clone)]
pub struct ScrollBar {
    /// Base view functionality.
    base: ViewBase,
    /// Orientation (vertical or horizontal).
    orientation: Orientation,
    /// Current scroll position.
    value: i32,
    /// Minimum value.
    min_val: i32,
    /// Maximum value.
    max_val: i32,
    /// Step size for page up/down clicks on track.
    page_step: i32,
    /// Step size for arrow button clicks.
    arrow_step: i32,
    /// Whether the thumb is currently being dragged.
    dragging_thumb: bool,
    /// Offset within the thumb where drag started (track cells from thumb top/left).
    /// Used to keep the thumb anchored under the mouse during drag.
    drag_anchor_offset: usize,
    /// Currently hovered element.
    hovered: ScrollBarHover,
    /// Active state (true if owning window is focused).
    active: bool,
    /// Window-dragging state: when true, scrollbar renders with `frame_dragging` colors.
    window_dragging: bool,
    /// Visibility mode.
    visibility: ScrollBarVisibility,
}

impl ScrollBar {
    /// Create a new vertical scrollbar.
    ///
    /// # Arguments
    ///
    /// * `bounds` - The bounding rectangle (typically width=1).
    ///
    /// # Example
    ///
    /// ```ignore
    /// let scrollbar = ScrollBar::vertical(Rect::new(10, 0, 1, 20));
    /// ```
    #[must_use]
    pub fn vertical(bounds: Rect) -> Self {
        Self {
            base: ViewBase::new(bounds),
            orientation: Orientation::Vertical,
            value: 0,
            min_val: 0,
            max_val: 100,
            page_step: 10,
            arrow_step: 1,
            dragging_thumb: false,
            drag_anchor_offset: 0,
            hovered: ScrollBarHover::None,
            active: true,
            window_dragging: false,
            visibility: ScrollBarVisibility::Always,
        }
    }

    /// Create a new horizontal scrollbar.
    ///
    /// # Arguments
    ///
    /// * `bounds` - The bounding rectangle (typically height=1).
    ///
    /// # Example
    ///
    /// ```ignore
    /// let scrollbar = ScrollBar::horizontal(Rect::new(0, 10, 20, 1));
    /// ```
    #[must_use]
    pub fn horizontal(bounds: Rect) -> Self {
        Self {
            base: ViewBase::new(bounds),
            orientation: Orientation::Horizontal,
            value: 0,
            min_val: 0,
            max_val: 100,
            page_step: 10,
            arrow_step: 1,
            dragging_thumb: false,
            drag_anchor_offset: 0,
            hovered: ScrollBarHover::None,
            active: true,
            window_dragging: false,
            visibility: ScrollBarVisibility::Always,
        }
    }

    /// Set scrollbar parameters.
    ///
    /// # Arguments
    ///
    /// * `value` - Current scroll position.
    /// * `min` - Minimum value.
    /// * `max` - Maximum value.
    /// * `page_step` - Step for page up/down clicks on track.
    /// * `arrow_step` - Step for arrow button clicks.
    pub fn set_params(&mut self, value: i32, min: i32, max: i32, page_step: i32, arrow_step: i32) {
        self.min_val = min;
        self.max_val = max;
        self.page_step = page_step.max(1);
        self.arrow_step = arrow_step.max(1);
        self.set_value(value);
        if self.is_disabled() {
            self.dragging_thumb = false;
            self.hovered = ScrollBarHover::None;
        }
    }

    /// Get the current scroll value.
    #[must_use]
    pub fn value(&self) -> i32 {
        self.value
    }

    /// Set the scroll value (clamped to valid range).
    pub fn set_value(&mut self, value: i32) {
        self.value = value.clamp(self.min_val, self.max_val);
    }

    /// Get the minimum value.
    #[must_use]
    pub fn min_val(&self) -> i32 {
        self.min_val
    }

    /// Get the maximum value.
    #[must_use]
    pub fn max_val(&self) -> i32 {
        self.max_val
    }

    /// Get the page step size.
    #[must_use]
    pub fn page_step(&self) -> i32 {
        self.page_step
    }

    /// Get the arrow step size.
    #[must_use]
    pub fn arrow_step(&self) -> i32 {
        self.arrow_step
    }

    /// Get the scrollbar orientation.
    #[must_use]
    pub fn orientation(&self) -> Orientation {
        self.orientation
    }

    /// Check if the scrollbar is in active (focused window) state.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Whether there is nothing to scroll (`max == min`).
    ///
    /// A disabled scrollbar draws no thumb and ignores mouse input; its arrows
    /// and track use the theme's `scrollbar_*_disabled` pens.
    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.max_val <= self.min_val
    }

    /// Whether the thumb is currently being dragged.
    ///
    /// Owners use this to keep forwarding `Drag`/`Up` events after the pointer
    /// leaves the scrollbar while a thumb drag is in progress.
    #[must_use]
    pub fn is_dragging(&self) -> bool {
        self.dragging_thumb
    }

    /// Set the active state (affects rendering style: active vs inactive).
    pub fn set_active(&mut self, active: bool) {
        if self.active != active {
            self.active = active;
            self.base.mark_dirty();
        }
    }

    /// Set the window-dragging state (scrollbar renders with frame dragging colors).
    pub fn set_window_dragging(&mut self, dragging: bool) {
        if self.window_dragging != dragging {
            self.window_dragging = dragging;
            self.base.mark_dirty();
        }
    }

    /// Get the visibility mode.
    #[must_use]
    pub fn visibility(&self) -> ScrollBarVisibility {
        self.visibility
    }

    /// Set the visibility mode.
    pub fn set_visibility(&mut self, visibility: ScrollBarVisibility) {
        if self.visibility != visibility {
            self.visibility = visibility;
            self.base.mark_dirty();
        }
    }

    /// Whether this scrollbar should currently be rendered.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        match self.visibility {
            ScrollBarVisibility::Always => true,
            ScrollBarVisibility::Auto => self.max_val > self.min_val,
            ScrollBarVisibility::Hidden => false,
        }
    }

    /// Whether the theme hides this scrollbar while its window is unfocused.
    fn hidden_inactive(&self) -> bool {
        !self.active && theme::with_current(|t| t.scrollbar_inactive == ScrollbarInactive::Hidden)
    }

    /// Whether mouse input must be swallowed instead of acted on.
    fn input_suppressed(&self) -> bool {
        self.is_disabled() || self.hidden_inactive()
    }

    /// Theme-configured minimum thumb length for this orientation, in cells.
    fn theme_thumb_min(&self) -> i32 {
        theme::with_current(|t| {
            i32::from(match self.orientation {
                Orientation::Vertical => t.scrollbar_thumb_min_v,
                Orientation::Horizontal => t.scrollbar_thumb_min_h,
            })
        })
    }

    /// Calculate thumb position (cell coordinate).
    ///
    /// Returns the position of the thumb in track cells from the start.
    /// For vertical: row offset from arrow up.
    /// For horizontal: column offset from arrow left.
    #[cfg(test)]
    fn thumb_position(&self) -> usize {
        self.thumb_range().0
    }

    /// Calculate the thumb cell range (start, length).
    ///
    /// Both the offset and the minimum length come from the theme, so drawing
    /// and hit-testing always agree.
    fn thumb_range(&self) -> (usize, usize) {
        let bounds = self.base.bounds();
        let track_size = match self.orientation {
            Orientation::Vertical => i32::from(bounds.height.saturating_sub(2)),
            Orientation::Horizontal => i32::from(bounds.width.saturating_sub(2)),
        };

        scroll_thumb_geometry(
            self.value - self.min_val,
            self.max_val - self.min_val,
            track_size,
            self.theme_thumb_min(),
        )
    }

    /// Update value from mouse drag position.
    ///
    /// Called during thumb drag to update value proportionally.
    fn update_value_from_position(&mut self, position: usize) {
        if self.is_disabled() {
            self.set_value(self.min_val);
            return;
        }

        let bounds = self.base.bounds();
        let range = self.max_val - self.min_val;

        let track_size = match self.orientation {
            Orientation::Vertical => i32::from(bounds.height.saturating_sub(2)),
            Orientation::Horizontal => i32::from(bounds.width.saturating_sub(2)),
        };

        if track_size <= 0 {
            return;
        }

        // The thumb centre can travel `track_size - thumb_len` cells, so that
        // is the denominator that maps a pointer position back to a value.
        let (_, thumb_len) = scroll_thumb_geometry(0, range, track_size, self.theme_thumb_min());
        let track_size_usize = usize::try_from(track_size).unwrap_or(usize::MAX);
        let travel = track_size_usize.saturating_sub(thumb_len);
        if travel == 0 {
            self.set_value(self.min_val);
            return;
        }

        // A pointer beyond the last reachable cell means "scroll to the end".
        // Clamping before scaling keeps the multiply inside i64 range even for
        // mouse coordinates up to u16::MAX (the drag may leave the bar).
        let clamped = position.min(travel);
        let pos_i64 = i64::try_from(clamped).unwrap_or(i64::MAX);
        let offset =
            i32::try_from((pos_i64 * i64::from(range)) / i64::try_from(travel).unwrap_or(i64::MAX))
                .unwrap_or(range);
        self.set_value(self.min_val.saturating_add(offset));
    }

    /// Swallow mouse input for a disabled or theme-hidden scrollbar.
    fn swallow_input(&mut self, inside: bool, kind: MouseEventKind, event: &mut Event) {
        if !inside {
            return;
        }
        match kind {
            MouseEventKind::Down(MouseButton::Left)
            | MouseEventKind::Drag(MouseButton::Left)
            | MouseEventKind::Up(MouseButton::Left) => {
                self.dragging_thumb = false;
                event.handled = true;
            }
            _ => {}
        }
        if self.hovered != ScrollBarHover::None {
            self.hovered = ScrollBarHover::None;
            self.base.mark_dirty();
        }
    }

    /// Handle mouse event.
    fn handle_mouse(&mut self, event: &mut Event, mouse: MouseEvent) {
        let bounds = self.base.bounds();

        // Check if click is within bounds
        let col = mouse.column;
        let row = mouse.row;

        let inside = col >= bounds.x
            && col < bounds.x + bounds.width
            && row >= bounds.y
            && row < bounds.y + bounds.height;

        // A disabled bar (nothing to scroll) or one hidden by the theme while
        // its window is unfocused must not react; swallow presses inside the
        // bar so they cannot fall through to the window underneath.
        if self.input_suppressed() {
            self.swallow_input(inside, mouse.kind, event);
            return;
        }

        if !inside {
            // Capture an in-progress thumb drag even after the pointer leaves
            // the bar, so the value still follows the mouse.
            if self.dragging_thumb {
                match mouse.kind {
                    MouseEventKind::Drag(MouseButton::Left) => {
                        self.handle_mouse_drag(
                            col.saturating_sub(bounds.x),
                            row.saturating_sub(bounds.y),
                            event,
                        );
                        return;
                    }
                    MouseEventKind::Up(MouseButton::Left) => {
                        self.dragging_thumb = false;
                        event.handled = true;
                        return;
                    }
                    _ => {}
                }
            }
            // Clear hover when mouse leaves
            if self.hovered != ScrollBarHover::None {
                self.hovered = ScrollBarHover::None;
                self.base.mark_dirty();
            }
            return;
        }

        // Calculate relative position
        let rel_col = col - bounds.x;
        let rel_row = row - bounds.y;

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.handle_mouse_down(rel_col, rel_row, event);
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging_thumb => {
                self.handle_mouse_drag(rel_col, rel_row, event);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.dragging_thumb {
                    self.dragging_thumb = false;
                    event.handled = true;
                }
            }
            MouseEventKind::Moved => {
                // Update hover state based on which part the mouse is over
                let new_hover = match self.orientation {
                    Orientation::Vertical => {
                        if rel_row == 0 {
                            ScrollBarHover::Start
                        } else if rel_row >= bounds.height.saturating_sub(1) {
                            ScrollBarHover::End
                        } else {
                            let track_pos = (rel_row - 1) as usize;
                            let (thumb_pos, thumb_len) = self.thumb_range();
                            if track_pos >= thumb_pos && track_pos < thumb_pos + thumb_len {
                                ScrollBarHover::Thumb
                            } else {
                                ScrollBarHover::Track
                            }
                        }
                    }
                    Orientation::Horizontal => {
                        if rel_col == 0 {
                            ScrollBarHover::Start
                        } else if rel_col >= bounds.width.saturating_sub(1) {
                            ScrollBarHover::End
                        } else {
                            let track_pos = (rel_col - 1) as usize;
                            let (thumb_pos, thumb_len) = self.thumb_range();
                            if track_pos >= thumb_pos && track_pos < thumb_pos + thumb_len {
                                ScrollBarHover::Thumb
                            } else {
                                ScrollBarHover::Track
                            }
                        }
                    }
                };
                if new_hover != self.hovered {
                    self.hovered = new_hover;
                    self.base.mark_dirty();
                }
            }
            _ => {}
        }
    }

    /// Handle mouse button down.
    fn handle_mouse_down(&mut self, rel_col: u16, rel_row: u16, event: &mut Event) {
        let bounds = self.base.bounds();

        match self.orientation {
            Orientation::Vertical => {
                // Row 0 = up arrow, last row = down arrow, middle = track
                if rel_row == 0 {
                    // Up arrow
                    self.set_value(self.value.saturating_sub(self.arrow_step));
                    Self::broadcast_change(event);
                } else if rel_row >= bounds.height.saturating_sub(1) {
                    // Down arrow
                    self.set_value(self.value.saturating_add(self.arrow_step));
                    Self::broadcast_change(event);
                } else {
                    // Track area
                    let track_pos = (rel_row - 1) as usize;
                    let (thumb_pos, thumb_len) = self.thumb_range();

                    if track_pos >= thumb_pos && track_pos < thumb_pos + thumb_len {
                        // Click on thumb - start drag, remember grab offset within thumb
                        self.dragging_thumb = true;
                        self.drag_anchor_offset = track_pos - thumb_pos;
                    } else if track_pos < thumb_pos {
                        // Click above thumb - page up
                        self.set_value(self.value.saturating_sub(self.page_step));
                        Self::broadcast_change(event);
                    } else {
                        // Click below thumb - page down
                        self.set_value(self.value.saturating_add(self.page_step));
                        Self::broadcast_change(event);
                    }
                }
            }
            Orientation::Horizontal => {
                // Col 0 = left arrow, last col = right arrow, middle = track
                if rel_col == 0 {
                    // Left arrow
                    self.set_value(self.value.saturating_sub(self.arrow_step));
                    Self::broadcast_change(event);
                } else if rel_col >= bounds.width.saturating_sub(1) {
                    // Right arrow
                    self.set_value(self.value.saturating_add(self.arrow_step));
                    Self::broadcast_change(event);
                } else {
                    // Track area
                    let track_pos = (rel_col - 1) as usize;
                    let (thumb_pos, thumb_len) = self.thumb_range();

                    if track_pos >= thumb_pos && track_pos < thumb_pos + thumb_len {
                        // Click on thumb - start drag, remember grab offset within thumb
                        self.dragging_thumb = true;
                        self.drag_anchor_offset = track_pos - thumb_pos;
                    } else if track_pos < thumb_pos {
                        // Click left of thumb - page left
                        self.set_value(self.value.saturating_sub(self.page_step));
                        Self::broadcast_change(event);
                    } else {
                        // Click right of thumb - page right
                        self.set_value(self.value.saturating_add(self.page_step));
                        Self::broadcast_change(event);
                    }
                }
            }
        }

        event.handled = true;
    }

    /// Handle mouse drag (thumb being dragged).
    fn handle_mouse_drag(&mut self, rel_col: u16, rel_row: u16, event: &mut Event) {
        let old_value = self.value;

        match self.orientation {
            Orientation::Vertical => {
                // Subtract 1 for the up arrow, then apply anchor offset
                let track_pos = rel_row.saturating_sub(1) as usize;
                let effective_pos = track_pos.saturating_sub(self.drag_anchor_offset);
                self.update_value_from_position(effective_pos);
            }
            Orientation::Horizontal => {
                // Subtract 1 for the left arrow, then apply anchor offset
                let track_pos = rel_col.saturating_sub(1) as usize;
                let effective_pos = track_pos.saturating_sub(self.drag_anchor_offset);
                self.update_value_from_position(effective_pos);
            }
        }

        if self.value != old_value {
            Self::broadcast_change(event);
        }

        event.handled = true;
    }

    /// Broadcast scroll change event.
    fn broadcast_change(event: &mut Event) {
        *event = Event::broadcast(CM_SCROLL_CHANGED);
    }
}

impl View for ScrollBar {
    fn id(&self) -> crate::view::ViewId {
        self.base.id()
    }

    fn bounds(&self) -> Rect {
        self.base.bounds()
    }

    fn set_bounds(&mut self, bounds: Rect) {
        self.base.set_bounds(bounds);
    }

    fn draw(&self, canvas: &mut dyn Canvas, area: Rect) {
        // Don't draw if hidden
        if !self.is_visible() {
            return;
        }

        // Don't draw if area is empty
        if area.width == 0 || area.height == 0 {
            return;
        }

        let bounds = self.base.bounds();

        // Intersect with available area
        let draw_area = bounds.intersection(area);
        if draw_area.width == 0 || draw_area.height == 0 {
            return;
        }

        let hover = match self.hovered {
            ScrollBarHover::None => ScrollHover::None,
            ScrollBarHover::Start => ScrollHover::Start,
            ScrollBarHover::End => ScrollHover::End,
            ScrollBarHover::Track => ScrollHover::Track,
            ScrollBarHover::Thumb => ScrollHover::Thumb,
        };

        let spec = ScrollSpec {
            position: self.value - self.min_val,
            total: self.max_val - self.min_val,
            visible: self.page_step,
            active: self.active,
            hover,
            dragging: self.window_dragging,
        };

        canvas.draw_scrollbar(bounds, self.orientation, &spec, area);
    }

    fn handle_event(&mut self, event: &mut Event) {
        if event.handled {
            return;
        }

        if let EventKind::Mouse(mouse) = &event.kind {
            let mouse = *mouse;
            self.handle_mouse(event, mouse);
        }
    }

    fn state(&self) -> u16 {
        self.base.state()
    }

    fn set_state(&mut self, state: u16) {
        self.base.set_state(state);
    }

    fn grow_mode(&self) -> GrowMode {
        self.base.grow_mode()
    }

    fn set_grow_mode(&mut self, mode: GrowMode) {
        self.base.set_grow_mode(mode);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell_skin::{H_LEFT, H_RIGHT, V_DOWN, V_THUMB, V_UP};
    use crate::core::{Buffer, Color, Style};
    use crossterm::event::KeyModifiers;

    fn mouse_at(col: u16, row: u16, kind: MouseEventKind) -> Event {
        Event::mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    #[test]
    fn test_scrollbar_vertical_new() {
        let scrollbar = ScrollBar::vertical(Rect::new(10, 5, 1, 20));

        assert_eq!(scrollbar.orientation(), Orientation::Vertical);
        assert_eq!(scrollbar.value(), 0);
        assert_eq!(scrollbar.min_val(), 0);
        assert_eq!(scrollbar.max_val(), 100);
        assert_eq!(scrollbar.bounds(), Rect::new(10, 5, 1, 20));
    }

    #[test]
    fn test_scrollbar_set_params() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 10));

        scrollbar.set_params(25, 0, 100, 10, 1);

        assert_eq!(scrollbar.value(), 25);
        assert_eq!(scrollbar.min_val(), 0);
        assert_eq!(scrollbar.max_val(), 100);
    }

    #[test]
    fn test_scrollbar_value_clamped() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 10));

        scrollbar.set_params(0, 0, 50, 5, 1);

        // Value below min
        scrollbar.set_value(-10);
        assert_eq!(scrollbar.value(), 0);

        // Value above max
        scrollbar.set_value(100);
        assert_eq!(scrollbar.value(), 50);

        // Value in range
        scrollbar.set_value(25);
        assert_eq!(scrollbar.value(), 25);
    }

    #[test]
    fn test_scrollbar_thumb_position() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 12));
        // Height 12: 1 up arrow + 10 track + 1 down arrow

        scrollbar.set_params(0, 0, 100, 10, 1);
        // track_size = 10, min thumb length 1 → travel 9
        // value=0: 0 * 9 / 100 = 0
        assert_eq!(scrollbar.thumb_position(), 0);

        scrollbar.set_value(50);
        // value=50: 50 * 9 / 100 = 4
        assert_eq!(scrollbar.thumb_position(), 4);

        scrollbar.set_value(100);
        // value=100: 100 * 9 / 100 = 9 (thumb ends on the last track cell)
        assert_eq!(scrollbar.thumb_position(), 9);
    }

    #[test]
    fn test_scrollbar_draw_vertical() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 6));
        scrollbar.set_params(25, 0, 100, 10, 1);

        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 6));
        scrollbar.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 2, 6),
        );

        // Check up arrow at row 0
        assert_eq!(buf[(0, 0)].symbol(), V_UP.to_string().as_str());

        // Check down arrow at last row
        assert_eq!(buf[(0, 5)].symbol(), V_DOWN.to_string().as_str());

        // Thumb should be at position 1 (25/100 * 4 = 1, track size = 4)
        // Track rows: 1, 2, 3, 4 (4 rows for track)
        // Value 25 = thumb at position 1 from track start
        let thumb_pos = scrollbar.thumb_position();
        assert!(thumb_pos < 4); // Track size = height - 2 = 4
    }

    #[test]
    fn test_scrollbar_draw_horizontal() {
        let mut scrollbar = ScrollBar::horizontal(Rect::new(0, 0, 10, 1));
        scrollbar.set_params(50, 0, 100, 10, 1);

        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 2));
        scrollbar.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 10, 2),
        );

        // Check left arrow at column 0
        assert_eq!(buf[(0, 0)].symbol(), H_LEFT.to_string().as_str());

        // Check right arrow at last column
        assert_eq!(buf[(9, 0)].symbol(), H_RIGHT.to_string().as_str());

        // Track size = 8 (width - 2)
        // Value 50 = thumb at position 4 from track start
        let thumb_pos = scrollbar.thumb_position();
        assert!(thumb_pos < 8); // Track size
    }

    #[test]
    fn test_scrollbar_arrow_click() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 10));
        scrollbar.set_params(50, 0, 100, 10, 5); // arrow_step = 5

        // Click up arrow (row 0)
        let _old_value = scrollbar.value();
        scrollbar.set_value(scrollbar.value().saturating_sub(5));
        assert_eq!(scrollbar.value(), 45);

        // Click down arrow (last row)
        scrollbar.set_value(scrollbar.value().saturating_add(5));
        assert_eq!(scrollbar.value(), 50);
    }

    #[test]
    fn test_scrollbar_page_click() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 12));
        // Height 12: 1 up + 10 track + 1 down
        scrollbar.set_params(50, 0, 100, 20, 1); // page_step = 20

        // Simulate page up (click above thumb)
        let _old_value = scrollbar.value();
        scrollbar.set_value(scrollbar.value().saturating_sub(scrollbar.page_step));
        assert_eq!(scrollbar.value(), 30);

        // Simulate page down (click below thumb)
        scrollbar.set_value(scrollbar.value().saturating_add(scrollbar.page_step));
        assert_eq!(scrollbar.value(), 50);
    }

    #[test]
    fn test_scrollbar_horizontal_new() {
        let scrollbar = ScrollBar::horizontal(Rect::new(0, 10, 20, 1));

        assert_eq!(scrollbar.orientation(), Orientation::Horizontal);
        assert_eq!(scrollbar.value(), 0);
        assert_eq!(scrollbar.bounds(), Rect::new(0, 10, 20, 1));
    }

    #[test]
    fn test_scrollbar_small_bounds() {
        // Test with minimal height (should still work)
        let scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 3));
        assert_eq!(scrollbar.thumb_position(), 0);
    }

    #[test]
    fn test_scrollbar_track_click_logic() {
        // Test that clicking track positions work correctly
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 10));
        scrollbar.set_params(0, 0, 100, 10, 1);

        // Track size = 8 (height - 2)
        // At value 0, thumb is at position 0
        assert_eq!(scrollbar.thumb_position(), 0);

        // At value 50, track_pos = 50 * (8 - 1) / 100 = 3
        scrollbar.set_value(50);
        let pos = scrollbar.thumb_position();
        assert_eq!(pos, 3);
    }

    #[test]
    fn test_scrollbar_drag_far_outside_clamps_to_max() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 10));
        scrollbar.set_params(0, 0, 100, 10, 1);

        // Press the thumb at rel row 1 (track position 0) to start the drag.
        let mut down = mouse_at(0, 1, MouseEventKind::Down(MouseButton::Left));
        scrollbar.handle_event(&mut down);
        assert!(scrollbar.is_dragging());

        // Drag far below the bar: must not overflow and must clamp to max.
        let mut far = mouse_at(0, 60_000, MouseEventKind::Drag(MouseButton::Left));
        scrollbar.handle_event(&mut far);
        assert_eq!(scrollbar.value(), 100);

        // The release far outside bounds must end the drag.
        let mut up = mouse_at(0, 60_000, MouseEventKind::Up(MouseButton::Left));
        scrollbar.handle_event(&mut up);
        assert!(!scrollbar.is_dragging());
    }

    #[test]
    fn test_scrollbar_hover_tracks_start_and_end_arrows_separately() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 6));
        scrollbar.set_params(50, 0, 100, 10, 1);

        let mut start = mouse_at(0, 0, MouseEventKind::Moved);
        scrollbar.handle_event(&mut start);
        assert_eq!(scrollbar.hovered, ScrollBarHover::Start);

        let mut end = mouse_at(0, 5, MouseEventKind::Moved);
        scrollbar.handle_event(&mut end);
        assert_eq!(scrollbar.hovered, ScrollBarHover::End);

        // Track size 4, min length 1, value 50 → travel 3, thumb at row 1 + 1.
        let mut thumb = mouse_at(0, 2, MouseEventKind::Moved);
        scrollbar.handle_event(&mut thumb);
        assert_eq!(scrollbar.hovered, ScrollBarHover::Thumb);

        let mut track = mouse_at(0, 1, MouseEventKind::Moved);
        scrollbar.handle_event(&mut track);
        assert_eq!(scrollbar.hovered, ScrollBarHover::Track);
    }

    #[test]
    fn test_scrollbar_horizontal_hover_tracks_left_and_right_arrows_separately() {
        let mut scrollbar = ScrollBar::horizontal(Rect::new(0, 0, 6, 1));
        scrollbar.set_params(50, 0, 100, 10, 1);

        let mut start = mouse_at(0, 0, MouseEventKind::Moved);
        scrollbar.handle_event(&mut start);
        assert_eq!(scrollbar.hovered, ScrollBarHover::Start);

        let mut end = mouse_at(5, 0, MouseEventKind::Moved);
        scrollbar.handle_event(&mut end);
        assert_eq!(scrollbar.hovered, ScrollBarHover::End);
    }

    /// Runs `f` with a copy of the current theme after `mutate`, then restores
    /// the original so sequential tests share the default look.
    fn with_theme<R>(mutate: impl FnOnce(&mut crate::theme::Theme), f: impl FnOnce() -> R) -> R {
        let original = crate::theme::with_current(std::clone::Clone::clone);
        let mut themed = original.clone();
        mutate(&mut themed);
        crate::theme::set(themed);
        let result = f();
        crate::theme::set(original);
        result
    }

    #[test]
    fn test_scrollbar_range_zero_draws_no_thumb_with_disabled_pens() {
        with_theme(
            |t| {
                t.scrollbar_track_disabled = Style::default().fg(Color::Red).bg(Color::Black);
                t.scrollbar_arrows_disabled = Style::default().fg(Color::Green).bg(Color::Black);
                t.scrollbar_thumb_disabled = Style::default().fg(Color::Magenta).bg(Color::Black);
            },
            || {
                let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 6));
                scrollbar.set_params(0, 0, 0, 4, 1);
                assert!(scrollbar.is_disabled());

                let mut buf = Buffer::empty(Rect::new(0, 0, 1, 6));
                scrollbar.draw(
                    &mut crate::canvas::CellCanvas::new(&mut buf),
                    Rect::new(0, 0, 1, 6),
                );

                assert_eq!(
                    buf[(0, 0)].fg,
                    Color::Green,
                    "up arrow must use scrollbar_arrows_disabled"
                );
                assert_eq!(
                    buf[(0, 5)].fg,
                    Color::Green,
                    "down arrow must use scrollbar_arrows_disabled"
                );
                assert_eq!(
                    buf[(0, 2)].fg,
                    Color::Red,
                    "track must use scrollbar_track_disabled"
                );
                for row in 0..6 {
                    assert_ne!(
                        buf[(0, row)].symbol(),
                        V_THUMB.to_string().as_str(),
                        "range 0 must draw no thumb at row {row}"
                    );
                }
            },
        );
    }

    #[test]
    fn test_scrollbar_range_zero_ignores_clicks() {
        let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 6));
        scrollbar.set_params(0, 0, 0, 4, 1);

        for row in [0, 1, 5] {
            let mut down = mouse_at(0, row, MouseEventKind::Down(MouseButton::Left));
            scrollbar.handle_event(&mut down);
            assert!(down.handled, "range-0 click at row {row} must be swallowed");
        }

        assert_eq!(scrollbar.value(), 0);
        assert!(!scrollbar.is_dragging());
    }

    #[test]
    fn test_scrollbar_theme_thumb_min_length_at_edges() {
        with_theme(
            |t| t.scrollbar_thumb_min_v = 3,
            || {
                // Height 12 → 10 track cells; a 3-cell thumb travels 7 cells.
                let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 12));
                scrollbar.set_params(0, 0, 100, 10, 1);
                assert_eq!(scrollbar.thumb_range(), (0, 3));

                let mut buf = Buffer::empty(Rect::new(0, 0, 1, 12));
                scrollbar.draw(
                    &mut crate::canvas::CellCanvas::new(&mut buf),
                    Rect::new(0, 0, 1, 12),
                );
                for row in 1..=3 {
                    assert_eq!(buf[(0, row)].symbol(), V_THUMB.to_string().as_str());
                }

                scrollbar.set_value(50);
                assert_eq!(scrollbar.thumb_range(), (3, 3));

                // At the end the thumb covers the last three track cells.
                scrollbar.set_value(100);
                assert_eq!(scrollbar.thumb_range(), (7, 3));

                let mut buf = Buffer::empty(Rect::new(0, 0, 1, 12));
                scrollbar.draw(
                    &mut crate::canvas::CellCanvas::new(&mut buf),
                    Rect::new(0, 0, 1, 12),
                );
                for row in 8..=10 {
                    assert_eq!(buf[(0, row)].symbol(), V_THUMB.to_string().as_str());
                }
                assert_eq!(buf[(0, 11)].symbol(), V_DOWN.to_string().as_str());
            },
        );
    }

    #[test]
    fn test_scrollbar_theme_thumb_min_length_horizontal() {
        with_theme(
            |t| t.scrollbar_thumb_min_h = 3,
            || {
                // Width 10 → 8 track cells; a 3-cell thumb travels 5 cells.
                let mut scrollbar = ScrollBar::horizontal(Rect::new(0, 0, 10, 1));
                scrollbar.set_params(0, 0, 100, 8, 1);
                assert_eq!(scrollbar.thumb_range(), (0, 3));

                scrollbar.set_value(100);
                assert_eq!(scrollbar.thumb_range(), (5, 3));
            },
        );
    }

    #[test]
    fn test_scrollbar_hidden_inactive_draws_nothing_until_focused() {
        with_theme(
            |t| t.scrollbar_inactive = ScrollbarInactive::Hidden,
            || {
                let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 6));
                scrollbar.set_params(50, 0, 100, 10, 1);
                scrollbar.set_active(false);

                let mut buf = Buffer::empty(Rect::new(0, 0, 1, 6));
                for row in 0..6 {
                    buf.cell_mut((0, row)).expect("cell").set_char('X');
                }
                scrollbar.draw(
                    &mut crate::canvas::CellCanvas::new(&mut buf),
                    Rect::new(0, 0, 1, 6),
                );
                for row in 0..6 {
                    assert_eq!(
                        buf[(0, row)].symbol(),
                        "X",
                        "hidden inactive scrollbar must not draw row {row}"
                    );
                }

                // Focus brings it back.
                scrollbar.set_active(true);
                scrollbar.draw(
                    &mut crate::canvas::CellCanvas::new(&mut buf),
                    Rect::new(0, 0, 1, 6),
                );
                assert_eq!(buf[(0, 0)].symbol(), V_UP.to_string().as_str());
                assert!(buf
                    .content()
                    .iter()
                    .any(|cell| cell.symbol() == V_THUMB.to_string().as_str()));
            },
        );
    }

    #[test]
    fn test_scrollbar_hidden_inactive_ignores_clicks() {
        with_theme(
            |t| t.scrollbar_inactive = ScrollbarInactive::Hidden,
            || {
                let mut scrollbar = ScrollBar::vertical(Rect::new(0, 0, 1, 10));
                scrollbar.set_params(50, 0, 100, 10, 1);
                scrollbar.set_active(false);

                let mut down = mouse_at(0, 1, MouseEventKind::Down(MouseButton::Left));
                scrollbar.handle_event(&mut down);

                assert!(down.handled, "clicks on a hidden bar must be swallowed");
                assert_eq!(scrollbar.value(), 50);
                assert!(!scrollbar.is_dragging());
            },
        );
    }
}
