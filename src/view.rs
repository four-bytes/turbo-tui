//! View trait — foundation of the widget hierarchy.
//!
//! All UI components in turbo-tui implement the [`View`] trait, following
//! the Borland Turbo Vision pattern.

use crate::canvas::Canvas;
use crate::core::{PixelOffset, Position, Rect};
use std::any::Any;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::command::CommandId;

// ============================================================================
// ViewId — Unique identifier per view instance
// ============================================================================

/// Unique identifier per view instance.
///
/// Generated from a thread-safe atomic counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ViewId(usize);

impl ViewId {
    /// Generate a new unique `ViewId`.
    #[must_use]
    pub fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        ViewId(COUNTER.fetch_add(1, Ordering::Relaxed))
    }

    /// The numeric value, used as the stable protocol/layer id.
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

impl Default for ViewId {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// State Flags (bitfield)
// ============================================================================

/// View is visible.
pub const SF_VISIBLE: u16 = 0x0001;
/// View has input focus.
pub const SF_FOCUSED: u16 = 0x0002;
/// View is disabled (does not accept input).
pub const SF_DISABLED: u16 = 0x0004;
/// View is a modal dialog.
pub const SF_MODAL: u16 = 0x0008;
/// View is being dragged.
pub const SF_DRAGGING: u16 = 0x0010;
/// View is being resized.
pub const SF_RESIZING: u16 = 0x0020;
/// View has a shadow (for windows/dialogs).
pub const SF_SHADOW: u16 = 0x0040;
/// View is the active window.
pub const SF_ACTIVE: u16 = 0x0080;
/// View is minimized (collapsed to title bar).
pub const SF_MINIMIZED: u16 = 0x0100;

// ============================================================================
// Option Flags (bitfield)
// ============================================================================

/// View can receive focus.
pub const OF_SELECTABLE: u16 = 0x0001;
/// View receives events before children.
pub const OF_PRE_PROCESS: u16 = 0x0002;
/// View receives events after children.
pub const OF_POST_PROCESS: u16 = 0x0004;
/// View should appear on top when selected.
pub const OF_TOP_SELECT: u16 = 0x0008;
/// View can be tiled (for window managers).
pub const OF_TILEABLE: u16 = 0x0010;
/// View is a drop target for drag-and-drop operations.
/// When a mouse release occurs over a view with this flag,
/// `handle_drop()` is called with the drag payload.
pub const OF_DROP_TARGET: u16 = 0x0100;

// ============================================================================
// Event
// ============================================================================

/// Event kind — what type of event occurred.
#[derive(Debug, Clone)]
pub enum EventKind {
    /// Keyboard event from crossterm.
    Key(crossterm::event::KeyEvent),
    /// Mouse event from crossterm.
    Mouse(crossterm::event::MouseEvent),
    /// Command event (from menu, shortcut, etc.).
    Command(CommandId),
    /// Broadcast event (sent to all views).
    Broadcast(CommandId),
    /// Terminal resize event.
    Resize(u16, u16),
    /// A link is hovered (Some) or the hover was cleared (None).
    LinkHover(Option<crate::core::LinkTarget>),
    /// A link was activated (plain click, Ctrl+click or Enter/Space on a
    /// focused link).
    LinkActivate(crate::core::LinkTarget),
    /// A live data update addressed to a widget key (`#44`).
    ///
    /// Data events are broadcast through the tree like
    /// [`EventKind::Broadcast`]; each data widget applies the update whose key
    /// matches and marks only itself dirty.
    Data(crate::data::DataUpdate),
    /// No event (cleared).
    None,
}

/// Event wrapper passed through the view hierarchy.
#[derive(Debug, Clone)]
pub struct Event {
    /// The kind of event.
    pub kind: EventKind,
    /// Whether the event has been handled.
    pub handled: bool,
    /// Deferred events to be dispatched after the current dispatch cycle.
    /// Child views can push events here for parent/application-level processing.
    pub deferred: Vec<Event>,
}

impl Event {
    /// Create a new event with the given kind.
    #[must_use]
    pub fn new(kind: EventKind) -> Self {
        Self {
            kind,
            handled: false,
            deferred: Vec::new(),
        }
    }

    /// Create a command event.
    #[must_use]
    pub fn command(cmd: CommandId) -> Self {
        Self::new(EventKind::Command(cmd))
    }

    /// Create a broadcast event.
    #[must_use]
    pub fn broadcast(cmd: CommandId) -> Self {
        Self::new(EventKind::Broadcast(cmd))
    }

    /// Create a key event.
    #[must_use]
    pub fn key(key: crossterm::event::KeyEvent) -> Self {
        Self::new(EventKind::Key(key))
    }

    /// Create a mouse event.
    #[must_use]
    pub fn mouse(mouse: crossterm::event::MouseEvent) -> Self {
        Self::new(EventKind::Mouse(mouse))
    }

    /// Create a resize event.
    #[must_use]
    pub fn resize(width: u16, height: u16) -> Self {
        Self::new(EventKind::Resize(width, height))
    }

