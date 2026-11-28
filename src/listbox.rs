//! `ListBox` — scrollable selectable list widget.
//!
//! A `ListBox` displays a vertical list of items with keyboard and mouse
//! navigation. One item is highlighted at a time (single-selection model).
//! If content exceeds the visible area, a scrollbar is shown.
//!
//! # Example
//!
//! ```ignore
//! use four_turbo_tui::{ListBox, Rect};
//!
//! let list = ListBox::new(Rect::new(5, 3, 20, 10))
//!     .with_items(vec![
//!         "Apple".into(),
//!         "Banana".into(),
//!         "Cherry".into(),
//!     ])
//!     .with_selected(1);
//! ```

use crate::canvas::Canvas;
use crate::command::CM_SCROLL_CHANGED;
use crate::core::Rect;
use crate::scrollbar::ScrollBar;
use crate::theme;
use crate::view::{
    Event, EventKind, GrowMode, View, ViewBase, ViewId, OF_SELECTABLE, SF_DRAGGING, SF_FOCUSED,
};
use crossterm::event::{KeyCode, MouseButton, MouseEventKind};
use std::any::Any;

/// Scrollable selectable list widget with single-selection model.
///
/// # Keyboard Navigation
///
/// | Key | Action |
/// |-----|--------|
/// | Up / Down | Select previous/next item |
/// | Page Up / Page Down | Scroll by one page |
/// | Home | Select first item |
/// | End | Select last item |
///
/// # Mouse Navigation
///
/// - Click on an item to select it
/// - Scroll wheel to move selection up/down
///
/// # Visual Style
///
/// When content overflows, the right column hosts the shared
/// [`ScrollBar`](crate::scrollbar::ScrollBar) widget, so it supports hover
/// highlighting, active/inactive styling, arrows, track paging and thumb
/// dragging exactly like the frame scrollbars.
///
/// ```text
/// ┌─────────────────────┐
/// │ Item 1              │  ← normal style
/// │ ▓ Item 2 ▓          │  ← selected style (highlighted)
/// │ Item 3              │
/// │ ▲                   │  ← scrollbar (when content overflows)
/// │ █                   │
/// │ ▼                   │
/// └─────────────────────┘
/// ```
pub struct ListBox {
    /// Embedded base providing `ViewId`, bounds, state, options.
    base: ViewBase,
    /// List of display items.
    items: Vec<String>,
    /// Index of the currently selected item (0-based).
    selected: usize,
    /// Scroll offset (first visible item index).
    scroll: usize,
    /// Shared scrollbar widget shown in the right column when content overflows.
    scrollbar: ScrollBar,
}

impl ListBox {
    /// Create a new empty `ListBox` with the given bounds.
    ///
    /// The list is selectable (can receive focus).
    ///
    /// # Arguments
    ///
    /// * `bounds` — Position and size of the list area.
    #[must_use]
    pub fn new(bounds: Rect) -> Self {
        let mut base = ViewBase::with_options(bounds, OF_SELECTABLE);
        base.set_grow_mode(GrowMode::GROW_HI_X | GrowMode::GROW_HI_Y);
        Self {
            base,
            items: Vec::new(),
            selected: 0,
            scroll: 0,
            scrollbar: ScrollBar::vertical(Rect::default()),
        }
    }

    /// Set the grow mode used when the owning container is resized.
    ///
    /// Defaults to [`GrowMode::GROW_HI_X`]`|`[`GrowMode::GROW_HI_Y`] so the
    /// list fills its window interior.
    #[must_use]
    pub fn with_grow_mode(mut self, mode: GrowMode) -> Self {
        self.base.set_grow_mode(mode);
        self
    }

    /// Set the list items, replacing any existing items.
    ///
    /// The selected index is clamped to the new item count.
    #[must_use]
    pub fn with_items(mut self, items: Vec<String>) -> Self {
        self.items = items;
        let max_idx = self.items.len().saturating_sub(1);
        if self.selected > max_idx {
            self.selected = max_idx;
        }
        self.clamp_scroll();
        self
    }

    /// Set the initially selected item index.
    ///
    /// Clamped to the valid range `0..items.len()`.
    #[must_use]
    pub fn with_selected(mut self, selected: usize) -> Self {
        self.selected = selected;
        let max_idx = self.items.len().saturating_sub(1);
        if self.selected > max_idx {
            self.selected = max_idx;
        }
        self.clamp_scroll();
        self
    }

    /// Get the list of items.
    #[must_use]
    pub fn items(&self) -> &[String] {
        &self.items
    }

    /// Get the currently selected index.
    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Get the text of the currently selected item, if any.
    #[must_use]
    pub fn selected_text(&self) -> Option<&str> {
        self.items.get(self.selected).map(String::as_str)
    }

    /// Get the current scroll offset (first visible item index).
    #[must_use]
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Set the list items (mutable setter).
    pub fn set_items(&mut self, items: Vec<String>) {
        self.items = items;
        let max_idx = self.items.len().saturating_sub(1);
        if self.selected > max_idx {
            self.selected = max_idx;
        }
        self.clamp_scroll();
        self.base.mark_dirty();
    }

