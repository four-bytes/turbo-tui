//! Container — Container view with Z-order and three-phase event dispatch.
//!
//! `Container` is the core container for turbo-tui. It manages child views with:
//! - Relative coordinate system (children added with coords relative to container)
//! - Z-order (Vec index 0 = back, last = front)
//! - Three-phase keyboard/command dispatch (`PreProcess` → `Focused` → `PostProcess`)
//! - Reverse Z-order mouse hit-testing with mouse capture
//! - Position delta propagation on `set_bounds()`
//! - Intersection clipping on `draw()`

mod dispatch;
mod draw;

use crate::canvas::Canvas;
use crate::core::{Position, Rect};
use crate::cursor::CursorShape;
#[allow(unused_imports)]
use crate::view::{
    Event, EventKind, GrowMode, OwnerType, View, ViewBase, ViewId, OF_POST_PROCESS, OF_PRE_PROCESS,
    OF_SELECTABLE, SF_DRAGGING, SF_RESIZING, SF_VISIBLE,
};
use std::any::Any;
use std::cmp::Ordering;
use std::collections::HashMap;

/// Container view that manages child views with Z-order and three-phase event dispatch.
///
/// Children are added with **relative** coordinates (relative to this container's
/// top-left corner). `add()` converts them to absolute before inserting.
///
/// # Z-order
///
/// Children are stored in a `Vec`. Index 0 is the back (drawn first), the last
/// index is the front (drawn last, hit-tested first for mouse events).
///
/// # Event dispatch
///
/// - **Key/Command:** Three-phase: `PreProcess` → `Focused` → `PostProcess`
/// - **Mouse:** Reverse Z-order hit-test; Drag/Up captured by focused child if
///   it has `SF_DRAGGING` or `SF_RESIZING` set.
/// - **Broadcast/Resize:** All children.
pub struct Container {
    base: ViewBase,
    children: Vec<Box<dyn View>>,
    /// Per-child layout anchors, keyed by [`ViewId`].
    ///
    /// The anchor keeps the rectangle a child had at a known container size so
    /// per-edge [`GrowMode`] flags can be re-applied from it instead of from the
    /// current (possibly clamped) rectangle. See [`ChildLayout`].
    layout: HashMap<ViewId, ChildLayout>,
    /// Index of the currently focused child, if any.
    focused: Option<usize>,
}

impl Container {
    /// Create a new empty container with the given bounds.
    ///
    /// The container starts with no children and no focus.
    #[must_use]
    pub fn new(bounds: Rect) -> Self {
        let mut base = ViewBase::new(bounds);
        // A nested container stretches with its parent by default.
        base.set_grow_mode(GrowMode::GROW_HI_X | GrowMode::GROW_HI_Y);
        Self {
            base,
            children: Vec::new(),
            layout: HashMap::new(),
            focused: None,
        }
    }

    /// Add a child view to this container.
    ///
    /// **CRITICAL:** `child.bounds()` must be in **relative** coordinates
    /// (relative to this container's top-left corner). This method converts them
    /// to absolute by adding `(container.x, container.y)`.
    ///
    /// Returns the child's [`ViewId`] for later lookup.
    pub fn add(&mut self, mut child: Box<dyn View>) -> ViewId {
        let id = child.id();
        let gb = self.base.bounds();
        let cb = child.bounds();
        let abs = Rect::new(gb.x + cb.x, gb.y + cb.y, cb.width, cb.height);
        child.set_bounds(abs);
        self.layout.insert(
            id,
            ChildLayout {
                rel: Rect::new(cb.x, cb.y, cb.width, cb.height),
                size: (gb.width, gb.height),
                last: abs,
            },
        );
        let can_focus = child.can_focus();
        self.children.push(child);

        // Auto-focus the first focusable child
        if self.focused.is_none() && can_focus {
            let index = self.children.len() - 1;
            self.focused = Some(index);
            // A focusable child added to an already-focused container must
            // also carry the focus bit, otherwise it would render inactive
            // even though it is the container's focused child.
            if self.base.state() & crate::view::SF_FOCUSED != 0 {
                let st = self.children[index].state();
                self.children[index].set_state(st | crate::view::SF_FOCUSED);
                self.children[index].on_focus();
            }
        }

        self.base.mark_dirty();
        id
    }

    /// Remove the child at `index` and return it.
    ///
    /// Adjusts the `focused` index if necessary:
    /// - If the removed child was focused, focus is cleared.
    /// - If a child after the removed one was focused, the index is decremented.
    pub fn remove(&mut self, index: usize) -> Option<Box<dyn View>> {
        if index >= self.children.len() {
            return None;
        }
        let removed = self.children.remove(index);
        // Adjust focused index
        self.layout.remove(&removed.id());
        match self.focused {
            Some(f) if f == index => self.focused = None,
            Some(f) if f > index => self.focused = Some(f - 1),
            _ => {}
        }
        self.base.mark_dirty();
        Some(removed)
    }

    /// Remove a child by its [`ViewId`].
    ///
    /// Returns the removed child, or `None` if not found.
    pub fn remove_by_id(&mut self, id: ViewId) -> Option<Box<dyn View>> {
        let index = self.children.iter().position(|c| c.id() == id)?;
        self.remove(index)
    }

    /// Return the number of children.
    #[must_use]
    pub fn child_count(&self) -> usize {
        self.children.len()
    }

    /// Return an immutable reference to the child at `index`.
    #[must_use]
    pub fn child_at(&self, index: usize) -> Option<&dyn View> {
        self.children.get(index).map(AsRef::as_ref)
    }

    /// Return a mutable reference to the child at `index`.
    pub fn child_at_mut(&mut self, index: usize) -> Option<&mut dyn View> {
        // SAFETY: We dereference through Box<dyn View> which is 'static-bounded.
        // Using a raw pointer here to break the lifetime chain is unnecessary;
        // instead we use DerefMut directly.
        if index < self.children.len() {
            Some(&mut *self.children[index])
        } else {
            None
        }
    }

    /// Find a child by [`ViewId`] and return an immutable reference.
    #[must_use]
    pub fn child_by_id(&self, id: ViewId) -> Option<&dyn View> {
        self.children
            .iter()
            .find(|c| c.id() == id)
            .map(AsRef::as_ref)
    }

    /// Find a child by [`ViewId`] and return a mutable reference.
    pub fn child_by_id_mut(&mut self, id: ViewId) -> Option<&mut dyn View> {
        for i in 0..self.children.len() {
            if self.children[i].id() == id {
                return Some(&mut *self.children[i]);
            }
        }
        None
    }

    /// Return a slice of all children.
    #[must_use]
    pub fn children(&self) -> &[Box<dyn View>] {
        &self.children
    }