    /// Create a link hover event (`Some` sets the hover, `None` clears it).
    #[must_use]
    pub fn link_hover(target: Option<crate::core::LinkTarget>) -> Self {
        Self::new(EventKind::LinkHover(target))
    }

    /// Create a link activation event.
    #[must_use]
    pub fn link_activate(target: crate::core::LinkTarget) -> Self {
        Self::new(EventKind::LinkActivate(target))
    }

    /// Create a live data update event.
    ///
    /// Dispatch it through the application; every data widget whose key
    /// matches applies the update and marks only its own rectangle dirty.
    #[must_use]
    pub fn data(update: crate::data::DataUpdate) -> Self {
        Self::new(EventKind::Data(update))
    }

    /// Clear this event (mark as handled and set kind to None).
    pub fn clear(&mut self) {
        self.kind = EventKind::None;
        self.handled = true;
    }

    /// Check if the event has been cleared.
    #[must_use]
    pub fn is_cleared(&self) -> bool {
        matches!(self.kind, EventKind::None)
    }

    /// Check if this is a command event.
    #[must_use]
    pub fn is_command(&self) -> bool {
        matches!(self.kind, EventKind::Command(_))
    }

    /// Check if this is a broadcast event.
    #[must_use]
    pub fn is_broadcast(&self) -> bool {
        matches!(self.kind, EventKind::Broadcast(_))
    }

    /// Get the command ID if this is a command or broadcast event.
    #[must_use]
    pub fn command_id(&self) -> Option<CommandId> {
        match &self.kind {
            EventKind::Command(id) | EventKind::Broadcast(id) => Some(*id),
            _ => None,
        }
    }

    /// Post a deferred event to be dispatched after the current cycle.
    pub fn post(&mut self, event: Event) {
        self.deferred.push(event);
    }
}

impl Default for Event {
    fn default() -> Self {
        Self::new(EventKind::None)
    }
}

// ============================================================================
// OwnerType — For palette selection
// ============================================================================

/// Owner type determines the palette used for rendering.
///
/// Windows and dialogs may have different color schemes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OwnerType {
    /// No owner (background, top-level).
    #[default]
    None,
    /// Owned by a window.
    Window,
    /// Owned by a dialog.
    Dialog,
}

// ============================================================================
// GrowMode — Turbo Vision style resize flags
// ============================================================================

/// Turbo Vision style growth flags controlling how a view reacts when its
/// parent container is resized.
///
/// Each bit anchors the view to a container edge or lets it stretch with the
/// container. The default [`GrowMode::NONE`] keeps the size and only follows a
/// pure move (origin shift).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GrowMode(u16);

impl GrowMode {
    /// Do not grow in any direction (default).
    pub const NONE: Self = Self(0x0000);
    /// Grow from the low x edge (left edge moves with the container's width
    /// delta while the right edge stays anchored).
    pub const GROW_LO_X: Self = Self(0x0001);
    /// Grow from the low y edge (top edge moves with the container's height
    /// delta while the bottom edge stays anchored).
    pub const GROW_LO_Y: Self = Self(0x0002);
    /// Grow at the high x edge (width follows the container's width delta).
    pub const GROW_HI_X: Self = Self(0x0004);
    /// Grow at the high y edge (height follows the container's height delta).
    pub const GROW_HI_Y: Self = Self(0x0008);
    /// Both growth flags on each axis: every edge follows the container's
    /// size delta, so the view keeps its size and translates with the
    /// container resize (Turbo Vision `gfGrowAll`). Content views that should
    /// fill the container use [`GROW_HI_X`](Self::GROW_HI_X)`|`[`GROW_HI_Y`](Self::GROW_HI_Y).
    pub const GROW_ALL: Self = Self(0x000F);
    /// Position and size are mapped proportionally from the old container
    /// rectangle to the new one instead of using per-edge flags.
    pub const GROW_REL: Self = Self(0x0010);