    /// Set the selected index directly.
    pub fn set_selected(&mut self, selected: usize) {
        self.selected = selected.min(self.items.len().saturating_sub(1));
        self.clamp_scroll();
        self.base.mark_dirty();
    }

    /// Push a new item onto the list.
    ///
    /// The item is added at the end. Scroll is clamped and the view is marked
    /// dirty so the next draw will show the new item.
    pub fn push_item(&mut self, item: String) {
        self.items.push(item);
        self.clamp_scroll();
        self.base.mark_dirty();
    }

    /// Get the current option flags.
    #[must_use]
    pub fn get_options(&self) -> u16 {
        self.base.options()
    }

    /// Set the option flags directly.
    pub fn set_options(&mut self, options: u16) {
        self.base.set_options(options);
    }

    /// Select the previous item (wrapping not allowed).
    fn select_prev(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
            // Scroll up if selection moved above visible area
            if self.selected < self.scroll {
                self.scroll = self.selected;
            }
        }
    }

    /// Select the next item (wrapping not allowed).
    fn select_next(&mut self) {
        if self.selected < self.items.len().saturating_sub(1) {
            self.selected += 1;
            // Scroll down if selection moved below visible area
            let visible_lines = self.visible_lines();
            if self.selected >= self.scroll + visible_lines {
                self.scroll = self
                    .selected
                    .saturating_sub(visible_lines.saturating_sub(1));
            }
        }
    }

    /// Scroll one page up.
    fn page_up(&mut self) {
        let page_size = self.visible_lines();
        if self.selected > page_size {
            self.selected -= page_size;
            self.scroll = self.scroll.saturating_sub(page_size);
        } else {
            self.selected = 0;
            self.scroll = 0;
        }
    }

    /// Scroll one page down.
    fn page_down(&mut self) {
        let page_size = self.visible_lines();
        let max_idx = self.items.len().saturating_sub(1);
        if self.selected + page_size < max_idx {
            self.selected += page_size;
            self.scroll += page_size;
        } else {
            self.selected = max_idx;
            // Adjust scroll so the last item is visible
            self.scroll = self.selected.saturating_sub(page_size.saturating_sub(1));
        }
        self.clamp_scroll();
    }

    /// Number of visible lines in the list area (height of bounds).
    fn visible_lines(&self) -> usize {
        let bounds = self.base.bounds();
        usize::from(bounds.height)
    }

    /// Whether the scrollbar should be shown.
    ///
    /// A bar needs its own column, so a one-column list never treats its only
    /// column as a scrollbar.
    fn needs_scrollbar(&self) -> bool {
        let bounds = self.base.bounds();
        bounds.width >= 2 && self.items.len() > usize::from(bounds.height)
    }

    /// Clamp scroll offset to valid range.
    fn clamp_scroll(&mut self) {
        let bounds = self.base.bounds();
        let visible = usize::from(bounds.height);
        let max_scroll = self.items.len().saturating_sub(visible);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
        // Also ensure selected stays in scroll range
        if self.selected < self.scroll {
            self.scroll = self.selected;
        }
        if !self.items.is_empty() && self.selected >= self.scroll + visible {
            self.scroll = self.selected.saturating_sub(visible.saturating_sub(1));
        }
        self.sync_scrollbar();
    }

    /// Check if a mouse position is inside the list bounds.
    fn is_inside(&self, col: u16, row: u16) -> bool {
        let b = self.base_bounds();
        col >= b.x && col < b.x + b.width && row >= b.y && row < b.y + b.height
    }

    fn base_bounds(&self) -> Rect {
        self.base.bounds()
    }

    /// Bounds of the embedded scrollbar: the rightmost column of the list.
    fn scrollbar_bounds(&self) -> Rect {
        let b = self.base_bounds();
        Rect::new(b.x + b.width.saturating_sub(1), b.y, 1, b.height)
    }

    /// Whether a mouse position lies on the embedded scrollbar column.
    fn is_on_scrollbar(&self, col: u16, row: u16) -> bool {
        if !self.needs_scrollbar() {
            return false;
        }
        let b = self.scrollbar_bounds();
        col >= b.x && col < b.x + b.width && row >= b.y && row < b.y + b.height
    }

    /// Push the current scroll window into the shared scrollbar widget.
    fn sync_scrollbar(&mut self) {
        let bounds = self.scrollbar_bounds();
        self.scrollbar.set_bounds(bounds);
        self.scrollbar
            .set_active(self.base.state() & SF_FOCUSED != 0);

        let visible = usize::from(bounds.height);
        let max_scroll = self.items.len().saturating_sub(visible);
        let max = i32::try_from(max_scroll).unwrap_or(i32::MAX);
        let page_step = i32::try_from(visible.max(1)).unwrap_or(i32::MAX);
        let value = i32::try_from(self.scroll).unwrap_or(i32::MAX);
        self.scrollbar.set_params(value, 0, max, page_step, 1);
    }

    /// Adopt the scrollbar's value as the new scroll window.
    ///
    /// The selection is pulled to the nearest visible edge when it fell out of
    /// the window, but the scroll offset itself is not re-clamped: a track
    /// click must not be undone by the selection staying in place.
    fn apply_scrollbar_value(&mut self) {
        let visible = self.visible_lines();
        let max_scroll = self.items.len().saturating_sub(visible);
        self.scroll = usize::try_from(self.scrollbar.value().max(0))
            .unwrap_or(0)
            .min(max_scroll);

        if self.items.is_empty() {
            return;
        }
        if self.selected < self.scroll {
            self.selected = self.scroll;
        } else if self.selected >= self.scroll + visible {
            self.selected = (self.scroll + visible).saturating_sub(1);
        }
    }

    /// Forward a mouse event to the shared scrollbar and adopt its value.
    fn forward_to_scrollbar(&mut self, event: &mut Event) {
        let old_value = self.scrollbar.value();
        self.scrollbar.handle_event(event);
        if self.scrollbar.value() != old_value {
            self.apply_scrollbar_value();
        }
        // The scrollbar signals a value change with a broadcast, and a thumb
        // press is a handled mouse down; both must not leak to the row click.
        if event.handled || matches!(&event.kind, EventKind::Broadcast(CM_SCROLL_CHANGED)) {
            event.clear();
        }
        self.base.mark_dirty();
    }
}