    /// Hit-test in reverse Z-order (front to back).
    ///
    /// Returns the index of the topmost visible child whose bounds contain
    /// the point `(col, row)`, or `None`.
    #[must_use]
    pub fn child_at_point(&self, col: u16, row: u16) -> Option<usize> {
        for i in (0..self.children.len()).rev() {
            let child = &self.children[i];
            let b = child.bounds();
            if child.state() & SF_VISIBLE != 0
                && col >= b.x
                && col < b.x + b.width
                && row >= b.y
                && row < b.y + b.height
            {
                return Some(i);
            }
        }
        None
    }

    /// Move the child at `index` to the front (last position in the Vec).
    ///
    /// If the moved child was focused, the focused index is updated.
    pub fn bring_to_front(&mut self, index: usize) {
        if index >= self.children.len() {
            return;
        }
        let last = self.children.len() - 1;
        if index == last {
            return;
        }
        // Rotate the slice so index moves to the end
        self.children[index..].rotate_left(1);
        // Adjust focused index
        if let Some(f) = self.focused {
            match f.cmp(&index) {
                Ordering::Equal => self.focused = Some(last),
                Ordering::Greater => self.focused = Some(f - 1),
                Ordering::Less => {}
            }
        }
        self.base.mark_dirty();
    }

    /// Move the child at `index` to the back (position 0 in the Vec).
    ///
    /// If the moved child was focused, the focused index is updated.
    pub fn send_to_back(&mut self, index: usize) {
        if index == 0 || index >= self.children.len() {
            return;
        }
        self.children[..=index].rotate_right(1);
        // Adjust focused index
        if let Some(f) = self.focused {
            match f.cmp(&index) {
                Ordering::Equal => self.focused = Some(0),
                Ordering::Less => self.focused = Some(f + 1),
                Ordering::Greater => {}
            }
        }
        self.base.mark_dirty();
    }

    /// Set focus to the child at `index`.
    ///
    /// Clears `SF_FOCUSED` on the previously focused child and sets it on
    /// the new one. Calls `on_blur()` on the old child and `on_focus()` on
    /// the new child. If `index` is out of bounds the call is a no-op.
    pub fn set_focus_to(&mut self, index: usize) {
        if index >= self.children.len() {
            return;
        }
        // Unfocus old
        if let Some(old) = self.focused {
            if old < self.children.len() {
                let st = self.children[old].state();
                self.children[old].set_state(st & !crate::view::SF_FOCUSED);
                self.children[old].on_blur();
            }
        }
        // Focus new
        let st = self.children[index].state();
        self.children[index].set_state(st | crate::view::SF_FOCUSED);
        self.children[index].on_focus();
        self.focused = Some(index);
    }

    /// Focus the child with the given [`ViewId`].
    ///
    /// No-op if the ID is not found.
    pub fn focus_by_id(&mut self, id: ViewId) {
        if let Some(index) = self.children.iter().position(|c| c.id() == id) {
            self.set_focus_to(index);
        }
    }

    /// Cycle focus forward to the next focusable child.
    ///
    /// A child is focusable if it has `OF_SELECTABLE` set and `can_focus()` returns `true`.
    /// Wraps around if necessary. No-op if no focusable children exist.
    pub fn focus_next(&mut self) {
        let n = self.children.len();
        if n == 0 {
            return;
        }
        let start = self.focused.map_or(0, |f| (f + 1) % n);
        for offset in 0..n {
            let i = (start + offset) % n;
            if self.children[i].options() & OF_SELECTABLE != 0 && self.children[i].can_focus() {
                self.set_focus_to(i);
                return;
            }
        }
    }

    /// Cycle focus backward to the previous focusable child.
    ///
    /// Wraps around if necessary. No-op if no focusable children exist.
    pub fn focus_prev(&mut self) {
        let n = self.children.len();
        if n == 0 {
            return;
        }
        let start = self.focused.map_or(n - 1, |f| (f + n - 1) % n);
        for offset in 0..n {
            let i = (start + n - offset) % n;
            if self.children[i].options() & OF_SELECTABLE != 0 && self.children[i].can_focus() {
                self.set_focus_to(i);
                return;
            }
        }
    }

    /// Return the index of the currently focused child, if any.
    #[must_use]
    pub fn focused_index(&self) -> Option<usize> {
        self.focused
    }

    /// Return the cursor position from the focused child, if any.
    ///
    /// Delegates to the focused child's `View::cursor_position()`.
    /// Returns `None` if there is no focused child or the focused child
    /// returns `None`.
    #[must_use]
    pub fn cursor_position(&self) -> Option<Position> {
        let idx = self.focused?;
        self.children.get(idx)?.cursor_position()
    }

    /// Return the cursor shape requested by the focused child, if any.
    ///
    /// Delegates to the focused child's `View::cursor_shape()`; `None` means
    /// the application should use the theme's cursor shape.
    #[must_use]
    pub fn cursor_shape(&self) -> Option<CursorShape> {
        let idx = self.focused?;
        self.children.get(idx)?.cursor_shape()
    }
}

// ============================================================================
// Layout helpers — grow mode application on resize
// ============================================================================

/// Clamp a signed layout value to a valid, non-negative `u16` coordinate.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn clamp_u16(value: i32) -> u16 {
    value.clamp(0, i32::from(u16::MAX)) as u16
}

/// Layout anchor of one child, used by [`Container::set_bounds`].
///
/// Per-edge [`GrowMode`] flags are applied to the anchor rectangle and the
/// container size the anchor was taken at, not incrementally to the child's
/// current rectangle. Incremental growth loses the child's intended size when
/// the container shrinks past it: the size clamps to zero, and the next grow
/// adds the full delta again, so the child ends up larger than its container.
/// A chart inside a window interior then lays out for a bigger area than the
/// visible one and its content is clipped at the window edge (#93).
#[derive(Debug, Clone, Copy)]
struct ChildLayout {
    /// Child rectangle relative to the container origin when the anchor was taken.
    rel: Rect,
    /// Container `(width, height)` the anchor was taken at.
    size: (u16, u16),
    /// Absolute rectangle last written to the child, to detect external moves.
    last: Rect,
}

/// Rectangle of `rect` relative to `container`'s origin.
fn relative_to(rect: Rect, container: Rect) -> Rect {
    Rect::new(
        rect.x.saturating_sub(container.x),
        rect.y.saturating_sub(container.y),
        rect.width,
        rect.height,
    )
}