    /// Return the raw bitfield value.
    #[must_use]
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Return `true` if every bit set in `other` is also set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Return `true` if no growth flag is set (neither per-edge nor relative).
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for GrowMode {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for GrowMode {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl From<u16> for GrowMode {
    fn from(bits: u16) -> Self {
        Self(bits)
    }
}

// ============================================================================
// View Trait
// ============================================================================

/// Base trait for all UI components.
///
/// All views in turbo-tui implement this trait. It provides:
///
/// - Identity via [`ViewId`]
/// - Geometry via `bounds()`/`set_bounds()`
/// - Drawing via `draw()`
/// - Event handling via `handle_event()`
/// - Focus management
/// - State and option flags
/// - Owner type for palette selection
///
/// # Example
///
/// ```ignore
/// struct Button {
///     base: ViewBase,
///     label: String,
/// }
///
/// impl View for Button {
///     fn id(&self) -> ViewId { self.base.id() }
///     fn bounds(&self) -> Rect { self.base.bounds() }
///     fn set_bounds(&mut self, bounds: Rect) { self.base.set_bounds(bounds); }
///     fn draw(&self, canvas: &mut dyn crate::canvas::Canvas, clip: Rect) { /* ... */ }
///     fn handle_event(&mut self, event: &mut Event) { /* ... */ }
///     fn state(&self) -> u16 { self.base.state() }
///     fn set_state(&mut self, state: u16) { self.base.set_state(state); }
///     fn as_any(&self) -> &dyn Any { self }
///     fn as_any_mut(&mut self) -> &mut dyn Any { self }
/// }
/// ```
pub trait View {
    // --- Identity ---

    /// Get the unique identifier for this view.
    fn id(&self) -> ViewId;

    // --- Geometry ---

    /// Get the bounding rectangle.
    fn bounds(&self) -> Rect;

    /// Set the bounding rectangle.
    fn set_bounds(&mut self, bounds: Rect);

    /// Sub-cell refinement of this view's position, in reference pixels.
    ///
    /// Only top-level layers (windows, bars, overlays) can be placed between
    /// cells; nested views inherit their layer origin and return
    /// [`PixelOffset::ZERO`]. See `docs/ADR-pixel-geometry.md`.
    fn pixel_offset(&self) -> PixelOffset {
        PixelOffset::ZERO
    }

    /// Set the sub-cell refinement of this view's position.
    ///
    /// Default implementation ignores it; layer roots delegate to their
    /// [`ViewBase`].
    fn set_pixel_offset(&mut self, _offset: PixelOffset) {}

    /// Get the growth mode used when the parent container is resized.
    ///
    /// Default returns [`GrowMode::NONE`]: the view keeps its size and only
    /// follows a pure move of the container.
    fn grow_mode(&self) -> GrowMode {
        GrowMode::NONE
    }

    /// Set the growth mode used when the parent container is resized.
    ///
    /// Default implementation does nothing. Views embedding a [`ViewBase`]
    /// should delegate to the base.
    fn set_grow_mode(&mut self, _mode: GrowMode) {}

    // --- Drawing ---

    /// Draw the view to the buffer.
    ///
    /// The `clip` parameter defines the clip region — only draw within this
    /// rectangle. Views should draw at their own `bounds()` coordinates,
    /// skipping any cells outside `clip`. Containers pass the intersection
    /// of the parent area and child bounds.
    fn draw(&self, canvas: &mut dyn Canvas, clip: Rect);

    /// Takes the view's pending dirty rectangle, if any.
    ///
    /// Data widgets (`LineChart`, `BarChart`, `Sparkline`, `Gauge`) implement
    /// this so [`Application::invalidate_dirty_views`] can repaint only the
    /// updated widget instead of the whole screen. The default returns `None`:
    /// a view without partial invalidation keeps the previous full-frame
    /// behaviour.
    ///
    /// [`Application::invalidate_dirty_views`]: crate::application::Application::invalidate_dirty_views
    fn take_dirty_rect(&mut self) -> Option<Rect> {
        None
    }

    // --- Events ---

    /// Handle an event.
    ///
    /// Implementations should set `event.handled = true` and optionally
    /// call `event.clear()` when the event is consumed.
    fn handle_event(&mut self, event: &mut Event);

    /// Handle a drop event with a drag payload.
    ///
    /// Called when the user releases a drag over a view that has `OF_DROP_TARGET`
    /// set in its option flags. The `payload` contains the dragged data as a
    /// type-erased `Box<dyn Any>`. Override this to extract the payload via
    /// downcast and handle the drop.
    ///
    /// Return `true` if the drop was accepted and handled, `false` to ignore.
    /// Default returns `false`.
    fn handle_drop(&mut self, _payload: Box<dyn Any>) -> bool {
        false
    }

    // --- Focus ---

    /// Whether this view can receive focus.
    fn can_focus(&self) -> bool {
        false
    }

    /// Return the desired terminal cursor position, if any.
    ///
    /// Views that need a visible terminal cursor (e.g., text editors) should
    /// return `Some(Position { x, y })` with absolute screen coordinates.
    /// The application will call `frame.set_cursor_position()` with this value.
    ///
    /// Default returns `None` (no cursor).
    fn cursor_position(&self) -> Option<Position> {
        None
    }

    /// Return the preferred terminal cursor shape for this view, if any.
    ///
    /// The application falls back to the theme cursor shape when this returns
    /// `None`. Text editors use this to switch between insert (bar) and
    /// overwrite (block) mode.
    fn cursor_shape(&self) -> Option<crate::cursor::CursorShape> {
        None
    }

    /// Return the logical content size of this view, if known.
    ///
    /// Views that contain scrollable content (e.g. text editors, lists) should
    /// return `Some((width, height))` representing the total content dimensions
    /// in cells. The owning `Window` uses this to set scrollbar ranges.
    ///
    /// Default returns `None` (content size equals view bounds).
    fn content_size_hint(&self) -> Option<(u16, u16)> {
        None
    }

    /// Notify the view that the owning window's scroll offset has changed.
    ///
    /// Self-scrolling views (e.g. text editors, lists) that manage their own
    /// viewport should override this to update their internal scroll state
    /// and return `true`. The window will then skip its bitmap-shifting
    /// scroll approach for this view.
    ///
    /// Default returns `false` (view does not manage its own scrolling).
    fn scroll_to(&mut self, _x: i32, _y: i32) -> bool {
        false
    }

    /// Return the current scroll position of this view.
    ///
    /// Self-scrolling views should override this to return their internal
    /// scroll state as `(x, y)`. The owning Window uses this to sync
    /// scrollbar thumb position after keyboard scrolling.
    ///
    /// Default returns `(0, 0)` (no scroll).
    fn scroll_position(&self) -> (i32, i32) {
        (0, 0)
    }

    /// Whether this view owns its viewport and handles scrolling itself.
    ///
    /// Views that return `true` here must also implement [`View::scroll_to`]
    /// and [`View::scroll_position`]. The owning `Window` forwards scrollbar
    /// and `set_scroll_offset` requests to such a child and skips bitmap
    /// shifting its already-scrolled content.
    ///
    /// [`View::content_size_hint`] alone does not make a view self-scrolling:
    /// a view may know its content extent without owning a viewport.
    ///
    /// Default returns `false` (the owning window scrolls this view).
    fn is_self_scrolling(&self) -> bool {
        false
    }

    /// Whether this view currently has focus.
    fn is_focused(&self) -> bool {
        self.state() & SF_FOCUSED != 0
    }

    /// Set focus state.
    fn set_focused(&mut self, focused: bool) {
        let state = self.state();
        if focused {
            self.set_state(state | SF_FOCUSED);
        } else {
            self.set_state(state & !SF_FOCUSED);
        }
    }

    // --- State ---

    /// Get the state flags.
    fn state(&self) -> u16;

    /// Set the state flags.
    fn set_state(&mut self, state: u16);

    /// Get the option flags.
    fn options(&self) -> u16 {
        0
    }

    // --- Owner type (for palette) ---

    /// Get the owner type.
    fn owner_type(&self) -> OwnerType {
        OwnerType::None
    }

    /// Set the owner type.
    fn set_owner_type(&mut self, _owner_type: OwnerType) {}

    // --- Modal support ---

    /// Get the end state (command that closed the modal).
    fn end_state(&self) -> CommandId {
        0
    }

    /// Set the end state.
    fn set_end_state(&mut self, _cmd: CommandId) {}

    // --- Validation ---

    /// Validate a command.
    ///
    /// Called before executing a command. Return `true` to allow,
    /// `false` to reject.
    fn valid(&mut self, _command: CommandId) -> bool {
        true
    }

    // --- Downcasting ---

    /// Downcast to `Any` for concrete type access.
    fn as_any(&self) -> &dyn Any;

    /// Downcast to `Any` for mutable concrete type access.
    fn as_any_mut(&mut self) -> &mut dyn Any;

    // --- Lifecycle hooks ---

    /// Called when this view is inserted into a container.
    ///
    /// `parent_bounds` is the container's bounds, useful for relative positioning.
    /// Default implementation does nothing.
    fn on_insert(&mut self, _parent_bounds: Rect) {}

    /// Called when this view is removed from a container.
    ///
    /// Default implementation does nothing.
    fn on_remove(&mut self) {}

    /// Called when the terminal is resized.
    ///
    /// `new_size` is the new terminal dimensions `(width, height)`.
    /// Default implementation does nothing.
    fn on_resize(&mut self, _new_size: (u16, u16)) {}

    /// Called when this view receives focus (`SF_FOCUSED` set).
    ///
    /// Default implementation does nothing. Override to react to focus
    /// changes, e.g., showing a cursor or updating visual state.
    fn on_focus(&mut self) {}

    /// Called when this view loses focus (`SF_FOCUSED` cleared).
    ///
    /// Default implementation does nothing. Override to react to blur,
    /// e.g., hiding a cursor or updating visual state.
    fn on_blur(&mut self) {}
}

// ============================================================================
// ViewBase — Common base struct
// ============================================================================

/// Common base struct that views can embed to avoid boilerplate.
///
/// Provides implementations for:
/// - `ViewId` storage and generation
/// - `Rect` bounds
/// - State and option flags
/// - `OwnerType` and `end_state`
///
/// # Example
///
/// ```ignore
/// struct Label {
///     base: ViewBase,
///     text: String,
/// }
///
/// impl View for Label {
///     fn id(&self) -> ViewId { self.base.id() }
///     fn bounds(&self) -> Rect { self.base.bounds() }
///     fn set_bounds(&mut self, bounds: Rect) { self.base.set_bounds(bounds); }
///     fn draw(&self, canvas: &mut dyn crate::canvas::Canvas, clip: Rect) { /* ... */ }
///     fn handle_event(&mut self, event: &mut Event) { event.handled = true; }
///     fn state(&self) -> u16 { self.base.state() }
///     fn set_state(&mut self, state: u16) { self.base.set_state(state); }
///     fn as_any(&self) -> &dyn Any { self }
///     fn as_any_mut(&mut self) -> &mut dyn Any { self }
/// }
/// ```
#[derive(Debug, Clone)]
pub struct ViewBase {
    /// Unique identifier for this view.
    id: ViewId,
    /// Bounding rectangle.
    bounds: Rect,
    /// Sub-cell refinement of the position, in reference pixels.
    pixel_offset: PixelOffset,
    /// State flags (SF_*).
    state: u16,
    /// Option flags (OF_*).
    options: u16,
    /// Growth flags applied when the parent container is resized.
    grow_mode: GrowMode,
    /// Owner type for palette selection.
    owner_type: OwnerType,
    /// End state for modal dialogs.
    end_state: CommandId,
    /// Whether this view needs redrawing.
    dirty: bool,
    /// Specific rectangle that needs redrawing (for partial invalidation).
    /// `None` means no partial region is tracked; full redraw may still be needed
    /// based on the `dirty` flag.
    dirty_rect: Option<Rect>,
}

impl ViewBase {
    /// Create a new `ViewBase` with the given bounds.
    ///
    /// The view starts with `SF_VISIBLE` set.
    #[must_use]
    pub fn new(bounds: Rect) -> Self {
        Self {
            id: ViewId::new(),
            bounds,
            pixel_offset: PixelOffset::ZERO,
            state: SF_VISIBLE,
            options: 0,
            grow_mode: GrowMode::NONE,
            owner_type: OwnerType::None,
            end_state: 0,
            dirty: true,
            dirty_rect: Some(bounds),
        }
    }

    /// Create a new `ViewBase` with custom options.
    #[must_use]
    pub fn with_options(bounds: Rect, options: u16) -> Self {
        Self {
            id: ViewId::new(),
            bounds,
            pixel_offset: PixelOffset::ZERO,
            state: SF_VISIBLE,
            options,
            grow_mode: GrowMode::NONE,
            owner_type: OwnerType::None,
            end_state: 0,
            dirty: true,
            dirty_rect: Some(bounds),
        }
    }

    /// Get the view ID.
    #[must_use]
    pub fn id(&self) -> ViewId {
        self.id
    }

    /// Get the bounds.
    #[must_use]
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Get the sub-cell offset of this view, in reference pixels.
    #[must_use]
    pub fn pixel_offset(&self) -> PixelOffset {
        self.pixel_offset
    }

    /// Set the sub-cell offset, normalising it into `0 .. metric` per axis is
    /// the caller's job (see `docs/ADR-pixel-geometry.md`).
    pub fn set_pixel_offset(&mut self, offset: PixelOffset) {
        if self.pixel_offset != offset {
            self.pixel_offset = offset;
            self.dirty = true;
            self.dirty_rect = Some(self.bounds);
        }
    }

    /// Builder Lite: set the sub-cell offset and return `self`.
    #[must_use]
    pub fn with_pixel_offset(mut self, offset: PixelOffset) -> Self {
        self.set_pixel_offset(offset);
        self
    }

    /// Get the state flags.
    #[must_use]
    pub fn state(&self) -> u16 {
        self.state
    }

    /// Get the option flags.
    #[must_use]
    pub fn options(&self) -> u16 {
        self.options
    }

    /// Check if visible.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.state & SF_VISIBLE != 0
    }

    /// Check if focused.
    #[must_use]
    pub fn is_focused(&self) -> bool {
        self.state & SF_FOCUSED != 0
    }

    /// Check if disabled.
    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.state & SF_DISABLED != 0
    }

    /// Check if this view needs redrawing.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Mark this view as needing redraw.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.dirty_rect = Some(self.bounds);
    }