impl View for ListBox {
    fn id(&self) -> ViewId {
        self.base.id()
    }

    fn bounds(&self) -> Rect {
        self.base.bounds()
    }

    fn set_bounds(&mut self, bounds: Rect) {
        self.base.set_bounds(bounds);
        self.clamp_scroll();
    }

    fn draw(&self, canvas: &mut dyn Canvas, clip: Rect) {
        let bounds = self.base_bounds();
        let draw_area = bounds.intersection(clip);
        if draw_area.width == 0 || draw_area.height == 0 {
            return;
        }

        let show_scrollbar = self.needs_scrollbar();

        // Determine content width (reserve 1 column for scrollbar if needed)
        let content_width = if show_scrollbar {
            bounds.width.saturating_sub(1)
        } else {
            bounds.width
        };
        if content_width == 0 {
            return;
        }

        let (normal_style, selected_style) =
            theme::with_current(|t| (t.list_box_normal, t.list_box_selected));

        // Draw visible items
        let visible = usize::from(bounds.height);
        for i in 0..visible.min(self.items.len().saturating_sub(self.scroll)) {
            let item_idx = self.scroll + i;
            let row = bounds.y + u16::try_from(i).unwrap_or(0);

            // Skip rows outside clip
            if row < clip.y || row >= clip.y + clip.height {
                continue;
            }

            let is_selected = item_idx == self.selected;
            let style = if is_selected {
                selected_style
            } else {
                normal_style
            };

            // Fill entire row background
            let row_rect = Rect::new(bounds.x, row, content_width, 1).intersection(clip);
            canvas.fill(row_rect, ' ', style);

            // Draw item text (clipped)
            if let Some(item) = self.items.get(item_idx) {
                canvas.draw_text(bounds.x, row, item, style, clip);
            }
        }

        // Fill remaining visible rows with background
        let remaining = visible.saturating_sub(self.items.len().saturating_sub(self.scroll));
        for i in 0..remaining {
            let row = bounds.y
                + u16::try_from(self.items.len().saturating_sub(self.scroll) + i).unwrap_or(0);
            if row < clip.y || row >= clip.y + clip.height {
                continue;
            }
            let row_rect = Rect::new(bounds.x, row, content_width, 1).intersection(clip);
            canvas.fill(row_rect, ' ', normal_style);
        }

        // Draw the shared scrollbar widget in the reserved column.
        if show_scrollbar {
            self.scrollbar.draw(canvas, clip);
        }
    }