/// Applies per-edge grow flags to an anchor rectangle for a container that
/// changed from `base` to `new` size.
///
/// The result is the child rectangle **relative** to the container origin, so
/// translating the container moves every child without touching its anchor.
///
/// The low-edge and high-edge flags of an axis are applied independently: a low
/// flag moves the origin and shrinks the size, a high flag grows the size. A
/// child with both flags per axis (e.g. [`GrowMode::GROW_ALL`]) therefore keeps
/// its size and translates with the resize (Turbo Vision `gfGrowAll`); content
/// views that should fill use
/// [`GrowMode::GROW_HI_X`]`|`[`GrowMode::GROW_HI_Y`].
fn grow_child_bounds(anchor: Rect, base: (u16, u16), new: (u16, u16), mode: GrowMode) -> Rect {
    let mut x = i32::from(anchor.x);
    let mut y = i32::from(anchor.y);
    let mut w = i32::from(anchor.width);
    let mut h = i32::from(anchor.height);
    let dw = i32::from(new.0) - i32::from(base.0);
    let dh = i32::from(new.1) - i32::from(base.1);

    if mode.contains(GrowMode::GROW_LO_X) {
        x += dw;
        w -= dw;
    }
    if mode.contains(GrowMode::GROW_HI_X) {
        w += dw;
    }

    if mode.contains(GrowMode::GROW_LO_Y) {
        y += dh;
        h -= dh;
    }
    if mode.contains(GrowMode::GROW_HI_Y) {
        h += dh;
    }

    Rect::new(clamp_u16(x), clamp_u16(y), clamp_u16(w), clamp_u16(h))
}

/// Clamp an `i64` rectangle coordinate into the `u16` range before narrowing.
///
/// The proportional math in [`relative_child_bounds`] multiplies two u16-sized
/// values, so the quotient can exceed `i32::MAX` even though the result is a
/// valid rectangle coordinate. Clamping in `i64` first prevents a wrapping cast
/// from collapsing the rectangle.
fn clamp_u16_from_i64(value: i64) -> u16 {
    u16::try_from(value.max(0)).unwrap_or(u16::MAX)
}

/// Map a child rectangle proportionally from the old to the new container rect.
///
/// Returns `None` when the old container has no extent, in which case the
/// caller falls back to the per-edge grow path.
fn relative_child_bounds(child: Rect, old: Rect, new: Rect) -> Option<Rect> {
    if old.width == 0 || old.height == 0 {
        return None;
    }

    let old_w = i64::from(old.width);
    let old_h = i64::from(old.height);
    let new_w = i64::from(new.width);
    let new_h = i64::from(new.height);

    let rel_x = i64::from(child.x) - i64::from(old.x);
    let rel_y = i64::from(child.y) - i64::from(old.y);

    // The multiplications run in `i64`; the quotient is clamped before it is
    // narrowed, because it may exceed `i32::MAX` for large u16 rectangles.
    Some(Rect::new(
        clamp_u16_from_i64(i64::from(new.x) + rel_x * new_w / old_w),
        clamp_u16_from_i64(i64::from(new.y) + rel_y * new_h / old_h),
        clamp_u16_from_i64(i64::from(child.width) * new_w / old_w),
        clamp_u16_from_i64(i64::from(child.height) * new_h / old_h),
    ))
}

// ============================================================================
// View trait implementation
// ============================================================================

impl View for Container {
    fn id(&self) -> ViewId {
        self.base.id()
    }

    fn bounds(&self) -> Rect {
        self.base.bounds()
    }

    /// Set the bounds of this container and reflow all children.
    ///
    /// Every child is translated by the origin delta. Size changes are applied
    /// according to each child's [`GrowMode`]: per-edge flags stretch or anchor
    /// the view, [`GrowMode::GROW_REL`] maps it proportionally to the new
    /// container rectangle. Growth is computed from the child's [`ChildLayout`]
    /// anchor, so shrinking a container below a child's extent and growing it
    /// back restores the child exactly instead of overshooting. A child that was
    /// moved or resized from outside becomes its own new anchor. A child is only
    /// updated when its rectangle actually changes.
    fn set_bounds(&mut self, bounds: Rect) {
        let old = self.base.bounds();
        self.base.set_bounds(bounds);

        if old == bounds {
            return;
        }

        let old_size = (old.width, old.height);
        let new_size = (bounds.width, bounds.height);
        let layouts = &mut self.layout;

        for child in &mut self.children {
            let cb = child.bounds();
            let entry = layouts.entry(child.id()).or_insert(ChildLayout {
                rel: relative_to(cb, old),
                size: old_size,
                last: cb,
            });
            // A child changed outside the layout (e.g. `set_bounds` on the view
            // itself) defines a new anchor; its current rectangle is the intent.
            if cb != entry.last {
                entry.rel = relative_to(cb, old);
                entry.size = old_size;
            }

            let mode = child.grow_mode();
            // Proportional children map from their current rectangle; a
            // container with no old extent falls back to per-edge growth.
            let mapped = if mode.contains(GrowMode::GROW_REL) {
                relative_child_bounds(cb, old, bounds)
            } else {
                None
            };
            let new_rect = if let Some(mapped) = mapped {
                entry.rel = relative_to(mapped, bounds);
                entry.size = new_size;
                mapped
            } else {
                let rel = grow_child_bounds(entry.rel, entry.size, new_size, mode);
                Rect::new(
                    bounds.x.saturating_add(rel.x),
                    bounds.y.saturating_add(rel.y),
                    rel.width,
                    rel.height,
                )
            };

            entry.last = new_rect;
            if new_rect != cb {
                child.set_bounds(new_rect);
            }
        }
    }

    fn draw(&self, canvas: &mut dyn Canvas, clip: Rect) {
        self.draw_children(canvas, clip);
    }

    fn handle_event(&mut self, event: &mut Event) {
        self.dispatch_event(event);
    }

    /// Containers can always receive focus.
    fn can_focus(&self) -> bool {
        true
    }

    fn state(&self) -> u16 {
        self.base.state()
    }