    /// Mark this view as clean (drawn).
    pub fn mark_clean(&mut self) {
        self.dirty = false;
        self.dirty_rect = None;
    }

    /// Get the currently dirty rectangle, if any.
    ///
    /// Returns `Some(rect)` if a specific region has been marked as needing
    /// redrawing via [`invalidate_rect`], or `None` if no partial region is
    /// tracked.
    ///
    /// [`invalidate_rect`]: ViewBase::invalidate_rect
    #[must_use]
    pub fn dirty_rect(&self) -> Option<Rect> {
        self.dirty_rect
    }

    /// Invalidate a specific rectangle for redrawing.
    ///
    /// Unions the given `rect` with any existing dirty rectangle so that
    /// the combined area will be redrawn on the next frame.
    ///
    /// This is used for partial invalidation: only the affected region
    /// needs to be re-rendered, not the entire view.
    pub fn invalidate_rect(&mut self, rect: Rect) {
        self.dirty = true;
        self.dirty_rect = Some(match self.dirty_rect {
            Some(existing) => {
                let x = existing.x.min(rect.x);
                let y = existing.y.min(rect.y);
                let right = (existing.x + existing.width).max(rect.x + rect.width);
                let bottom = (existing.y + existing.height).max(rect.y + rect.height);
                Rect::new(x, y, right.saturating_sub(x), bottom.saturating_sub(y))
            }
            None => rect,
        });
    }