    fn handle_event(&mut self, event: &mut Event) {
        if event.is_cleared() {
            return;
        }

        match event.kind.clone() {
            EventKind::Key(key) => {
                if self.items.is_empty() {
                    return;
                }
                match key.code {
                    KeyCode::Up => {
                        self.select_prev();
                        event.clear();
                    }
                    KeyCode::Down => {
                        self.select_next();
                        event.clear();
                    }
                    KeyCode::PageUp => {
                        self.page_up();
                        event.clear();
                    }
                    KeyCode::PageDown => {
                        self.page_down();
                        event.clear();
                    }
                    KeyCode::Home => {
                        self.selected = 0;
                        self.scroll = 0;
                        event.clear();
                    }
                    KeyCode::End => {
                        self.selected = self.items.len() - 1;
                        self.scroll = self.selected.saturating_sub(
                            usize::from(self.base_bounds().height).saturating_sub(1),
                        );
                        event.clear();
                    }
                    _ => {}
                }
            }
            EventKind::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Moved => {
                    // Always forward so the bar clears its own hover when the
                    // pointer is outside the column.
                    self.scrollbar.handle_event(event);
                    self.base.mark_dirty();
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if self.is_on_scrollbar(mouse.column, mouse.row) {
                        // Never fall through to row selection on the bar.
                        self.forward_to_scrollbar(event);
                        // A thumb press starts a drag that must keep receiving
                        // events after the pointer leaves the bar.
                        if self.scrollbar.is_dragging() {
                            self.base.set_state(self.base.state() | SF_DRAGGING);
                        }
                    } else if self.is_inside(mouse.column, mouse.row) {
                        let bounds = self.base_bounds();
                        let rel_row = usize::from(mouse.row - bounds.y);
                        let index = self.scroll + rel_row;
                        if index < self.items.len() {
                            self.selected = index;
                        }
                        self.base.mark_dirty();
                        event.clear();
                    }
                }
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => {
                    let dragging = self.base.state() & SF_DRAGGING != 0;
                    if self.is_on_scrollbar(mouse.column, mouse.row) || dragging {
                        self.forward_to_scrollbar(event);
                    }
                    if matches!(mouse.kind, MouseEventKind::Up(_)) {
                        self.base.set_state(self.base.state() & !SF_DRAGGING);
                    }
                }
                MouseEventKind::ScrollUp => {
                    if self.is_inside(mouse.column, mouse.row) {
                        self.select_prev();
                        event.clear();
                    }
                }
                MouseEventKind::ScrollDown => {
                    if self.is_inside(mouse.column, mouse.row) {
                        self.select_next();
                        event.clear();
                    }
                }
                _ => {}
            },
            _ => {}
        }