    fn set_state(&mut self, state: u16) {
        self.base.set_state(state);
        // Forward the focus bit to the currently focused child without
        // changing which child is focused. Only a real transition toggles
        // the child's bit and fires the lifecycle hook, so repeated
        // `set_state` calls stay idempotent.
        let focused = state & crate::view::SF_FOCUSED != 0;
        if let Some(index) = self.focused {
            if index < self.children.len() {
                let child_state = self.children[index].state();
                let child_focused = child_state & crate::view::SF_FOCUSED != 0;
                if child_focused != focused {
                    if focused {
                        self.children[index].set_state(child_state | crate::view::SF_FOCUSED);
                        self.children[index].on_focus();
                    } else {
                        self.children[index].set_state(child_state & !crate::view::SF_FOCUSED);
                        self.children[index].on_blur();
                    }
                }
            }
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

    fn owner_type(&self) -> OwnerType {
        self.base.owner_type()
    }

    fn set_owner_type(&mut self, owner_type: OwnerType) {
        self.base.set_owner_type(owner_type);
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
    use crate::command::{CM_CLOSE, CM_OK};
    use crate::core::Rect;
    use crate::view::{
        Event, EventKind, GrowMode, View, ViewBase, ViewId, OF_POST_PROCESS, OF_PRE_PROCESS,
        OF_SELECTABLE, SF_DRAGGING, SF_FOCUSED, SF_VISIBLE,
    };
    use crossterm::event::{
        KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    };
    use std::cell::RefCell;

    // -----------------------------------------------------------------------
    // TestView helper
    // -----------------------------------------------------------------------

    /// Minimal view for testing: records event names and supports option flags.
    struct TestView {
        base: ViewBase,
        events_received: RefCell<Vec<String>>,
    }

    impl TestView {
        fn new(bounds: Rect) -> Self {
            Self {
                base: ViewBase::new(bounds),
                events_received: RefCell::new(Vec::new()),
            }
        }

        fn with_options(bounds: Rect, options: u16) -> Self {
            Self {
                base: ViewBase::with_options(bounds, options),
                events_received: RefCell::new(Vec::new()),
            }
        }

        fn with_grow_mode(bounds: Rect, mode: GrowMode) -> Self {
            let mut base = ViewBase::new(bounds);
            base.set_grow_mode(mode);
            Self {
                base,
                events_received: RefCell::new(Vec::new()),
            }
        }

        fn events(&self) -> Vec<String> {
            self.events_received.borrow().clone()
        }
    }

    impl View for TestView {
        fn id(&self) -> ViewId {
            self.base.id()
        }

        fn bounds(&self) -> Rect {
            self.base.bounds()
        }

        fn set_bounds(&mut self, bounds: Rect) {
            self.base.set_bounds(bounds);
        }

        fn draw(&self, _canvas: &mut dyn Canvas, _clip: Rect) {}

        fn handle_event(&mut self, event: &mut Event) {
            let name = match &event.kind {
                EventKind::Key(_) => "key",
                EventKind::Mouse(_) => "mouse",
                EventKind::Command(_) => "command",
                EventKind::Broadcast(_) => "broadcast",
                EventKind::Resize(_, _) => "resize",
                EventKind::LinkHover(_) => "link-hover",
                EventKind::LinkActivate(_) => "link-activate",
                EventKind::Data(_) => "data",
                EventKind::None => "none",
            };
            self.events_received.borrow_mut().push(name.to_owned());
            event.clear();
        }

        fn can_focus(&self) -> bool {
            self.base.options() & OF_SELECTABLE != 0
        }

        fn state(&self) -> u16 {
            self.base.state()
        }

        fn set_state(&mut self, state: u16) {
            self.base.set_state(state);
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
    }

    // -----------------------------------------------------------------------
    // Helper to build a simple key event
    // -----------------------------------------------------------------------
    fn key_event(code: KeyCode) -> Event {
        Event::key(KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        })
    }

    fn mouse_event_at(col: u16, row: u16, kind: MouseEventKind) -> Event {
        Event::mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    // -----------------------------------------------------------------------
    // Tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_container_add_converts_relative_to_absolute() {
        // Container at (10, 20), child at relative (5, 3) → absolute (15, 23)
        let mut group = Container::new(Rect::new(10, 20, 80, 40));
        let child = Box::new(TestView::new(Rect::new(5, 3, 10, 2)));
        let id = group.add(child);

        let stored = group.child_by_id(id).expect("child not found");
        assert_eq!(stored.bounds(), Rect::new(15, 23, 10, 2));
    }

    #[test]
    fn test_container_set_bounds_propagates_delta() {
        // Container at (0, 0), child at absolute (5, 3).
        // Move container to (10, 20) → child must move to (15, 23).
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        let child = Box::new(TestView::new(Rect::new(5, 3, 10, 2)));
        let id = group.add(child);

        // After add, child should be at absolute (5, 3) (group.x=0, group.y=0)
        assert_eq!(
            group.child_by_id(id).unwrap().bounds(),
            Rect::new(5, 3, 10, 2)
        );

        // Move container
        group.set_bounds(Rect::new(10, 20, 80, 40));
        assert_eq!(
            group.child_by_id(id).unwrap().bounds(),
            Rect::new(15, 23, 10, 2)
        );
    }

    #[test]
    fn test_container_set_bounds_no_delta_no_move() {
        // Resize only (no position change) must not shift children.
        let mut group = Container::new(Rect::new(5, 5, 40, 20));
        let child = Box::new(TestView::new(Rect::new(2, 2, 8, 3)));
        let id = group.add(child);
        let before = group.child_by_id(id).unwrap().bounds();

        group.set_bounds(Rect::new(5, 5, 60, 30)); // resize only
        assert_eq!(group.child_by_id(id).unwrap().bounds(), before);
    }

    #[test]
    fn test_container_set_bounds_grow_hi_stretches() {
        // GROW_HI_X | GROW_HI_Y: child keeps its origin and absorbs the deltas.
        let mut group = Container::new(Rect::new(0, 0, 40, 20));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(2, 2, 10, 4),
            GrowMode::GROW_HI_X | GrowMode::GROW_HI_Y,
        )));
        let before = group.child_by_id(id).unwrap().bounds();

        group.set_bounds(Rect::new(0, 0, 60, 30));

        let after = group.child_by_id(id).unwrap().bounds();
        assert_eq!(after.x, before.x);
        assert_eq!(after.y, before.y);
        assert_eq!(after.width, before.width + 20);
        assert_eq!(after.height, before.height + 10);
    }