    /// Set the option flags.
    pub fn set_options(&mut self, options: u16) {
        self.options = options;
    }

    /// Get the growth mode.
    #[must_use]
    pub fn grow_mode(&self) -> GrowMode {
        self.grow_mode
    }

    /// Set the growth mode.
    ///
    /// Marks the view dirty only when the mode actually changes.
    pub fn set_grow_mode(&mut self, mode: GrowMode) {
        if self.grow_mode != mode {
            self.grow_mode = mode;
            self.dirty = true;
            self.dirty_rect = Some(self.bounds);
        }
    }

    /// Builder Lite: set the growth mode and return `self`.
    #[must_use]
    pub fn with_grow_mode(mut self, mode: GrowMode) -> Self {
        self.set_grow_mode(mode);
        self
    }
}
impl View for ViewBase {
    fn id(&self) -> ViewId {
        self.id
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn set_bounds(&mut self, bounds: Rect) {
        if self.bounds != bounds {
            // Invalidate both old and new bounds
            let old = self.bounds;
            self.bounds = bounds;
            self.dirty = true;
            let union_rect = if old == Rect::default() {
                bounds
            } else {
                let x = old.x.min(bounds.x);
                let y = old.y.min(bounds.y);
                let right = (old.x + old.width).max(bounds.x + bounds.width);
                let bottom = (old.y + old.height).max(bounds.y + bounds.height);
                Rect::new(x, y, right.saturating_sub(x), bottom.saturating_sub(y))
            };
            self.dirty_rect = Some(match self.dirty_rect {
                Some(existing) => {
                    let x = existing.x.min(union_rect.x);
                    let y = existing.y.min(union_rect.y);
                    let right = (existing.x + existing.width).max(union_rect.x + union_rect.width);
                    let bottom =
                        (existing.y + existing.height).max(union_rect.y + union_rect.height);
                    Rect::new(x, y, right.saturating_sub(x), bottom.saturating_sub(y))
                }
                None => union_rect,
            });
        }
    }

    fn draw(&self, _canvas: &mut dyn Canvas, _clip: Rect) {
        // Base implementation draws nothing
    }

    fn pixel_offset(&self) -> PixelOffset {
        self.pixel_offset
    }

    fn set_pixel_offset(&mut self, offset: PixelOffset) {
        ViewBase::set_pixel_offset(self, offset);
    }

    fn handle_event(&mut self, event: &mut Event) {
        // Base implementation marks events as handled
        event.handled = true;
    }

    fn state(&self) -> u16 {
        self.state
    }

    fn set_state(&mut self, state: u16) {
        if self.state != state {
            self.state = state;
            self.dirty = true;
            self.dirty_rect = Some(self.bounds);
        }
    }

    fn options(&self) -> u16 {
        self.options
    }

    fn grow_mode(&self) -> GrowMode {
        ViewBase::grow_mode(self)
    }

    fn set_grow_mode(&mut self, mode: GrowMode) {
        ViewBase::set_grow_mode(self, mode);
    }

    fn owner_type(&self) -> OwnerType {
        self.owner_type
    }

    fn set_owner_type(&mut self, owner_type: OwnerType) {
        self.owner_type = owner_type;
    }

    fn end_state(&self) -> CommandId {
        self.end_state
    }

    fn set_end_state(&mut self, cmd: CommandId) {
        self.end_state = cmd;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ============================================================================
// Hash implementation for trait objects
// ============================================================================

impl dyn View {
    /// Compute a hash of this view's ID.
    ///
    /// Useful for using views as hash keys.
    pub fn hash_id(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.id().hash(&mut hasher);
        hasher.finish()
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{CM_CANCEL, CM_CLOSE, CM_OK};
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    #[test]
    fn test_view_id_uniqueness() {
        let id1 = ViewId::new();
        let id2 = ViewId::new();
        let id3 = ViewId::new();

        assert_ne!(id1, id2);
        assert_ne!(id2, id3);
        assert_ne!(id1, id3);
    }

    #[test]
    fn test_state_flags() {
        // Test SF_FOCUSED
        let state = SF_VISIBLE;
        assert_eq!(state & SF_FOCUSED, 0);

        let state = state | SF_FOCUSED;
        assert_ne!(state & SF_FOCUSED, 0);

        let state = state & !SF_FOCUSED;
        assert_eq!(state & SF_FOCUSED, 0);

        // Test SF_MODAL
        let state = SF_VISIBLE;
        assert_eq!(state & SF_MODAL, 0);

        let state = state | SF_MODAL;
        assert_ne!(state & SF_MODAL, 0);
    }

    #[test]
    fn test_event_command() {
        let event = Event::command(CM_OK);
        assert!(event.is_command());
        assert!(!event.is_broadcast());
        assert_eq!(event.command_id(), Some(CM_OK));
        assert!(!event.handled);
    }

    #[test]
    fn test_event_broadcast() {
        let event = Event::broadcast(CM_CLOSE);
        assert!(event.is_broadcast());
        assert!(!event.is_command());
        assert_eq!(event.command_id(), Some(CM_CLOSE));
    }

    #[test]
    fn test_event_clear() {
        let mut event = Event::command(CM_OK);
        assert!(!event.is_cleared());

        event.clear();

        assert!(event.is_cleared());
        assert!(event.handled);
    }

    #[test]
    fn test_event_default() {
        let event = Event::default();
        assert!(event.is_cleared());
        assert!(!event.handled);
    }

    #[test]
    fn test_view_base_defaults() {
        let base = ViewBase::new(Rect::new(10, 20, 30, 40));

        assert_eq!(base.bounds(), Rect::new(10, 20, 30, 40));
        assert_ne!(base.state() & SF_VISIBLE, 0); // Visible by default
        assert_eq!(base.state() & SF_FOCUSED, 0); // Not focused
        assert_eq!(base.state() & SF_DISABLED, 0); // Not disabled
        assert_eq!(base.options(), 0);
        assert_eq!(base.owner_type(), OwnerType::None);
        assert_eq!(base.end_state(), 0);
    }

    #[test]
    fn test_view_base_with_options() {
        let base = ViewBase::with_options(Rect::new(0, 0, 10, 10), OF_SELECTABLE | OF_PRE_PROCESS);

        assert_eq!(base.options(), OF_SELECTABLE | OF_PRE_PROCESS);
        assert_ne!(base.options() & OF_SELECTABLE, 0);
        assert_ne!(base.options() & OF_PRE_PROCESS, 0);
        assert_eq!(base.options() & OF_POST_PROCESS, 0);
    }

    #[test]
    fn test_view_base_setters() {
        let mut base = ViewBase::new(Rect::new(0, 0, 10, 10));

        base.set_bounds(Rect::new(5, 5, 20, 15));
        assert_eq!(base.bounds(), Rect::new(5, 5, 20, 15));

        base.set_state(SF_VISIBLE | SF_FOCUSED | SF_MODAL);
        assert!(base.is_focused());
        assert_ne!(base.state() & SF_MODAL, 0);
        assert!(base.is_visible());

        base.set_owner_type(OwnerType::Dialog);
        assert_eq!(base.owner_type(), OwnerType::Dialog);

        base.set_end_state(CM_OK);
        assert_eq!(base.end_state(), CM_OK);
    }

    #[test]
    fn test_owner_type_default() {
        let owner_type = OwnerType::default();
        assert_eq!(owner_type, OwnerType::None);
    }

    #[test]
    fn test_view_trait_focus() {
        let mut base = ViewBase::new(Rect::new(0, 0, 10, 10));

        // Initially not focused
        assert!(!base.is_focused());

        // Set focused
        base.set_focused(true);
        assert!(base.is_focused());
        assert_ne!(base.state() & SF_FOCUSED, 0);

        // Clear focused
        base.set_focused(false);
        assert!(!base.is_focused());
        assert_eq!(base.state() & SF_FOCUSED, 0);
    }

    #[test]
    fn test_view_base_visibility() {
        let mut base = ViewBase::new(Rect::new(0, 0, 10, 10));
        assert!(base.is_visible());

        // Hide
        base.set_state(base.state() & !SF_VISIBLE);
        assert!(!base.is_visible());

        // Show again
        base.set_state(base.state() | SF_VISIBLE);
        assert!(base.is_visible());
    }

    #[test]
    fn assert_send_sync() {
        // ViewId must be Send + Sync for cross-thread use
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ViewId>();
    }

    #[test]
    fn test_event_deferred_empty_by_default() {
        let event = Event::key(KeyEvent {
            code: KeyCode::Char('a'),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });
        assert!(event.deferred.is_empty());
    }

    #[test]
    fn test_event_post_deferred() {
        let mut event = Event::key(KeyEvent {
            code: KeyCode::Char('a'),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });
        event.post(Event::command(CM_OK));
        assert_eq!(event.deferred.len(), 1);
        match &event.deferred[0].kind {
            EventKind::Command(id) => assert_eq!(*id, CM_OK),
            _ => panic!("expected Command event"),
        }
    }

    #[test]
    fn test_event_post_multiple_deferred() {
        let mut event = Event::command(CM_CLOSE);
        event.post(Event::command(CM_OK));
        event.post(Event::command(CM_CANCEL));
        assert_eq!(event.deferred.len(), 2);
    }

    #[test]
    fn test_event_deferred_independent_of_handled() {
        let mut event = Event::command(CM_OK);
        event.post(Event::command(CM_CLOSE));
        event.clear();
        // Deferred events survive even when the event is cleared
        assert!(event.is_cleared());
        assert_eq!(event.deferred.len(), 1);
    }

    #[test]
    fn test_on_focus_default_is_noop() {
        let mut base = ViewBase::new(Rect::new(0, 0, 10, 1));
        // Should compile and not panic
        base.on_focus();
    }

    #[test]
    fn test_on_blur_default_is_noop() {
        let mut base = ViewBase::new(Rect::new(0, 0, 10, 1));
        // Should compile and not panic
        base.on_blur();
    }

    #[test]
    fn test_view_base_cursor_position_default_is_none() {
        // ViewBase uses the default View::cursor_position() which returns None.
        let base = ViewBase::new(Rect::new(0, 0, 10, 5));
        assert_eq!(base.cursor_position(), None);
    }

    // -------------------------------------------------------------------------
    // Partial invalidation tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_view_base_dirty_rect_initialized_from_bounds() {
        let base = ViewBase::new(Rect::new(5, 10, 30, 20));
        assert_eq!(base.dirty_rect(), Some(Rect::new(5, 10, 30, 20)));
    }

    #[test]
    fn test_view_base_mark_clean_clears_dirty_rect() {
        let mut base = ViewBase::new(Rect::new(0, 0, 10, 10));
        assert!(base.dirty_rect().is_some());
        base.mark_clean();
        assert_eq!(base.dirty_rect(), None);
        assert!(!base.is_dirty());
    }

    #[test]
    fn test_view_base_mark_dirty_sets_dirty_rect() {
        let mut base = ViewBase::new(Rect::new(0, 0, 10, 10));
        base.mark_clean();
        assert_eq!(base.dirty_rect(), None);
        base.mark_dirty();
        assert_eq!(base.dirty_rect(), Some(Rect::new(0, 0, 10, 10)));
        assert!(base.is_dirty());
    }

    #[test]
    fn test_view_base_invalidate_rect_sets_initial() {
        let mut base = ViewBase::new(Rect::new(0, 0, 100, 100));
        base.mark_clean();
        assert_eq!(base.dirty_rect(), None);

        base.invalidate_rect(Rect::new(10, 20, 30, 40));
        assert_eq!(base.dirty_rect(), Some(Rect::new(10, 20, 30, 40)));
        assert!(base.is_dirty());
    }

    #[test]
    fn test_view_base_invalidate_rect_unions() {
        let mut base = ViewBase::new(Rect::new(0, 0, 100, 100));
        base.mark_clean();

        base.invalidate_rect(Rect::new(0, 0, 10, 10));
        base.invalidate_rect(Rect::new(20, 20, 10, 10));
        // Union should cover both rects: (0,0) to (30,30)
        assert_eq!(base.dirty_rect(), Some(Rect::new(0, 0, 30, 30)));
    }

    #[test]
    fn test_view_base_invalidate_rect_unions_non_overlapping() {
        let mut base = ViewBase::new(Rect::new(0, 0, 200, 200));
        base.mark_clean();

        base.invalidate_rect(Rect::new(10, 10, 20, 20));
        base.invalidate_rect(Rect::new(100, 100, 30, 30));
        // Union: x=10,y=10 to x=130,y=130 → width=120, height=120
        assert_eq!(base.dirty_rect(), Some(Rect::new(10, 10, 120, 120)));
    }

    #[test]
    fn test_view_base_set_bounds_tracks_dirty_rect() {
        let mut base = ViewBase::new(Rect::new(0, 0, 10, 10));
        base.mark_clean();
        assert_eq!(base.dirty_rect(), None);

        base.set_bounds(Rect::new(5, 5, 15, 15));
        // Should invalidate both old and new bounds
        let dr = base.dirty_rect().unwrap();
        assert_eq!(dr.x, 0);
        assert_eq!(dr.y, 0);
        assert!(dr.x + dr.width >= 20);
        assert!(dr.y + dr.height >= 20);
    }

    #[test]
    fn test_view_base_set_state_invalidates() {
        let mut base = ViewBase::new(Rect::new(0, 0, 50, 10));
        base.mark_clean();
        assert_eq!(base.dirty_rect(), None);

        base.set_state(SF_FOCUSED);
        assert_eq!(base.dirty_rect(), Some(Rect::new(0, 0, 50, 10)));
    }

    #[test]
    fn test_view_base_invalidate_rect_union_after_mark_dirty() {
        let mut base = ViewBase::new(Rect::new(0, 0, 50, 50));
        base.mark_clean();

        // Start with a small rect
        base.invalidate_rect(Rect::new(0, 0, 5, 5));
        assert_eq!(base.dirty_rect(), Some(Rect::new(0, 0, 5, 5)));

        // mark_dirty should expand to full bounds
        base.mark_dirty();
        assert_eq!(base.dirty_rect(), Some(Rect::new(0, 0, 50, 50)));
    }

    #[test]
    fn test_view_base_invalidate_rect_empty_then_union() {
        let base = ViewBase::new(Rect::new(0, 0, 100, 100));
        // New views have dirty_rect = Some(bounds), no need to mark_clean
        assert_eq!(base.dirty_rect(), Some(Rect::new(0, 0, 100, 100)));
    }
}