        // Keyboard and wheel movement change the window; keep the bar in sync.
        self.sync_scrollbar();
    }

    fn can_focus(&self) -> bool {
        true
    }

    fn state(&self) -> u16 {
        self.base.state()
    }

    fn set_state(&mut self, state: u16) {
        let changed = self.base.state() != state;
        self.base.set_state(state);
        self.scrollbar.set_active(state & SF_FOCUSED != 0);
        if changed {
            self.base.mark_dirty();
        }
    }

    fn options(&self) -> u16 {
        self.base.options()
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

    fn handle_drop(&mut self, payload: Box<dyn Any>) -> bool {
        match payload.downcast::<String>() {
            Ok(item) => {
                self.push_item((*item).clone());
                true
            }
            Err(_) => false,
        }
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Buffer;
    use crate::view::{SF_FOCUSED, SF_VISIBLE};
    use crossterm::event::{KeyModifiers, MouseEvent};

    fn sample_items() -> Vec<String> {
        vec![
            "Apple".into(),
            "Banana".into(),
            "Cherry".into(),
            "Date".into(),
            "Elderberry".into(),
            "Fig".into(),
            "Grape".into(),
        ]
    }

    #[test]
    fn test_listbox_new() {
        let list = ListBox::new(Rect::new(10, 5, 20, 10));

        assert_eq!(list.bounds(), Rect::new(10, 5, 20, 10));
        assert!(list.items().is_empty());
        assert_eq!(list.selected(), 0);
        assert_eq!(list.scroll(), 0);
        assert!(list.can_focus());
        assert_ne!(list.options() & OF_SELECTABLE, 0);
    }

    #[test]
    fn test_listbox_with_items() {
        let items = sample_items();
        let list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(items.clone());

        assert_eq!(list.items().len(), 7);
        assert_eq!(list.items()[0], "Apple");
        assert_eq!(list.selected(), 0);
    }

    #[test]
    fn test_listbox_with_selected() {
        let items = sample_items();
        let list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(items)
            .with_selected(3);

        assert_eq!(list.selected(), 3);
        assert_eq!(list.selected_text(), Some("Date"));
    }

    #[test]
    fn test_listbox_selected_clamped_to_empty() {
        let list = ListBox::new(Rect::new(0, 0, 20, 10)).with_selected(5); // No items, clamped to 0

        assert_eq!(list.selected(), 0);
        assert!(list.items().is_empty());
    }

    #[test]
    fn test_listbox_selected_clamped_to_max() {
        let list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(vec!["A".into(), "B".into()])
            .with_selected(99); // Clamped to 1

        assert_eq!(list.selected(), 1);
    }

    #[test]
    fn test_listbox_select_next() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(sample_items());

        assert_eq!(list.selected(), 0);

        list.select_next();
        assert_eq!(list.selected(), 1);

        list.select_next();
        assert_eq!(list.selected(), 2);
    }

    #[test]
    fn test_listbox_select_next_at_end() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(sample_items())
            .with_selected(6); // Last item

        list.select_next();
        assert_eq!(list.selected(), 6); // Stays at end
    }

    #[test]
    fn test_listbox_select_prev() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(sample_items())
            .with_selected(4);

        list.select_prev();
        assert_eq!(list.selected(), 3);

        list.select_prev();
        assert_eq!(list.selected(), 2);
    }

    #[test]
    fn test_listbox_select_prev_at_start() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(sample_items());

        list.select_prev();
        assert_eq!(list.selected(), 0); // Stays at start
    }

    #[test]
    fn test_listbox_select_prev_triggers_scroll() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 3)) // visible 3 lines
            .with_items(sample_items())
            .with_selected(3);

        assert_eq!(list.scroll, 1); // scroll adjusted so selected (3) is visible in 3 lines: scroll = selected - (3-1) = 3-2 = 1
                                    // Wait, let me recalculate. visible_lines = 3, selected = 3
                                    // clamp_scroll: selected >= scroll + visible => 3 >= 1 + 3 => 3 >= 4 => false
                                    // Actually scroll was set in with_selected -> clamp_scroll
                                    // scroll starts at 0. clamp_scroll runs.
                                    // visible = 3, max_scroll = 7 - 3 = 4. scroll=0 <= 4 ok.
                                    // selected=3, scroll=0, visible=3 => 0 + 3 = 3, selected(3) >= 3 => scroll = 3-2 = 1
                                    // So scroll=1 now.
        assert_eq!(list.scroll, 1);
        assert_eq!(list.selected, 3);

        // Move up: selected goes to 2, which is >= scroll(1) so no scroll change
        list.select_prev();
        assert_eq!(list.selected, 2);
        assert_eq!(list.scroll, 1); // 2 >= 1 (scroll) and 2 < 1+3(4) so fine

        // Move up: selected goes to 1, which is < scroll(1) -> scroll goes to 1
        list.select_prev();
        assert_eq!(list.selected, 1);
        assert_eq!(list.scroll, 1); // 1 >= 1 but 1 < 1+3, so stays

        // Move up: selected goes to 0, which is < scroll(1) -> scroll goes to 0
        list.select_prev();
        assert_eq!(list.selected, 0);
        assert_eq!(list.scroll, 0);
    }

    #[test]
    fn test_listbox_select_next_triggers_scroll() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 3)) // visible 3 lines
            .with_items(sample_items())
            .with_selected(0);

        assert_eq!(list.scroll, 0);

        // Move down to index 2 (last visible)
        list.select_next();
        list.select_next();
        assert_eq!(list.selected, 2);
        assert_eq!(list.scroll, 0); // still visible

        // Move down once more — selected=3, scroll should move to 1
        list.select_next();
        assert_eq!(list.selected, 3);
        assert_eq!(list.scroll, 1); // 3 >= 0+3=3, so scroll = 3-(3-1)=1

        // Move down — selected=4, scroll=2
        list.select_next();
        assert_eq!(list.selected, 4);
        assert_eq!(list.scroll, 2);
    }

    #[test]
    fn test_listbox_page_up() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 3))
            .with_items(sample_items())
            .with_selected(6);

        // page_size = 3, selected = 6
        // page_up: selected = 6 - 3 = 3
        list.page_up();
        assert_eq!(list.selected, 3);
    }

    #[test]
    fn test_listbox_page_up_at_top() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 3))
            .with_items(sample_items())
            .with_selected(2);

        list.page_up();
        assert_eq!(list.selected, 0);
        assert_eq!(list.scroll, 0);
    }

    #[test]
    fn test_listbox_page_down() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 3))
            .with_items(sample_items())
            .with_selected(0);

        // page_size = 3, selected = 0
        // page_down: selected = 0 + 3 = 3
        list.page_down();
        assert_eq!(list.selected, 3);
    }

    #[test]
    fn test_listbox_page_down_at_end() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 3))
            .with_items(sample_items())
            .with_selected(5);

        list.page_down();
        assert_eq!(list.selected, 6); // Last item (max_idx = 6)
    }

    #[test]
    fn test_listbox_home() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(sample_items())
            .with_selected(5);

        let key = crossterm::event::KeyEvent::new(KeyCode::Home, KeyModifiers::empty());
        let mut event = Event::key(key);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.selected(), 0);
        assert_eq!(list.scroll(), 0);
    }

    #[test]
    fn test_listbox_end() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(sample_items());

        let key = crossterm::event::KeyEvent::new(KeyCode::End, KeyModifiers::empty());
        let mut event = Event::key(key);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.selected(), 6); // Last index
    }

    #[test]
    fn test_listbox_home_empty() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10));

        let key = crossterm::event::KeyEvent::new(KeyCode::Home, KeyModifiers::empty());
        let mut event = Event::key(key);
        list.handle_event(&mut event);

        assert!(!event.is_cleared()); // Not consumed — no items
    }

    #[test]
    fn test_listbox_key_up_event() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(sample_items())
            .with_selected(3);

        let key = crossterm::event::KeyEvent::new(KeyCode::Up, KeyModifiers::empty());
        let mut event = Event::key(key);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.selected(), 2);
    }

    #[test]
    fn test_listbox_key_down_event() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(sample_items())
            .with_selected(3);

        let key = crossterm::event::KeyEvent::new(KeyCode::Down, KeyModifiers::empty());
        let mut event = Event::key(key);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.selected(), 4);
    }

    #[test]
    fn test_listbox_mouse_click_selects() {
        let mut list = ListBox::new(Rect::new(10, 5, 20, 10)).with_items(sample_items());

        // Click on row 7 (relative to bounds: 2) → index 2
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 12,
            row: 7,
            modifiers: KeyModifiers::empty(),
        };
        let mut event = Event::mouse(mouse);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.selected(), 2);
        assert_eq!(list.selected_text(), Some("Cherry"));
    }

    #[test]
    fn test_listbox_mouse_click_outside() {
        let mut list = ListBox::new(Rect::new(10, 5, 20, 10)).with_items(sample_items());

        // Click outside bounds
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 5,
            row: 5,
            modifiers: KeyModifiers::empty(),
        };
        let mut event = Event::mouse(mouse);
        list.handle_event(&mut event);

        assert!(!event.is_cleared());
        assert_eq!(list.selected(), 0);
    }

    #[test]
    fn test_listbox_mouse_click_beyond_items() {
        let mut list = ListBox::new(Rect::new(10, 5, 20, 10)).with_items(sample_items());

        // Click on row 14 (relative: 9) — inside bounds but index 9 is beyond 7 items
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 12,
            row: 14,
            modifiers: KeyModifiers::empty(),
        };
        let mut event = Event::mouse(mouse);
        list.handle_event(&mut event);

        // Event consumed (inside bounds) but selection unchanged (no item at index 9)
        assert!(event.is_cleared());
        assert_eq!(list.selected(), 0);
    }

    #[test]
    fn test_listbox_scroll_wheel_up() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(sample_items())
            .with_selected(3);

        let mouse = MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 5,
            row: 5,
            modifiers: KeyModifiers::empty(),
        };
        let mut event = Event::mouse(mouse);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.selected(), 2);
    }

    #[test]
    fn test_listbox_scroll_wheel_down() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(sample_items())
            .with_selected(3);

        let mouse = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 5,
            row: 5,
            modifiers: KeyModifiers::empty(),
        };
        let mut event = Event::mouse(mouse);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.selected(), 4);
    }

    #[test]
    fn test_listbox_scroll_wheel_outside_bounds() {
        let mut list = ListBox::new(Rect::new(10, 10, 20, 10))
            .with_items(sample_items())
            .with_selected(3);

        // Scroll outside bounds
        let mouse = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 5,
            row: 5,
            modifiers: KeyModifiers::empty(),
        };
        let mut event = Event::mouse(mouse);
        list.handle_event(&mut event);

        assert!(!event.is_cleared()); // Not consumed
        assert_eq!(list.selected(), 3);
    }

    #[test]
    fn test_listbox_empty_list() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10));

        // Key events should not crash on empty list
        let key = crossterm::event::KeyEvent::new(KeyCode::Down, KeyModifiers::empty());
        let mut event = Event::key(key);
        list.handle_event(&mut event);

        assert!(!event.is_cleared());
        assert_eq!(list.selected(), 0);
    }

    #[test]
    fn test_listbox_single_item() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(vec!["Only".into()]);

        assert_eq!(list.selected(), 0);

        list.select_next(); // At end, shouldn't move
        assert_eq!(list.selected(), 0);

        list.select_prev(); // At start, shouldn't move
        assert_eq!(list.selected(), 0);
    }

    #[test]
    fn test_listbox_selected_text() {
        let list = ListBox::new(Rect::new(0, 0, 20, 10))
            .with_items(sample_items())
            .with_selected(2);

        assert_eq!(list.selected_text(), Some("Cherry"));

        let empty_list = ListBox::new(Rect::new(0, 0, 20, 10));
        assert_eq!(empty_list.selected_text(), None);
    }

    #[test]
    fn test_listbox_needs_scrollbar() {
        // More items than visible lines
        let list = ListBox::new(Rect::new(0, 0, 20, 3)).with_items(sample_items()); // 7 items, 3 visible

        assert!(list.needs_scrollbar());

        // Fewer items than visible lines
        let list2 = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(sample_items()); // 7 items, 10 visible

        assert!(!list2.needs_scrollbar());
    }

    #[test]
    fn test_listbox_set_items_updates_list() {
        let mut list =
            ListBox::new(Rect::new(0, 0, 20, 10)).with_items(vec!["A".into(), "B".into()]);

        assert_eq!(list.items().len(), 2);

        list.set_items(vec!["X".into(), "Y".into(), "Z".into()]);
        assert_eq!(list.items().len(), 3);
        assert_eq!(list.items()[2], "Z");
    }

    #[test]
    fn test_listbox_set_selected() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(sample_items());

        list.set_selected(5);
        assert_eq!(list.selected(), 5);

        list.set_selected(99); // Clamped to 6
        assert_eq!(list.selected(), 6);
    }

    #[test]
    fn test_listbox_draw() {
        let list = ListBox::new(Rect::new(0, 0, 20, 5)).with_items(sample_items());
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 10));
        list.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 30, 10),
        );

        // Items should be drawn
        let content = buf.content();
        let has_apple = content.iter().any(|cell| cell.symbol().contains('A'));
        assert!(has_apple, "ListBox should draw its items");
    }

    #[test]
    fn test_listbox_draw_empty() {
        let list = ListBox::new(Rect::new(0, 0, 20, 5));
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 5));
        list.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 20, 5),
        );
        // Should not panic
    }

    #[test]
    fn test_listbox_draw_clipped() {
        let list = ListBox::new(Rect::new(0, 0, 20, 5)).with_items(sample_items());
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 5));
        // Draw with clip that only covers half the list
        list.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 20, 2),
        );
        // Should not panic
    }

    #[test]
    fn test_listbox_state() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10));

        // Initial state should have SF_VISIBLE
        assert_ne!(list.state() & SF_VISIBLE, 0);
        assert_eq!(list.state() & SF_FOCUSED, 0);

        // Set focused
        list.set_state(list.state() | SF_FOCUSED);
        assert_ne!(list.state() & SF_FOCUSED, 0);
    }

    #[test]
    fn test_listbox_bounds() {
        let mut list = ListBox::new(Rect::new(5, 3, 20, 8));
        assert_eq!(list.bounds(), Rect::new(5, 3, 20, 8));

        list.set_bounds(Rect::new(10, 10, 30, 12));
        assert_eq!(list.bounds(), Rect::new(10, 10, 30, 12));
    }

    #[test]
    fn test_listbox_ignores_non_navigation_keys() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(sample_items());

        let key = crossterm::event::KeyEvent::new(KeyCode::Char('a'), KeyModifiers::empty());
        let mut event = Event::key(key);
        list.handle_event(&mut event);

        assert!(!event.is_cleared());
        assert_eq!(list.selected(), 0);
    }

    #[test]
    fn test_listbox_cleared_event_not_processed() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10));

        let mut event = Event::default();
        event.clear();

        list.handle_event(&mut event);
        // Should not panic
    }

    #[test]
    fn test_listbox_clamp_scroll_on_resize() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 3))
            .with_items(sample_items())
            .with_selected(6);

        // With 3 visible lines and 7 items, selected=6 => scroll should be 4 (6-2)
        // max_scroll = 7 - 3 = 4
        assert_eq!(list.scroll, 4);

        // Resize to show 10 lines — scroll should be clamped back
        list.set_bounds(Rect::new(0, 0, 20, 10));
        assert_eq!(list.scroll, 0); // visible lines (10) >= items (7), so scroll=0
    }

    #[test]
    fn test_listbox_handle_drop() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(sample_items());

        // Drop a string onto the list
        let payload: Box<dyn Any> = Box::new("Dropped Item".to_string());
        let handled = list.handle_drop(payload);

        assert!(handled);
        assert_eq!(list.items().len(), 8);
        assert_eq!(list.items()[7], "Dropped Item");
    }

    #[test]
    fn test_listbox_handle_drop_wrong_type() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 10)).with_items(sample_items());

        // Drop a non-string type
        let payload: Box<dyn Any> = Box::new(42i32);
        let handled = list.handle_drop(payload);

        assert!(!handled);
        assert_eq!(list.items().len(), 7); // unchanged
    }

    #[test]
    fn test_listbox_push_item() {
        let mut list = ListBox::new(Rect::new(0, 0, 20, 3)).with_items(sample_items());

        list.push_item("New Item".to_string());
        assert_eq!(list.items().len(), 8);
        assert_eq!(list.items()[7], "New Item");
    }

    fn overflowing_list(height: u16) -> ListBox {
        let items: Vec<String> = (0..15).map(|i| format!("Item {i:02}")).collect();
        ListBox::new(Rect::new(0, 0, 10, height)).with_items(items)
    }

    fn mouse_down(col: u16, row: u16) -> Event {
        Event::mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        })
    }

    fn mouse_drag(col: u16, row: u16) -> Event {
        Event::mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        })
    }

    fn mouse_up(col: u16, row: u16) -> Event {
        Event::mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        })
    }

    fn mouse_moved(col: u16, row: u16) -> Event {
        Event::mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        })
    }

    #[test]
    fn test_listbox_scrollbar_down_arrow_steps_scroll() {
        let mut list = overflowing_list(5);
        list.set_selected(4);
        assert_eq!(list.scroll(), 0);

        // Down arrow is the last row of the bar in the last column.
        let mut event = mouse_down(9, 4);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        // The shared bar moves the scroll window; the selection is still visible.
        assert_eq!(list.scroll(), 1);
        assert_eq!(list.selected(), 4);
    }

    #[test]
    fn test_listbox_scrollbar_track_click_pages() {
        let mut list = overflowing_list(5);

        // Row 2 is the track below the thumb at scroll 0 -> one page down.
        let mut event = mouse_down(9, 2);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.scroll(), 5);
    }

    #[test]
    fn test_listbox_click_outside_scrollbar_selects_item() {
        let mut list = overflowing_list(5);
        list.set_selected(0);

        let mut event = mouse_down(3, 2);
        list.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(list.selected(), 2);
    }

    #[test]
    fn test_listbox_scrollbar_hover_changes_state() {
        let mut list = overflowing_list(5);
        list.set_state(list.state() | SF_FOCUSED);
        list.base.mark_clean();

        // Row 1 holds the thumb at scroll 0.
        let mut hover = mouse_moved(9, 1);
        list.handle_event(&mut hover);
        assert!(list.base.is_dirty(), "hover must request a repaint");

        let mut hovered_buf = Buffer::empty(Rect::new(0, 0, 10, 5));
        list.draw(
            &mut crate::canvas::CellCanvas::new(&mut hovered_buf),
            Rect::new(0, 0, 10, 5),
        );
        let hovered_style = hovered_buf[(9, 1)].style();

        let mut away = mouse_moved(0, 0);
        list.handle_event(&mut away);

        let mut idle_buf = Buffer::empty(Rect::new(0, 0, 10, 5));
        list.draw(
            &mut crate::canvas::CellCanvas::new(&mut idle_buf),
            Rect::new(0, 0, 10, 5),
        );
        let idle_style = idle_buf[(9, 1)].style();

        assert_ne!(
            hovered_style, idle_style,
            "hovering the bar must change its rendered style"
        );
    }

    #[test]
    fn test_listbox_scrollbar_hidden_in_one_column_list() {
        let items: Vec<String> = (0..5).map(|i| format!("Item {i}")).collect();
        let mut list = ListBox::new(Rect::new(0, 0, 1, 2)).with_items(items);

        // Even though the items overflow, the only column is content, not a bar.
        assert!(!list.needs_scrollbar());

        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 2));
        list.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 1, 2),
        );

        let mut hover = mouse_moved(0, 0);
        list.handle_event(&mut hover);
    }

    #[test]
    fn test_listbox_scrollbar_thumb_drag_scrolls() {
        let mut list = overflowing_list(5); // Thumb sits at row 1 at scroll 0.

        let mut press = mouse_down(9, 1);
        list.handle_event(&mut press);

        // Drag down two rows (row 1 -> row 3).
        let mut drag = mouse_drag(9, 3);
        list.handle_event(&mut drag);

        assert!(drag.is_cleared());
        assert!(list.scroll() > 0, "dragging the thumb must move the window");
    }

    #[test]
    fn test_listbox_scrollbar_thumb_drag_captures_outside() {
        let mut list = overflowing_list(5); // Thumb sits at row 1 at scroll 0.

        let mut press = mouse_down(9, 1);
        list.handle_event(&mut press);
        assert!(
            list.scrollbar.is_dragging(),
            "a thumb press must start a drag"
        );
        assert_ne!(
            list.state() & SF_DRAGGING,
            0,
            "a thumb press must capture the pointer"
        );

        // Drag far below the list bounds; the bar must keep receiving events.
        let mut drag = mouse_drag(9, 12);
        list.handle_event(&mut drag);

        assert_ne!(
            list.state() & SF_DRAGGING,
            0,
            "an outside drag must keep the capture"
        );
        assert_eq!(
            list.scroll(),
            list.items().len() - 5,
            "an outside drag must reach the end of the list"
        );

        let scroll_after_drag = list.scroll();
        let mut up = mouse_up(9, 12);
        list.handle_event(&mut up);

        assert_eq!(
            list.scroll(),
            scroll_after_drag,
            "the release must not move the window"
        );
        assert_eq!(
            list.state() & SF_DRAGGING,
            0,
            "the release must clear the drag state"
        );
        assert!(up.is_cleared(), "the captured release must be consumed");
        assert!(
            !list.scrollbar.is_dragging(),
            "the thumb drag must end on release"
        );
    }

    #[test]
    fn test_listbox_focus_sets_scrollbar_active() {
        let mut list = overflowing_list(5);
        assert!(!list.scrollbar.is_active());

        list.set_state(list.state() | SF_FOCUSED);
        assert!(list.scrollbar.is_active());

        list.set_state(list.state() & !SF_FOCUSED);
        assert!(!list.scrollbar.is_active());
    }

    #[test]
    fn test_listbox_embedded_scrollbar_active_when_window_focuses() {
        crate::theme::set(crate::theme::Theme::turbo_vision());
        let mut win = crate::window::Window::new(Rect::new(0, 0, 30, 12), "Test");
        let interior = win.frame().interior_area();
        let id = win.add(Box::new(overflowing_list(interior.height)));

        win.set_state(win.state() | SF_FOCUSED);
        let list = win
            .interior()
            .child_by_id(id)
            .unwrap()
            .as_any()
            .downcast_ref::<ListBox>()
            .unwrap();
        assert!(
            list.scrollbar.is_active(),
            "embedded scrollbar must be active while the window is focused"
        );

        win.set_state(win.state() & !SF_FOCUSED);
        let list = win
            .interior()
            .child_by_id(id)
            .unwrap()
            .as_any()
            .downcast_ref::<ListBox>()
            .unwrap();
        assert!(
            !list.scrollbar.is_active(),
            "embedded scrollbar must be inactive after the window loses focus"
        );
    }

    #[test]
    fn test_listbox_resize_resyncs_scrollbar_bounds() {
        let mut list = overflowing_list(5);

        list.set_bounds(Rect::new(5, 2, 20, 8));

        // Rightmost column, full height of the new bounds.
        assert_eq!(list.scrollbar.bounds(), Rect::new(24, 2, 1, 8));
    }
}