    #[test]
    fn test_container_regrow_after_undersized_shrink_restores_child() {
        // A chart-like child that fills its container: shrinking the container
        // below the child's height clamps the child to zero. Growing back must
        // restore the original size instead of adding the full delta again (#93).
        let mut group = Container::new(Rect::new(0, 0, 50, 14));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(1, 4, 49, 6),
            GrowMode::GROW_HI_X | GrowMode::GROW_HI_Y,
        )));
        let before = group.child_by_id(id).unwrap().bounds();

        group.set_bounds(Rect::new(0, 0, 50, 6));
        let clamped = group.child_by_id(id).unwrap().bounds();
        assert_eq!(clamped.height, 0, "the child must clamp at the container");

        group.set_bounds(Rect::new(0, 0, 50, 14));
        assert_eq!(
            group.child_by_id(id).unwrap().bounds(),
            before,
            "regrowing must restore the anchored rectangle, not overshoot"
        );
    }

    #[test]
    fn test_container_shrink_to_zero_regrow_is_exact_both_axes() {
        let mut group = Container::new(Rect::new(0, 0, 50, 14));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(1, 4, 49, 6),
            GrowMode::GROW_HI_X | GrowMode::GROW_HI_Y,
        )));
        let before = group.child_by_id(id).unwrap().bounds();

        group.set_bounds(Rect::new(0, 0, 0, 0));
        group.set_bounds(Rect::new(0, 0, 50, 14));

        assert_eq!(group.child_by_id(id).unwrap().bounds(), before);
    }

    #[test]
    fn test_container_regrow_keeps_bottom_pinned_child() {
        // A bottom-pinned, fixed-height child (the demo sparkline) must return
        // to its slot after the container is squeezed and restored.
        let mut group = Container::new(Rect::new(0, 0, 50, 14));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(1, 10, 49, 4),
            GrowMode::GROW_HI_X | GrowMode::GROW_LO_Y | GrowMode::GROW_HI_Y,
        )));
        let before = group.child_by_id(id).unwrap().bounds();

        group.set_bounds(Rect::new(0, 0, 50, 3));
        group.set_bounds(Rect::new(0, 0, 50, 14));

        assert_eq!(group.child_by_id(id).unwrap().bounds(), before);
    }

    #[test]
    fn test_container_external_child_bounds_become_new_anchor() {
        // A view resized from outside the container is the new intent: the next
        // container resize applies its deltas to that rectangle.
        let mut group = Container::new(Rect::new(0, 0, 40, 20));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(2, 2, 10, 4),
            GrowMode::GROW_HI_X | GrowMode::GROW_HI_Y,
        )));
        group
            .child_by_id_mut(id)
            .unwrap()
            .set_bounds(Rect::new(2, 2, 20, 4));

        group.set_bounds(Rect::new(0, 0, 60, 20));

        let after = group.child_by_id(id).unwrap().bounds();
        assert_eq!(after.width, 40, "growth must start from the new width");
        assert_eq!(after.height, 4);
    }

    #[test]
    fn test_container_set_bounds_grow_all_translates_without_resize() {
        // GROW_ALL moves both edges per axis: the size is preserved and the
        // child translates with the container's size delta (gfGrowAll).
        let mut group = Container::new(Rect::new(0, 0, 40, 20));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(2, 2, 10, 4),
            GrowMode::GROW_ALL,
        )));
        let before = group.child_by_id(id).unwrap().bounds();

        group.set_bounds(Rect::new(0, 0, 60, 30));

        let after = group.child_by_id(id).unwrap().bounds();
        assert_eq!(after.x, before.x + 20);
        assert_eq!(after.y, before.y + 10);
        assert_eq!(after.width, before.width);
        assert_eq!(after.height, before.height);
    }

    #[test]
    fn test_container_set_bounds_none_keeps_size_follows_move() {
        // GROW_NONE: child keeps its size but follows the container origin.
        let mut group = Container::new(Rect::new(0, 0, 40, 20));
        let id = group.add(Box::new(TestView::new(Rect::new(5, 3, 10, 2))));

        group.set_bounds(Rect::new(7, 9, 40, 20));

        assert_eq!(
            group.child_by_id(id).unwrap().bounds(),
            Rect::new(12, 12, 10, 2)
        );
    }

    #[test]
    fn test_container_set_bounds_grow_lo_x_anchors_right_edge() {
        // GROW_LO_X: the right edge stays put while the left edge follows.
        let mut group = Container::new(Rect::new(0, 0, 40, 20));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(10, 2, 20, 4),
            GrowMode::GROW_LO_X,
        )));
        let before = group.child_by_id(id).unwrap().bounds();

        group.set_bounds(Rect::new(0, 0, 50, 20));

        let after = group.child_by_id(id).unwrap().bounds();
        assert_eq!(after.x + after.width, before.x + before.width);
        assert_eq!(after.x, before.x + 10);
        assert_eq!(after.width, before.width - 10);
    }

    #[test]
    fn test_container_set_bounds_grow_rel_scales_proportionally() {
        // GROW_REL: halving the container halves position and size.
        let mut group = Container::new(Rect::new(0, 0, 40, 20));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(10, 5, 20, 10),
            GrowMode::GROW_REL,
        )));

        group.set_bounds(Rect::new(0, 0, 20, 10));

        assert_eq!(
            group.child_by_id(id).unwrap().bounds(),
            Rect::new(5, 2, 10, 5)
        );
    }

    #[test]
    fn test_container_grow_rel_handles_large_rects() {
        // Large (u16-sized) rectangles overflowed `i32` in the proportional
        // multiplication; the `i64` math must not panic and must scale up.
        let mut group = Container::new(Rect::new(0, 0, 60_000, 60_000));
        let id = group.add(Box::new(TestView::with_grow_mode(
            Rect::new(0, 0, 40_000, 40_000),
            GrowMode::GROW_REL,
        )));

        group.set_bounds(Rect::new(0, 0, 65_000, 65_000));

        let after = group.child_by_id(id).unwrap().bounds();
        assert!(
            after.width > 40_000,
            "width must scale up, got {}",
            after.width
        );
        assert!(
            after.height > 40_000,
            "height must scale up, got {}",
            after.height
        );
    }

    #[test]
    fn test_container_add_remove() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        assert_eq!(group.child_count(), 0);

        let id0 = group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 2))));
        let id1 = group.add(Box::new(TestView::new(Rect::new(0, 3, 10, 2))));
        assert_eq!(group.child_count(), 2);

        // Remove first child
        let removed = group.remove(0);
        assert!(removed.is_some());
        assert_eq!(removed.unwrap().id(), id0);
        assert_eq!(group.child_count(), 1);
        assert_eq!(group.child_at(0).unwrap().id(), id1);

        // Remove by ID
        let removed2 = group.remove_by_id(id1);
        assert!(removed2.is_some());
        assert_eq!(group.child_count(), 0);

        // Out-of-bounds remove returns None
        assert!(group.remove(0).is_none());
    }

    #[test]
    fn test_container_remove_adjusts_focus() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 2))));
        group.add(Box::new(TestView::new(Rect::new(0, 3, 10, 2))));
        group.add(Box::new(TestView::new(Rect::new(0, 6, 10, 2))));

        // Focus index 1
        group.focused = Some(1);

        // Remove focused child → focus cleared
        group.remove(1);
        assert_eq!(group.focused, None);

        // Reset: 2 children, focus index 1 (the last one)
        group.add(Box::new(TestView::new(Rect::new(0, 9, 10, 2))));
        group.focused = Some(2);

        // Remove child at index 0 (before focused) → focus shifts to 1
        group.remove(0);
        assert_eq!(group.focused, Some(1));

        // Remove child after focused → focus unchanged
        group.focused = Some(0);
        group.add(Box::new(TestView::new(Rect::new(0, 12, 10, 2))));
        group.focused = Some(0);
        group.remove(1); // remove child after focused
        assert_eq!(group.focused, Some(0));
    }

    #[test]
    fn test_container_bring_to_front() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        let id0 = group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 2))));
        let id1 = group.add(Box::new(TestView::new(Rect::new(0, 3, 10, 2))));
        let id2 = group.add(Box::new(TestView::new(Rect::new(0, 6, 10, 2))));

        // Bring index 0 to front → order becomes [id1, id2, id0]
        group.bring_to_front(0);
        assert_eq!(group.child_at(0).unwrap().id(), id1);
        assert_eq!(group.child_at(1).unwrap().id(), id2);
        assert_eq!(group.child_at(2).unwrap().id(), id0);

        // bring_to_front on already-front is no-op
        group.bring_to_front(2);
        assert_eq!(group.child_at(2).unwrap().id(), id0);
    }

    #[test]
    fn test_container_bring_to_front_updates_focus() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 2)))); // idx 0
        group.add(Box::new(TestView::new(Rect::new(0, 3, 10, 2)))); // idx 1
        group.add(Box::new(TestView::new(Rect::new(0, 6, 10, 2)))); // idx 2

        // Focus idx 0, bring it to front → it moves to idx 2, focus must follow
        group.focused = Some(0);
        group.bring_to_front(0);
        assert_eq!(group.focused, Some(2));

        // Focus idx 2 (currently the brought-up one), bring idx 1 to front
        // Focused child was at 2 which > the moved index (1) → focus shifts to 1
        group.focused = Some(2);
        group.bring_to_front(1);
        assert_eq!(group.focused, Some(1));
    }

    #[test]
    fn test_container_send_to_back() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        let id0 = group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 2))));
        let id1 = group.add(Box::new(TestView::new(Rect::new(0, 3, 10, 2))));
        let id2 = group.add(Box::new(TestView::new(Rect::new(0, 6, 10, 2))));

        // Send index 2 to back → order becomes [id2, id0, id1]
        group.send_to_back(2);
        assert_eq!(group.child_at(0).unwrap().id(), id2);
        assert_eq!(group.child_at(1).unwrap().id(), id0);
        assert_eq!(group.child_at(2).unwrap().id(), id1);

        // send_to_back on already-back is no-op
        group.send_to_back(0);
        assert_eq!(group.child_at(0).unwrap().id(), id2);
    }

    #[test]
    fn test_container_send_to_back_updates_focus() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 2)))); // idx 0
        group.add(Box::new(TestView::new(Rect::new(0, 3, 10, 2)))); // idx 1
        group.add(Box::new(TestView::new(Rect::new(0, 6, 10, 2)))); // idx 2

        // Focus idx 2, send it to back → moves to idx 0, focus must follow
        group.focused = Some(2);
        group.send_to_back(2);
        assert_eq!(group.focused, Some(0));

        // Focus idx 0 (the sent-to-back one), send idx 2 to back
        // Focused (0) < moved index (2) → focus shifts to 1
        group.focused = Some(0);
        group.send_to_back(2);
        assert_eq!(group.focused, Some(1));
    }

    #[test]
    fn test_container_child_at_point() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        // Back view: covers (0,0)..(10,5)
        group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 5))));
        // Front view: covers (2,1)..(7,4) — overlaps with back
        group.add(Box::new(TestView::new(Rect::new(2, 1, 5, 3))));

        // Point inside front view → should return index 1 (front)
        assert_eq!(group.child_at_point(3, 2), Some(1));

        // Point inside back view only (outside front) → index 0
        assert_eq!(group.child_at_point(0, 0), Some(0));

        // Point outside all children → None
        assert_eq!(group.child_at_point(20, 20), None);
    }

    #[test]
    fn test_container_child_at_point_invisible_skipped() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 5)))); // idx 0, visible
        group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 5)))); // idx 1, will be hidden

        // Hide top child
        let st = group.child_at(1).unwrap().state();
        group.child_at_mut(1).unwrap().set_state(st & !SF_VISIBLE);

        // Hit should fall through to idx 0
        assert_eq!(group.child_at_point(5, 2), Some(0));
    }

    #[test]
    fn test_container_focus_next_prev() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        // Non-selectable child (idx 0) — does not trigger auto-focus
        group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 2))));
        // Selectable children
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 3, 10, 2),
            OF_SELECTABLE,
        )));
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 6, 10, 2),
            OF_SELECTABLE,
        )));

        // Adding the first selectable child (idx 1) auto-focused it.
        assert_eq!(group.focused, Some(1));

        // focus_next from idx 1 → idx 2
        group.focus_next();
        assert_eq!(group.focused, Some(2));
        assert_ne!(group.child_at(2).unwrap().state() & SF_FOCUSED, 0);

        // focus_next wraps around → idx 1
        group.focus_next();
        assert_eq!(group.focused, Some(1));

        // focus_prev from 1 → wraps to idx 2
        group.focus_prev();
        assert_eq!(group.focused, Some(2));

        // focus_prev → idx 1
        group.focus_prev();
        assert_eq!(group.focused, Some(1));
    }

    #[test]
    fn test_container_focus_clears_old_sf_focused() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 0, 10, 2),
            OF_SELECTABLE,
        )));
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 3, 10, 2),
            OF_SELECTABLE,
        )));

        group.set_focus_to(0);
        assert_ne!(group.child_at(0).unwrap().state() & SF_FOCUSED, 0);

        group.set_focus_to(1);
        // Old child must no longer be focused
        assert_eq!(group.child_at(0).unwrap().state() & SF_FOCUSED, 0);
        assert_ne!(group.child_at(1).unwrap().state() & SF_FOCUSED, 0);
    }

    // -----------------------------------------------------------------------
    // Event dispatch tests
    // -----------------------------------------------------------------------

    /// A non-consuming `TestView` that records events but does NOT clear them.
    struct RecordingView {
        base: ViewBase,
        log: RefCell<Vec<String>>,
    }

    impl RecordingView {
        fn new(bounds: Rect, options: u16, name: &str) -> Self {
            let base = ViewBase::with_options(bounds, options);
            // Store a marker so we can identify phase in the log
            let _ = name; // used only for test setup clarity
            Self {
                base,
                log: RefCell::new(Vec::new()),
            }
        }

        fn log(&self) -> Vec<String> {
            self.log.borrow().clone()
        }
    }

    impl View for RecordingView {
        fn id(&self) -> ViewId {
            self.base.id()
        }
        fn bounds(&self) -> Rect {
            self.base.bounds()
        }
        fn set_bounds(&mut self, b: Rect) {
            self.base.set_bounds(b);
        }
        fn draw(&self, _canvas: &mut dyn Canvas, _clip: Rect) {}
        fn handle_event(&mut self, event: &mut Event) {
            let name = match &event.kind {
                EventKind::Key(_) => "key",
                EventKind::Command(_) => "cmd",
                EventKind::Broadcast(_) => "broadcast",
                EventKind::Resize(_, _) => "resize",
                EventKind::Mouse(_) => "mouse",
                EventKind::LinkHover(_) => "link-hover",
                EventKind::LinkActivate(_) => "link-activate",
                EventKind::Data(_) => "data",
                EventKind::None => "none",
            };
            self.log.borrow_mut().push(name.to_owned());
            // Do NOT clear — let event pass through to next phase
        }
        fn can_focus(&self) -> bool {
            self.base.options() & OF_SELECTABLE != 0
        }
        fn state(&self) -> u16 {
            self.base.state()
        }
        fn set_state(&mut self, s: u16) {
            self.base.set_state(s);
        }
        fn options(&self) -> u16 {
            self.base.options()
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
    }

    #[test]
    fn test_container_three_phase_dispatch() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        // pre-process child (idx 0)
        group.add(Box::new(RecordingView::new(
            Rect::new(0, 0, 10, 2),
            OF_PRE_PROCESS,
            "pre",
        )));
        // normal/focused child (idx 1)
        group.add(Box::new(RecordingView::new(
            Rect::new(0, 3, 10, 2),
            OF_SELECTABLE,
            "focused",
        )));
        // post-process child (idx 2)
        group.add(Box::new(RecordingView::new(
            Rect::new(0, 6, 10, 2),
            OF_POST_PROCESS,
            "post",
        )));

        group.set_focus_to(1);

        let mut event = key_event(KeyCode::Char('a'));
        group.handle_event(&mut event);

        // Pre-process (idx 0)
        let pre = group
            .child_at(0)
            .unwrap()
            .as_any()
            .downcast_ref::<RecordingView>()
            .unwrap();
        assert_eq!(pre.log(), vec!["key"], "pre-process must receive key event");

        // Focused (idx 1)
        let focused = group
            .child_at(1)
            .unwrap()
            .as_any()
            .downcast_ref::<RecordingView>()
            .unwrap();
        assert_eq!(focused.log(), vec!["key"], "focused must receive key event");

        // Post-process (idx 2)
        let post = group
            .child_at(2)
            .unwrap()
            .as_any()
            .downcast_ref::<RecordingView>()
            .unwrap();
        assert_eq!(
            post.log(),
            vec!["key"],
            "post-process must receive key event"
        );
    }

    #[test]
    fn test_container_pre_process_can_consume_event() {
        // If pre-process clears the event, focused and post-process must NOT receive it.
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        // Consuming pre-process child (TestView clears events)
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 0, 10, 2),
            OF_PRE_PROCESS,
        )));
        // Focused child
        group.add(Box::new(RecordingView::new(
            Rect::new(0, 3, 10, 2),
            OF_SELECTABLE,
            "focused",
        )));

        group.set_focus_to(1);

        let mut event = key_event(KeyCode::Char('x'));
        group.handle_event(&mut event);

        // Focused must not have received the event
        let focused = group
            .child_at(1)
            .unwrap()
            .as_any()
            .downcast_ref::<RecordingView>()
            .unwrap();
        assert!(
            focused.log().is_empty(),
            "focused must not receive consumed event"
        );
    }

    #[test]
    fn test_container_mouse_reverse_z() {
        // Two overlapping views. Front view (idx 1) should receive the mouse event.
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        group.add(Box::new(TestView::new(Rect::new(0, 0, 20, 10)))); // back, idx 0
        group.add(Box::new(TestView::new(Rect::new(0, 0, 20, 10)))); // front, idx 1

        let mut event = mouse_event_at(5, 5, MouseEventKind::Down(MouseButton::Left));
        group.handle_event(&mut event);

        // Front view consumed the event; back view must not have received it
        let front = group
            .child_at(1)
            .unwrap()
            .as_any()
            .downcast_ref::<TestView>()
            .unwrap();
        let back = group
            .child_at(0)
            .unwrap()
            .as_any()
            .downcast_ref::<TestView>()
            .unwrap();
        assert_eq!(front.events(), vec!["mouse"]);
        assert!(back.events().is_empty());
    }

    #[test]
    fn test_container_broadcast_all() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        // Use recording views so we can check without consuming
        group.add(Box::new(RecordingView::new(
            Rect::new(0, 0, 10, 2),
            0,
            "c0",
        )));
        group.add(Box::new(RecordingView::new(
            Rect::new(0, 3, 10, 2),
            0,
            "c1",
        )));
        group.add(Box::new(RecordingView::new(
            Rect::new(0, 6, 10, 2),
            0,
            "c2",
        )));

        let mut event = Event::broadcast(CM_CLOSE);
        group.handle_event(&mut event);

        for i in 0..3 {
            let rv = group
                .child_at(i)
                .unwrap()
                .as_any()
                .downcast_ref::<RecordingView>()
                .unwrap();
            assert_eq!(
                rv.log(),
                vec!["broadcast"],
                "child {i} must receive broadcast"
            );
        }
    }

    #[test]
    fn test_container_mouse_capture() {
        // Focused child with SF_DRAGGING set should receive Drag events
        // even if the mouse is outside its bounds.
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        // Focused/dragging child occupies only (0,0)..(10,5)
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 0, 10, 5),
            OF_SELECTABLE,
        )));

        group.set_focus_to(0);

        // Mark focused child as dragging
        let st = group.child_at(0).unwrap().state();
        group.child_at_mut(0).unwrap().set_state(st | SF_DRAGGING);

        // Drag event way outside the child's bounds
        let mut event = mouse_event_at(50, 30, MouseEventKind::Drag(MouseButton::Left));
        group.handle_event(&mut event);

        let dragged = group
            .child_at(0)
            .unwrap()
            .as_any()
            .downcast_ref::<TestView>()
            .unwrap();
        assert_eq!(
            dragged.events(),
            vec!["mouse"],
            "dragging child must capture drag event"
        );
    }

    #[test]
    fn test_container_mouse_capture_follows_dragging_non_focused_child() {
        // An embedded scrollbar in a non-focused ListBox sets SF_DRAGGING on
        // its own view; the container must route the gesture to that child,
        // not only to the focused one.
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 0, 10, 5),
            OF_SELECTABLE,
        )));
        group.add(Box::new(TestView::with_options(
            Rect::new(20, 20, 10, 5),
            OF_SELECTABLE,
        )));
        group.set_focus_to(0);

        let st = group.child_at(1).unwrap().state();
        group.child_at_mut(1).unwrap().set_state(st | SF_DRAGGING);

        let mut event = mouse_event_at(50, 30, MouseEventKind::Drag(MouseButton::Left));
        group.handle_event(&mut event);

        let dragging = group
            .child_at(1)
            .unwrap()
            .as_any()
            .downcast_ref::<TestView>()
            .unwrap();
        let focused = group
            .child_at(0)
            .unwrap()
            .as_any()
            .downcast_ref::<TestView>()
            .unwrap();
        assert_eq!(
            dragging.events(),
            vec!["mouse"],
            "non-focused dragging child must keep the pointer"
        );
        assert!(
            focused.events().is_empty(),
            "focused but idle child must not receive the drag"
        );
    }

    #[test]
    fn test_relative_child_bounds_clamps_large_quotient() {
        // width * new_w overflows i32 (but not i64); the result must be
        // clamped before narrowing instead of wrapping to a negative value.
        let mapped = relative_child_bounds(
            Rect::new(0, 0, u16::MAX, 1),
            Rect::new(0, 0, 1, 1),
            Rect::new(0, 0, u16::MAX, 1),
        )
        .expect("old rect has extent");

        assert_eq!(mapped.x, 0);
        assert_eq!(mapped.width, u16::MAX);
    }

    #[test]
    fn test_container_resize_event_all_children() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        group.add(Box::new(RecordingView::new(
            Rect::new(0, 0, 10, 2),
            0,
            "c0",
        )));
        group.add(Box::new(RecordingView::new(
            Rect::new(0, 3, 10, 2),
            0,
            "c1",
        )));

        let mut event = Event::resize(100, 50);
        group.handle_event(&mut event);

        for i in 0..2 {
            let rv = group
                .child_at(i)
                .unwrap()
                .as_any()
                .downcast_ref::<RecordingView>()
                .unwrap();
            assert_eq!(rv.log(), vec!["resize"], "child {i} must receive resize");
        }
    }

    #[test]
    fn test_container_command_dispatch_to_focused() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        group.add(Box::new(TestView::with_options(
            Rect::new(0, 0, 10, 2),
            OF_SELECTABLE,
        )));
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 3, 10, 2),
            OF_SELECTABLE,
        )));

        group.set_focus_to(1);

        let mut event = Event::command(CM_OK);
        group.handle_event(&mut event);

        let focused = group
            .child_at(1)
            .unwrap()
            .as_any()
            .downcast_ref::<TestView>()
            .unwrap();
        let other = group
            .child_at(0)
            .unwrap()
            .as_any()
            .downcast_ref::<TestView>()
            .unwrap();
        assert_eq!(focused.events(), vec!["command"]);
        assert!(other.events().is_empty());
    }

    #[test]
    fn test_container_child_count_and_accessors() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        assert_eq!(group.child_count(), 0);
        assert!(group.child_at(0).is_none());
        assert!(group.child_at_mut(0).is_none());

        group.add(Box::new(TestView::new(Rect::new(0, 0, 5, 2))));
        assert_eq!(group.child_count(), 1);
        assert!(group.child_at(0).is_some());
    }

    #[test]
    fn test_container_add_auto_focuses_first_focusable_child() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        // First child: focusable (OF_SELECTABLE → can_focus() == true)
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 0, 10, 2),
            OF_SELECTABLE,
        )));
        assert_eq!(
            group.focused_index(),
            Some(0),
            "first focusable child must become focused"
        );

        // Second child: also focusable — focus must stay on the first
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 3, 10, 2),
            OF_SELECTABLE,
        )));
        assert_eq!(
            group.focused_index(),
            Some(0),
            "focus must not move away from first child when second is added"
        );
    }

    #[test]
    fn test_container_set_state_propagates_focus_to_focused_child() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 0, 10, 2),
            OF_SELECTABLE,
        )));
        group.add(Box::new(TestView::with_options(
            Rect::new(0, 3, 10, 2),
            OF_SELECTABLE,
        )));
        group.set_focus_to(1);

        // Focus the container: only the focused child receives SF_FOCUSED.
        group.set_state(group.state() | SF_FOCUSED);
        assert_ne!(
            group.child_at(1).unwrap().state() & SF_FOCUSED,
            0,
            "focused child must receive SF_FOCUSED"
        );
        assert_eq!(
            group.child_at(0).unwrap().state() & SF_FOCUSED,
            0,
            "unfocused child must not receive SF_FOCUSED"
        );

        // Blur the container: the bit clears on the focused child.
        group.set_state(group.state() & !SF_FOCUSED);
        assert_eq!(
            group.child_at(1).unwrap().state() & SF_FOCUSED,
            0,
            "clearing the container focus must clear it on the child"
        );
        assert_eq!(group.child_at(0).unwrap().state() & SF_FOCUSED, 0);
    }

    #[test]
    fn test_container_add_to_focused_container_focuses_first_child() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));
        // Focus the empty container first.
        group.set_state(group.state() | SF_FOCUSED);

        group.add(Box::new(TestView::with_options(
            Rect::new(0, 0, 10, 2),
            OF_SELECTABLE,
        )));

        assert_eq!(group.focused_index(), Some(0));
        assert_ne!(
            group.child_at(0).unwrap().state() & SF_FOCUSED,
            0,
            "a child added to an already-focused container must be focused"
        );
    }

    #[test]
    fn test_container_add_non_focusable_child_does_not_set_focus() {
        let mut group = Container::new(Rect::new(0, 0, 80, 40));

        // Non-focusable child (no OF_SELECTABLE → can_focus() == false)
        group.add(Box::new(TestView::new(Rect::new(0, 0, 10, 2))));
        assert_eq!(
            group.focused_index(),
            None,
            "non-focusable child must not set focused"
        );
    }

    #[test]
    fn test_set_focus_calls_lifecycle_hooks() {
        // This test verifies that set_focus_to() calls on_blur/on_focus.
        // Since the default View implementations are no-ops, we just verify
        // the focus state changes work correctly with the hooks in place.
        let mut group = Container::new(Rect::new(0, 0, 80, 25));
        let child0 = Box::new(crate::static_text::StaticText::new(
            Rect::new(0, 0, 10, 1),
            "A",
        ));
        let child1 = Box::new(crate::static_text::StaticText::new(
            Rect::new(0, 1, 10, 1),
            "B",
        ));
        group.add(child0);
        group.add(child1);

        group.set_focus_to(0);
        assert_ne!(group.child_at(0).unwrap().state() & SF_FOCUSED, 0);

        group.set_focus_to(1);
        assert_eq!(group.child_at(0).unwrap().state() & SF_FOCUSED, 0);
        assert_ne!(group.child_at(1).unwrap().state() & SF_FOCUSED, 0);
    }
}
