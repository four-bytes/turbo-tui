//! Application — central orchestrator for a turbo-tui program.
//!
//! Manages the top-level view hierarchy, event dispatch, and screen layout.
//! Application does **not** own a terminal — it renders into a
//! [`core::Buffer`](crate::core::Buffer) supplied by the caller and processes
//! raw crossterm events.
//!
//! # Layout
//!
//! ```text
//! ┌─────────────────────────────────────────┐
//! │ MenuBar (row 0)                          │
//! ├─────────────────────────────────────────┤
//! │                                          │
//! │ Desktop (rows 1..n-1)                    │
//! │   ├── Window 1                           │
//! │   ├── Window 2                           │
//! │   └── ...                                │
//! │                                          │
//! ├─────────────────────────────────────────┤
//! │ StatusBar (last row)                    │
//! └─────────────────────────────────────────┘
//! │ OverlayManager (above everything)        │
//! ```
//!
//! # Event Dispatch Order
//!
//! 1. Overlay (topmost overlay first)
//! 2. `MenuBar` (F10, Alt+letter)
//! 3. `StatusBar` (`PreProcess` — F-keys)
//! 4. Desktop → focused Window → three-phase dispatch
//! 5. Application handles unhandled commands (`CM_QUIT`, `CM_CLOSE`)
//! 6. Process deferred event queue

use crate::canvas::Canvas;
use crate::command::{
    CommandId, CM_CASCADE, CM_CLOSE, CM_CLOSE_ALL, CM_CONTEXT_MENU, CM_DRAG_END, CM_DRAG_MOVE,
    CM_DRAG_START, CM_DROPDOWN_CLOSED, CM_DROPDOWN_NAVIGATE, CM_OPEN_DROPDOWN, CM_OPEN_LINK,
    CM_QUIT, CM_TILE,
};
use crate::core::{LinkTarget, Position, Rect};
use crate::desktop::Desktop;
use crate::hyperlink::{detect_current, emission_support, HyperlinkMode, HyperlinkSupport};
use crate::menu_bar::MenuBar;
use crate::menu_bar::MenuItem;
use crate::menu_box::MenuBox;
use crate::overlay::{calculate_overlay_bounds, DropDirection, Overlay, OverlayManager};
use crate::status_bar::StatusBar;
use crate::view::{Event, EventKind, View, ViewId};
use crate::window::Window;
use std::any::Any;

/// Application — central orchestrator for a turbo-tui program.
///
/// Manages the top-level view hierarchy and event dispatch:
///
/// ```text
/// ┌─────────────────────────────────────────┐
/// │ MenuBar (row 0)                          │
/// ├─────────────────────────────────────────┤
/// │                                          │
/// │ Desktop (rows 1..n-1)                    │
/// │   ├── Window 1                           │
/// │   ├── Window 2                           │
/// │   └── ...                                │
/// │                                          │
/// ├─────────────────────────────────────────┤
/// │ StatusBar (last row)                    │
/// └─────────────────────────────────────────┘
/// │ OverlayManager (above everything)        │
/// ```
///
/// # Event Dispatch Order
///
/// 1. Overlay (topmost overlay first)
/// 2. `MenuBar` (F10, Alt+letter)
/// 3. `StatusBar` (`PreProcess` — F-keys)
/// 4. Desktop → focused Window → three-phase dispatch
/// 5. Application handles unhandled commands (`CM_QUIT`, `CM_CLOSE`)
/// 6. Process deferred event queue
///
/// # Usage
///
/// ```ignore
/// use turbo_tui::application::Application;
/// use turbo_tui::core::Rect;
/// use turbo_tui::terminal::Terminal;
///
/// let mut app = Application::new(Rect::new(0, 0, 80, 24));
/// // ... add windows, configure menus ...
///
/// let mut terminal = Terminal::new(std::io::stdout(), 80, 24);
///
/// // In your event loop:
/// terminal.draw(|buf| app.draw(&mut turbo_tui::canvas::CellCanvas::new(buf)))?;
/// app.handle_crossterm_event(crossterm::event::read()?);
/// if !app.is_running() { break; }
/// ```
pub struct Application {
    /// Current screen size.
    screen_size: Rect,
    /// Desktop window manager.
    desktop: Desktop,
    /// Optional menu bar (top row).
    menu_bar: Option<MenuBar>,
    /// Optional status bar (bottom row).
    status_bar: Option<StatusBar>,
    /// Overlay manager (menus, tooltips above everything).
    overlay_manager: OverlayManager,
    /// Whether the application is still running.
    running: bool,
    /// Last unhandled command (for the consumer to read).
    last_unhandled_command: Option<CommandId>,
    /// Items to display in a context menu.
    context_menu_items: Vec<MenuItem>,
    /// Last known mouse position (for context menu placement).
    last_mouse_pos: Position,
    /// Origin position where the current drag operation started, if any.
    drag_origin: Option<Position>,
    /// Arbitrary payload data associated with the current drag operation.
    drag_payload: Option<Box<dyn Any>>,
    /// Accumulated dirty rectangle for partial invalidation.
    /// Set to `None` to redraw the full screen.
    dirty_rect: Option<Rect>,
    /// How OSC 8 hyperlink emission is selected.
    hyperlink_mode: HyperlinkMode,
    /// The XTVERSION answer the caller supplied, if any. Kept so later builder
    /// calls can recompute support without losing it.
    xtversion: Option<String>,
    /// Whether turbo-tui assumes the terminal is in mouse-capture mode (1003).
    /// Defaults to `true`; in [`HyperlinkMode::Auto`] this suppresses OSC 8.
    mouse_capture: bool,
    /// Resolved hyperlink capability decision.
    hyperlink_support: HyperlinkSupport,
    /// Currently hovered link target, if any.
    hovered_link: Option<LinkTarget>,
    /// Link target requested via `CM_OPEN_LINK`, awaiting the consumer.
    open_link: Option<LinkTarget>,
}

impl Application {
    /// Create a new application with the given screen size.
    ///
    /// The desktop occupies the full screen initially. Call [`set_menu_bar`] and
    /// [`set_status_bar`] to install those components; the desktop area will be
    /// recalculated automatically.
    ///
    /// [`set_menu_bar`]: Application::set_menu_bar
    /// [`set_status_bar`]: Application::set_status_bar
    #[must_use]
    pub fn new(screen_size: Rect) -> Self {
        let hyperlink_mode = HyperlinkMode::from_env();
        let mouse_capture = true;
        let hyperlink_support = detect_current(hyperlink_mode, None);
        let forced = hyperlink_mode == HyperlinkMode::On;
        let hyperlink_support =
            emission_support(hyperlink_support, hyperlink_mode, mouse_capture, forced);
        Self {
            screen_size,
            desktop: Desktop::new(screen_size),
            menu_bar: None,
            status_bar: None,
            overlay_manager: OverlayManager::new(screen_size.width, screen_size.height),
            running: true,
            last_unhandled_command: None,
            context_menu_items: Vec::new(),
            last_mouse_pos: Position::ORIGIN,
            drag_origin: None,
            drag_payload: None,
            dirty_rect: None,
            hyperlink_mode,
            xtversion: None,
            mouse_capture,
            hyperlink_support,
            hovered_link: None,
            open_link: None,
        }
    }

    // -------------------------------------------------------------------------
    // Hyperlinks
    // -------------------------------------------------------------------------

    /// Selects the hyperlink mode and recomputes support (Builder Lite).
    ///
    /// [`HyperlinkMode::Auto`] stays off while [`mouse_capture`] is active (the
    /// default), because Windows Terminal keeps its link hover decoration on old
    /// cells after a redraw. [`HyperlinkMode::On`] forces OSC 8 emission.
    ///
    /// The application does **not** own the terminal: pass
    /// [`hyperlink_support`](Application::hyperlink_support)'s `enabled` flag to
    /// [`Terminal::set_hyperlinks`](crate::terminal::Terminal::set_hyperlinks).
    ///
    /// [`mouse_capture`]: Application::mouse_capture
    #[must_use]
    pub fn with_hyperlinks(mut self, mode: HyperlinkMode) -> Self {
        self.hyperlink_mode = mode;
        self.recompute_hyperlink_support();
        self
    }

    /// Recomputes hyperlink support using an already-collected XTVERSION answer
    /// (Builder Lite).
    ///
    /// The answer is the reply to `CSI > 0 q`. The active query belongs to the
    /// shared startup query round (see [`crate::hyperlink`]); this method only
    /// consumes an answer the caller has already read. The answer is kept, so
    /// later builder calls do not lose it.
    #[must_use]
    pub fn with_xtversion(mut self, answer: &str) -> Self {
        self.xtversion = Some(answer.to_owned());
        self.recompute_hyperlink_support();
        self
    }

    /// Declares whether terminal mouse capture (mode 1003) is active.
    ///
    /// turbo-tui's windowing model needs mouse events, so this defaults to
    /// `true`. While it is active, [`HyperlinkMode::Auto`] emission is disabled
    /// (Windows Terminal keeps its hyperlink hover decoration on old cells after
    /// a redraw); links keep the theme underline and in-app activation. Pass
    /// `false` for a keyboard-only consumer, or force
    /// [`HyperlinkMode::On`] / `TURBO_TUI_HYPERLINKS=on` to emit anyway.
    #[must_use]
    pub fn with_mouse_capture(mut self, active: bool) -> Self {
        self.mouse_capture = active;
        self.recompute_hyperlink_support();
        self
    }

    /// Returns whether turbo-tui assumes terminal mouse capture is active.
    #[must_use]
    pub const fn mouse_capture(&self) -> bool {
        self.mouse_capture
    }

    /// Returns the selected hyperlink mode.
    #[must_use]
    pub const fn hyperlink_mode(&self) -> HyperlinkMode {
        self.hyperlink_mode
    }

    /// Returns the resolved hyperlink capability decision.
    #[must_use]
    pub const fn hyperlink_support(&self) -> &HyperlinkSupport {
        &self.hyperlink_support
    }

    /// Re-detects support and applies the mouse-capture emission policy.
    fn recompute_hyperlink_support(&mut self) {
        let detected = detect_current(self.hyperlink_mode, self.xtversion.as_deref());
        let forced = self.hyperlink_mode == HyperlinkMode::On
            || (self.hyperlink_mode == HyperlinkMode::Auto
                && HyperlinkMode::from_env() == HyperlinkMode::On);
        self.hyperlink_support =
            emission_support(detected, self.hyperlink_mode, self.mouse_capture, forced);
    }

    // -------------------------------------------------------------------------
    // Link interaction
    // -------------------------------------------------------------------------

    /// Returns the link target the mouse is currently hovering over, if any.
    #[must_use]
    pub fn hovered_link(&self) -> Option<&LinkTarget> {
        self.hovered_link.as_ref()
    }

    /// Takes the link target requested via `CM_OPEN_LINK`.
    ///
    /// Returns the target and clears it. Consumers should call this after
    /// [`handle_crossterm_events`](Application::handle_crossterm_events) and
    /// open the returned target.
    #[must_use]
    pub fn take_open_link(&mut self) -> Option<LinkTarget> {
        self.open_link.take()
    }

    /// Sets the status bar hint text.
    ///
    /// The hint is drawn right-aligned on the status bar. Does nothing when no
    /// status bar is installed.
    pub fn set_status_hint(&mut self, hint: Option<String>) {
        if let Some(ref mut status_bar) = self.status_bar {
            status_bar.set_hint(hint);
        }
    }

    /// Returns the current status bar hint text, if a status bar is installed.
    #[must_use]
    pub fn status_hint(&self) -> Option<&str> {
        self.status_bar.as_ref().and_then(StatusBar::hint)
    }

    // -------------------------------------------------------------------------
    // Running state
    // -------------------------------------------------------------------------

    /// Check if the application is still running.
    ///
    /// Returns `false` after [`quit`] is called or a `CM_QUIT` command is
    /// dispatched.
    ///
    /// [`quit`]: Application::quit
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Stop the application — the next [`is_running`] check will return `false`.
    ///
    /// [`is_running`]: Application::is_running
    pub fn quit(&mut self) {
        self.running = false;
    }

    /// Invalidate a rectangle for redrawing.
    ///
    /// Unions the given `rect` with any existing dirty rectangle so that
    /// the combined area will be redrawn on the next call to [`draw`].
    /// Call this when a region of the screen has changed and needs repainting.
    ///
    /// [`draw`]: Application::draw
    pub fn invalidate_rect(&mut self, rect: Rect) {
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

    /// Invalidate the rectangles of views that were marked dirty by a deferred
    /// data update.
    ///
    /// Walks every window's interior children, takes their pending
    /// [`View::take_dirty_rect`] and unions the results into the application
    /// dirty region. A live chart update therefore repaints only the chart
    /// rectangle, not the whole screen or unrelated windows.
    ///
    /// Data widgets placed directly on the desktop (not inside a window) are
    /// not part of a window interior and are skipped; call
    /// [`invalidate_rect`](Application::invalidate_rect) yourself for those.
    pub fn invalidate_dirty_views(&mut self) {
        let mut dirty = Vec::new();
        let window_count = self.desktop.windows().child_count();
        for index in 0..window_count {
            let Some(window_view) = self.desktop.windows_mut().child_at_mut(index) else {
                continue;
            };
            let Some(window) = window_view.as_any_mut().downcast_mut::<Window>() else {
                continue;
            };
            let child_count = window.interior().child_count();
            for child_index in 0..child_count {
                let Some(child) = window.interior_mut().child_at_mut(child_index) else {
                    continue;
                };
                if let Some(rect) = child.take_dirty_rect() {
                    dirty.push(rect);
                }
            }
        }
        for rect in dirty {
            self.invalidate_rect(rect);
        }
    }

    /// The application's screen rectangle.
    #[must_use]
    pub fn screen_size(&self) -> Rect {
        self.screen_size
    }

    /// Invalidates only the region an input event can affect.
    ///
    /// Keyboard events affect the focused window; mouse events affect the
    /// topmost window under the pointer. Resize and every other event may
    /// change the whole layout and fall back to the full screen. This is the
    /// *additional* region for events whose views do not mark themselves
    /// dirty; [`dispatch`](Application::dispatch) still unions the rectangles
    /// of views that do.
    pub fn invalidate_event_region(&mut self, event: &Event) {
        let rect = match &event.kind {
            EventKind::Key(_) => self.focused_window_rect().unwrap_or(self.screen_size),
            EventKind::Mouse(mouse) => self
                .topmost_window_at(Position::new(mouse.column, mouse.row))
                .unwrap_or(self.screen_size),
            _ => self.screen_size,
        };
        self.invalidate_rect(rect);
    }

    /// Bounds of the focused window, if any.
    fn focused_window_rect(&self) -> Option<Rect> {
        let windows = self.desktop.windows();
        let index = windows.focused_index()?;
        windows.child_at(index).map(View::bounds)
    }

    /// Bounds of the front-most window containing `position`, if any.
    fn topmost_window_at(&self, position: Position) -> Option<Rect> {
        self.desktop
            .windows()
            .children()
            .iter()
            .rev()
            .find(|view| view.bounds().contains(position))
            .map(|view| view.bounds())
    }

    /// Take the last unhandled command, if any.
    ///
    /// Returns the command ID and clears it. This allows the consumer
    /// to handle custom commands that the library doesn't know about.
    ///
    /// # Example
    ///
    /// ```ignore
    /// app.handle_crossterm_event(&event);
    /// if let Some(cmd) = app.take_unhandled_command() {
    ///     match cmd {
    ///         MY_CUSTOM_COMMAND => { /* handle it */ }
    ///         _ => {}
    ///     }
    /// }
    /// ```
    #[must_use]
    pub fn take_unhandled_command(&mut self) -> Option<CommandId> {
        self.last_unhandled_command.take()
    }

    // -------------------------------------------------------------------------
    // Component access
    // -------------------------------------------------------------------------

    /// Get an immutable reference to the desktop.
    #[must_use]
    pub fn desktop(&self) -> &Desktop {
        &self.desktop
    }

    /// Get a mutable reference to the desktop.
    pub fn desktop_mut(&mut self) -> &mut Desktop {
        &mut self.desktop
    }

    /// Get an immutable reference to the menu bar, if installed.
    #[must_use]
    pub fn menu_bar(&self) -> Option<&MenuBar> {
        self.menu_bar.as_ref()
    }

    /// Get a mutable reference to the menu bar, if installed.
    pub fn menu_bar_mut(&mut self) -> Option<&mut MenuBar> {
        self.menu_bar.as_mut()
    }

    /// Get an immutable reference to the status bar, if installed.
    #[must_use]
    pub fn status_bar(&self) -> Option<&StatusBar> {
        self.status_bar.as_ref()
    }

    /// Get a mutable reference to the status bar, if installed.
    pub fn status_bar_mut(&mut self) -> Option<&mut StatusBar> {
        self.status_bar.as_mut()
    }

    /// Get an immutable reference to the overlay manager.
    #[must_use]
    pub fn overlay_manager(&self) -> &OverlayManager {
        &self.overlay_manager
    }

    /// Get a mutable reference to the overlay manager.
    pub fn overlay_manager_mut(&mut self) -> &mut OverlayManager {
        &mut self.overlay_manager
    }

    // -------------------------------------------------------------------------
    // Setup
    // -------------------------------------------------------------------------

    /// Install a menu bar.
    ///
    /// Recalculates the desktop area so the desktop starts below row 0.
    pub fn set_menu_bar(&mut self, menu_bar: MenuBar) {
        self.menu_bar = Some(menu_bar);
        self.recalculate_layout();
        self.invalidate_rect(self.screen_size);
    }

    /// Install a status bar.
    ///
    /// Recalculates the desktop area so the desktop ends above the last row.
    pub fn set_status_bar(&mut self, status_bar: StatusBar) {
        self.status_bar = Some(status_bar);
        self.recalculate_layout();
        self.invalidate_rect(self.screen_size);
    }

    /// Add a window to the desktop and return its [`ViewId`].
    ///
    /// Convenience wrapper around [`Desktop::add_window`].
    pub fn add_window(&mut self, window: Window) -> ViewId {
        let bounds = window.bounds();
        let id = self.desktop.add_window(window);
        self.invalidate_rect(bounds);
        id
    }

    /// Close a window by its [`ViewId`].
    ///
    /// Convenience wrapper around [`Desktop::close_window`].
    pub fn close_window(&mut self, id: ViewId) {
        // We invalidate the full screen since we don't know the exact bounds
        // of the window being closed without iterating children
        self.desktop.close_window(id);
        self.invalidate_rect(self.screen_size);
    }

    // -------------------------------------------------------------------------
    // Screen resize
    // -------------------------------------------------------------------------

    /// Update the screen size and recalculate all component layouts.
    pub fn resize(&mut self, width: u16, height: u16) {
        self.screen_size = Rect::new(0, 0, width, height);
        self.overlay_manager.set_screen_size(width, height);
        self.recalculate_layout();
        self.invalidate_rect(self.screen_size);
    }

    // -------------------------------------------------------------------------
    // Cursor
    // -------------------------------------------------------------------------

    /// Cursor style to apply to the terminal for the current frame.
    ///
    /// Theme shape/blink, overridden by the focused view's `cursor_shape()`
    /// when no overlay is active.
    #[must_use]
    pub fn cursor_style(&self) -> crate::cursor::CursorStyle {
        let style = crate::theme::with_current(crate::theme::Theme::cursor_style);
        let shape = if self.overlay_manager.is_empty() {
            self.desktop.cursor_shape()
        } else {
            None
        };
        shape.map_or(style, |shape| style.with_shape(shape))
    }

    // -------------------------------------------------------------------------
    // Drawing
    // -------------------------------------------------------------------------

    /// Draw the application into a buffer, clipping to dirty regions.
    ///
    /// Rendering order (back to front):
    /// 1. Desktop (background + windows)
    /// 2. `MenuBar`
    /// 3. `StatusBar`
    /// 4. Overlays
    ///
    /// Only the currently dirty rectangle (tracked via [`invalidate_rect`]) is
    /// redrawn. If no dirty rectangle has been explicitly set, the entire screen
    /// area is drawn.
    ///
    /// After drawing, the dirty rectangle is cleared so the next draw call will
    /// be a full redraw unless a new region is invalidated.
    ///
    /// Returns the cursor position to show, if any. This is the focused child's
    /// cursor when no overlay is active, otherwise `None`.
    ///
    /// [`invalidate_rect`]: Application::invalidate_rect
    pub fn draw(&mut self, canvas: &mut dyn Canvas) -> Option<crate::core::Position> {
        let area = canvas.area();
        // Use the accumulated dirty rect, or fall back to full area. Canvases
        // that need complete layers (the recording canvas) always get the
        // full area, because a client replaces whole layers.
        let clip = if canvas.requires_full_frame() {
            area
        } else {
            self.dirty_rect.unwrap_or(area)
        };

        // Collect cursor position before dispatching draws
        let cursor_pos: Option<Position> = if self.overlay_manager.is_empty() {
            self.desktop.cursor_position()
        } else {
            None
        };

        // 1. Desktop (background + windows) — clipped to dirty region
        self.desktop.draw(canvas, clip);

        // 2. Menu bar (top row) — clipped to dirty region
        if let Some(ref mb) = self.menu_bar {
            canvas.begin_layer(
                mb.id(),
                crate::core::LayerOrigin::new(mb.bounds().as_position(), mb.pixel_offset()),
            );
            mb.draw(canvas, clip);
            canvas.end_layer();
        }

        // 3. Status bar (bottom row) — clipped to dirty region
        if let Some(ref sl) = self.status_bar {
            canvas.begin_layer(
                sl.id(),
                crate::core::LayerOrigin::new(sl.bounds().as_position(), sl.pixel_offset()),
            );
            sl.draw(canvas, clip);
            canvas.end_layer();
        }
        // 4. Overlays (above everything) — clipped to dirty region
        self.overlay_manager.draw(canvas, clip);

        // 5. Clear dirty rect — everything has been redrawn
        self.dirty_rect = None;

        cursor_pos
    }

    /// Records the current view tree as a Dual UI frame (feature `web`).
    ///
    /// Draws a complete frame into a [`RecordingCanvas`] and attaches the
    /// authoritative window-manager state. The resulting [`Frame`] is the input
    /// of the per-layer diff engine, so the same frame can be published to any
    /// number of clients.
    ///
    /// The recording pass always needs complete layers, so it temporarily
    /// clears the dirty rectangle and restores it afterwards; a web publish
    /// therefore never forces the terminal into a full redraw.
    ///
    /// The recording surface is the full screen, not the desktop area: the menu
    /// and status bars are layers too, so the surface must own their rows
    /// (otherwise both bars are clipped away and the announced desktop size is
    /// short by two rows).
    ///
    /// [`RecordingCanvas`]: crate::web::recording::RecordingCanvas
    /// [`Frame`]: crate::web::protocol::Frame
    #[cfg(feature = "web")]
    pub fn record_frame(
        &mut self,
        base_metric: crate::web::protocol::BaseMetric,
    ) -> crate::web::protocol::Frame {
        let area = self.screen_size;
        let mut canvas = crate::web::recording::RecordingCanvas::new(area, base_metric);
        let dirty = self.dirty_rect;
        let cursor = self.draw(&mut canvas);
        self.dirty_rect = dirty;
        canvas.finish(self.wm_state(), cursor)
    }

    /// Collects the window-manager state for the Dual UI protocol.
    #[cfg(feature = "web")]
    fn wm_state(&self) -> crate::web::protocol::WmState {
        use crate::view::{SF_MINIMIZED, SF_MODAL};

        let focused = self.desktop.windows().focused_index();
        let mut windows = Vec::new();
        for (index, child) in self.desktop.windows().children().iter().enumerate() {
            let state = child.state();
            let (title, minimized, maximized) = if let Some(window) =
                child.as_any().downcast_ref::<crate::window::Window>()
            {
                (
                    window.title().to_owned(),
                    window.is_minimized(),
                    window.is_zoomed(),
                )
            } else if let Some(dialog) = child.as_any().downcast_ref::<crate::dialog::Dialog>() {
                (dialog.title().to_owned(), false, false)
            } else {
                (String::new(), state & SF_MINIMIZED != 0, false)
            };
            windows.push(crate::web::protocol::WindowState {
                id: child.id().as_usize() as u64,
                title,
                bounds: child.bounds().into(),
                offset: child.pixel_offset().into(),
                z: u16::try_from(index.min(u16::MAX as usize)).unwrap_or(u16::MAX),
                state: if minimized {
                    crate::web::protocol::WindowMode::Minimized
                } else if maximized {
                    crate::web::protocol::WindowMode::Maximized
                } else {
                    crate::web::protocol::WindowMode::Normal
                },
                focused: focused == Some(index),
                modal: state & SF_MODAL != 0,
                parent: None,
            });
        }
        crate::web::protocol::WmState {
            windows,
            focus: focused
                .map(|index| self.desktop.windows().children()[index].id().as_usize() as u64),
            controller: None,
        }
    }

    // -------------------------------------------------------------------------
    // Event handling
    // -------------------------------------------------------------------------

    /// Handle a single raw crossterm event.
    ///
    /// Converts the crossterm event to a turbo-tui [`Event`] and dispatches it
    /// through the view hierarchy.
    ///
    /// - Key events: only `KeyEventKind::Press` is processed.
    /// - Mouse events: forwarded as-is.
    /// - Resize events: calls [`resize`] then broadcasts a resize event.
    /// - All other events (`FocusGained`, `FocusLost`, Paste): ignored.
    ///
    /// For a burst of already-queued events (e.g. fast mouse motion) prefer
    /// [`handle_crossterm_events`](Application::handle_crossterm_events), which
    /// coalesces motion events and lets the caller draw a single frame.
    ///
    /// [`resize`]: Application::resize
    pub fn handle_crossterm_event(&mut self, ct_event: &crossterm::event::Event) {
        // Clear any previous unhandled command
        self.last_unhandled_command = None;
        self.dispatch_crossterm_event(ct_event);
    }

    /// Handle a batch of raw crossterm events in one pass.
    ///
    /// Consecutive mouse motion events (`Moved` / `Drag`) are coalesced with
    /// [`coalesce_mouse_motion_events`], so only the last position of each run
    /// is dispatched. Key, button (`Down` / `Up`), scroll and resize events are
    /// preserved complete and in order.
    ///
    /// Draining the whole pending queue and dispatching it as one batch before
    /// a single redraw prevents drag/resize from trailing behind the cursor
    /// when motion events arrive faster than frames are drawn:
    ///
    /// ```no_run
    /// # use std::time::Duration;
    /// # use crossterm::event;
    /// # fn pump(app: &mut turbo_tui::application::Application) -> std::io::Result<()> {
    /// loop {
    ///     // Block for the first event (frame cap ~60 fps).
    ///     if event::poll(Duration::from_millis(16))? {
    ///         let mut events = vec![event::read()?];
    ///         // Drain everything already queued without blocking.
    ///         while event::poll(Duration::ZERO)? {
    ///             events.push(event::read()?);
    ///         }
    ///         app.handle_crossterm_events(&events);
    ///         // ... draw exactly once here ...
    ///     }
    /// }
    /// # }
    /// ```
    ///
    /// The draw call is omitted above; call [`draw`](Application::draw) once
    /// after the batch.
    pub fn handle_crossterm_events(&mut self, events: &[crossterm::event::Event]) {
        // Clear any previous unhandled command once for the whole batch.
        self.last_unhandled_command = None;
        for ct_event in coalesce_mouse_motion_events(events) {
            self.dispatch_crossterm_event(&ct_event);
        }
    }

    /// Dispatch one raw crossterm event without resetting the unhandled command.
    fn dispatch_crossterm_event(&mut self, ct_event: &crossterm::event::Event) {
        match ct_event {
            crossterm::event::Event::Key(key) => {
                if key.kind == crossterm::event::KeyEventKind::Press {
                    let mut event = Event::key(*key);
                    self.dispatch(&mut event);
                }
                // Always invalidate on key press (changes may occur)
                self.invalidate_rect(self.screen_size);
            }
            crossterm::event::Event::Mouse(mouse) => {
                // Recompute link hover from the current position on every mouse
                // event. Button/drag/up events are hit-tested and may never reach
                // a label the pointer has left, so clear the app-level hover here;
                // a Moved event inside a label re-posts it via the deferred queue.
                self.hovered_link = None;
                let mut event = Event::mouse(*mouse);
                self.dispatch(&mut event);
                self.invalidate_rect(self.screen_size);
            }
            crossterm::event::Event::Resize(w, h) => {
                self.resize(*w, *h);
                let mut event = Event::resize(*w, *h);
                self.dispatch(&mut event);
                // resize() already invalidated, but also add resize event
                self.invalidate_rect(self.screen_size);
            }
            // Ignore FocusGained, FocusLost, Paste
            _ => {}
        }
    }

    /// Dispatch a turbo-tui [`Event`] through the full dispatch chain.
    ///
    /// Dispatch order:
    /// 1. Overlay layer (topmost first)
    /// 2. `MenuBar`
    /// 3. `StatusBar` (`OF_PRE_PROCESS` — intercepts F-keys)
    /// 4. Desktop → focused Window → three-phase dispatch
    /// 5. Application-level command handling (`CM_QUIT`, `CM_CLOSE`)
    /// 6. Deferred event queue processing
    pub fn dispatch(&mut self, event: &mut Event) {
        // Link events are owned by the Application and never reach the views.
        if self.handle_link_event(event) {
            return;
        }

        // 1. Overlay layer — if it consumed the event, stop here
        if self.overlay_manager.handle_event(event) && event.is_cleared() {
            self.process_deferred(event);
            return;
        }

        // 2. Menu bar
        if !event.is_cleared() {
            if let Some(ref mut mb) = self.menu_bar {
                mb.handle_event(event);
            }
        }

        // 3. Status line (OF_PRE_PROCESS — intercepts F-keys before desktop)
        if !event.is_cleared() {
            if let Some(ref mut sl) = self.status_bar {
                sl.handle_event(event);
            }
        }

        // 4. Desktop (three-phase dispatch through focused window)
        if !event.is_cleared() {
            self.desktop.handle_event(event);
        }

        // 5. Application-level command handling
        if !event.is_cleared() {
            self.handle_application_commands(event);
        }

        // 6. Deferred event queue
        self.process_deferred(event);

        // 7. Data widgets mark themselves dirty; repaint only their rectangles.
        self.invalidate_dirty_views();
    }

    // -------------------------------------------------------------------------
    // Private helpers
    // -------------------------------------------------------------------------

    /// Handles link hover/activation events owned by the Application.
    ///
    /// Returns `true` when the event was a link event and has been consumed;
    /// views never see these events.
    fn handle_link_event(&mut self, event: &mut Event) -> bool {
        match &event.kind {
            EventKind::LinkHover(target) => {
                self.hovered_link.clone_from(target);
                event.handled = true;
                true
            }
            EventKind::LinkActivate(target) => {
                self.open_link = Some(target.clone());
                self.last_unhandled_command = Some(CM_OPEN_LINK);
                event.handled = true;
                true
            }
            _ => false,
        }
    }

    /// Handle dropdown orchestration commands.
    ///
    /// These commands are posted as deferred events by `HorizontalBar` and
    /// `MenuBox` to coordinate overlay lifecycle:
    /// - `CM_OPEN_DROPDOWN` → create a `MenuBox` overlay
    /// - `CM_DROPDOWN_CLOSED` → dismiss the overlay and reset bar state
    /// - `CM_DROPDOWN_NAVIGATE` → close current, open adjacent dropdown
    fn handle_dropdown_commands(&mut self, event: &mut Event) {
        let EventKind::Command(cmd) = event.kind else {
            return;
        };

        match cmd {
            CM_OPEN_DROPDOWN => {
                self.handle_open_dropdown(event);
            }
            CM_DROPDOWN_CLOSED => {
                self.handle_close_dropdown(event);
            }
            CM_DROPDOWN_NAVIGATE => {
                self.handle_navigate_dropdown(event);
            }
            _ => {}
        }
    }

    /// Create a `MenuBox` overlay for the pending dropdown.
    fn handle_open_dropdown(&mut self, event: &mut Event) {
        // Invalidate the area where the dropdown will appear
        self.invalidate_rect(self.screen_size);
        // Try menu bar first, then status line
        let bar_data = if let Some(ref mut mb) = self.menu_bar {
            if let Some(idx) = mb.take_pending_dropdown() {
                if let (Some(items), Some(anchor)) =
                    (mb.dropdown_items_for(idx), mb.dropdown_anchor(idx))
                {
                    Some((mb.id(), items.to_vec(), anchor, mb.drop_direction()))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let bar_data = if bar_data.is_none() {
            if let Some(ref mut sl) = self.status_bar {
                if let Some(idx) = sl.take_pending_dropdown() {
                    if let (Some(items), Some(anchor)) =
                        (sl.dropdown_items_for(idx), sl.dropdown_anchor(idx))
                    {
                        Some((sl.id(), items.to_vec(), anchor, sl.drop_direction()))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            bar_data
        };

        let Some((bar_id, items, anchor, direction)) = bar_data else {
            return;
        };

        // Remove any existing overlay from this bar
        self.overlay_manager.pop_by_owner(bar_id);

        // Calculate MenuBox bounds and adjust for screen overflow
        let menu_bounds = MenuBox::calculate_bounds(anchor.0, anchor.1, &items);
        let screen = Rect::new(0, 0, self.screen_size.width, self.screen_size.height);

        let (overlay_rect, _actual_dir) = calculate_overlay_bounds(
            anchor,
            (menu_bounds.width, menu_bounds.height),
            screen,
            direction,
        );

        // Create MenuBox with owner so it emits commands through the event system
        let menu_box = MenuBox::new(overlay_rect, items).with_owner(bar_id);

        self.overlay_manager.push(Overlay {
            view: Box::new(menu_box),
            owner_id: bar_id,
            dismiss_on_outside_click: true,
            dismiss_on_escape: true,
        });

        event.clear();
    }

    /// Close the dropdown overlay and reset the owning bar state.
    fn handle_close_dropdown(&mut self, event: &mut Event) {
        // Close overlays owned by menu bar
        if let Some(ref mb) = self.menu_bar {
            let id = mb.id();
            self.overlay_manager.pop_by_owner(id);
        }
        // Close overlays owned by status bar
        if let Some(ref sl) = self.status_bar {
            let id = sl.id();
            self.overlay_manager.pop_by_owner(id);
        }
        // Reset bar states
        if let Some(ref mut mb) = self.menu_bar {
            mb.close();
        }
        if let Some(ref mut sl) = self.status_bar {
            sl.close();
        }
        self.invalidate_rect(self.screen_size);
        event.clear();
    }

    /// Navigate to the adjacent dropdown (Left/Right arrow in open menu).
    fn handle_navigate_dropdown(&mut self, event: &mut Event) {
        self.invalidate_rect(self.screen_size);
        // Determine which bar owns the current overlay and read navigate direction
        // before popping (direction is stored in the MenuBox overlay).
        let menu_bar_owner = self.menu_bar.as_ref().and_then(|mb| {
            if self.overlay_manager.has_overlay_for(mb.id()) {
                Some(mb.id())
            } else {
                None
            }
        });

        if let Some(owner_id) = menu_bar_owner {
            let delta = self.read_navigate_direction_from_overlay(owner_id);
            self.overlay_manager.pop_by_owner(owner_id);
            if let Some(ref mut mb) = self.menu_bar {
                mb.navigate_dropdown(delta, event);
            }
        } else {
            let status_bar_owner = self.status_bar.as_ref().and_then(|sl| {
                if self.overlay_manager.has_overlay_for(sl.id()) {
                    Some(sl.id())
                } else {
                    None
                }
            });
            if let Some(owner_id) = status_bar_owner {
                let delta = self.read_navigate_direction_from_overlay(owner_id);
                self.overlay_manager.pop_by_owner(owner_id);
                if let Some(ref mut sl) = self.status_bar {
                    sl.navigate_dropdown(delta, event);
                }
            }
        }
        event.clear();
    }

    /// Read the navigate direction from the `MenuBox` overlay owned by `owner_id`.
    ///
    /// Downcasts the overlay view to `MenuBox` and returns its stored direction,
    /// defaulting to `1` (right) if not found.
    fn read_navigate_direction_from_overlay(&self, owner_id: ViewId) -> isize {
        for overlay in self.overlay_manager.overlays_iter() {
            if overlay.owner_id == owner_id {
                if let Some(menu_box) = overlay.view.as_any().downcast_ref::<MenuBox>() {
                    return menu_box.navigate_direction().unwrap_or(1);
                }
            }
        }
        1
    }

    /// Open a context menu overlay at the last known mouse position.
    ///
    /// Creates a `MenuBox` positioned at `self.last_mouse_pos` with the items
    /// previously set via [`set_context_menu_items`]. If no items have been set,
    /// this is a no-op.
    ///
    /// [`set_context_menu_items`]: Application::set_context_menu_items
    fn handle_context_menu(&mut self) {
        if self.context_menu_items.is_empty() {
            return;
        }

        self.invalidate_rect(self.screen_size);
        let items = self.context_menu_items.clone();
        let menu_bounds =
            MenuBox::calculate_bounds(self.last_mouse_pos.x, self.last_mouse_pos.y, &items);
        let screen = Rect::new(0, 0, self.screen_size.width, self.screen_size.height);

        let (overlay_rect, _actual_dir) = calculate_overlay_bounds(
            (self.last_mouse_pos.x, self.last_mouse_pos.y),
            (menu_bounds.width, menu_bounds.height),
            screen,
            DropDirection::Down,
        );

        let menu_box = MenuBox::new(overlay_rect, items);

        self.overlay_manager.push(Overlay {
            view: Box::new(menu_box),
            owner_id: ViewId::new(),
            dismiss_on_outside_click: true,
            dismiss_on_escape: true,
        });
    }

    /// Handle application-level commands.
    ///
    /// Currently handles:
    /// - `CM_QUIT` → sets `running = false`
    /// - `CM_CLOSE` → closes the currently focused window on the desktop
    fn handle_application_commands(&mut self, event: &mut Event) {
        if let EventKind::Command(cmd) = event.kind {
            match cmd {
                CM_QUIT => {
                    self.running = false;
                    event.clear();
                }
                CM_CLOSE => {
                    // Close the focused window on the desktop
                    if let Some(focused_idx) = self.desktop.windows().focused_index() {
                        if let Some(child) = self.desktop.windows().child_at(focused_idx) {
                            let id = child.id();
                            let old_bounds = child.bounds();
                            self.desktop.close_window(id);
                            // Invalidate the area the window occupied
                            self.invalidate_rect(old_bounds);
                            event.clear();
                        }
                    }
                }
                CM_OPEN_DROPDOWN | CM_DROPDOWN_CLOSED | CM_DROPDOWN_NAVIGATE => {
                    self.handle_dropdown_commands(event);
                }
                CM_CLOSE_ALL => {
                    self.desktop.close_all_windows();
                    self.invalidate_rect(self.screen_size);
                    event.clear();
                }
                CM_TILE => {
                    self.desktop.tile();
                    self.invalidate_rect(self.screen_size);
                    event.clear();
                }
                CM_CASCADE => {
                    self.desktop.cascade();
                    self.invalidate_rect(self.screen_size);
                    event.clear();
                }
                CM_CONTEXT_MENU => {
                    self.handle_context_menu();
                    event.clear();
                }
                CM_DRAG_START => {
                    // Store the origin at the current mouse position.
                    // The view that initiated the drag may also call
                    // start_drag() to attach payload data.
                    self.drag_origin = Some(self.last_mouse_pos);
                    event.clear();
                }
                CM_DRAG_MOVE => {
                    // Drag in progress — the origin is already set.
                    // Drop targets can check `is_dragging()` / `drag_payload()`
                    // to react to the drag entering their area.
                    self.invalidate_rect(self.screen_size);
                    event.clear();
                }
                CM_DRAG_END => {
                    // Clear all drag state.
                    self.drag_origin = None;
                    self.drag_payload = None;
                    self.invalidate_rect(self.screen_size);
                    event.clear();
                }
                other => {
                    // Unknown command — store for consumer to handle
                    self.last_unhandled_command = Some(other);
                }
            }
        }
    }

    /// Process the deferred event queue.
    ///
    /// After the main dispatch cycle, any [`Event::post`]ed deferred events are
    /// dispatched in order. The loop repeats until the queue is empty or the
    /// safety limit of 100 iterations is reached (prevents infinite loops from
    /// views that keep posting new events).
    fn process_deferred(&mut self, event: &mut Event) {
        let mut iterations: u32 = 100;
        while !event.deferred.is_empty() && iterations > 0 {
            let deferred: Vec<Event> = event.deferred.drain(..).collect();
            for mut def in deferred {
                self.dispatch_single(&mut def);
                // Carry any further deferred events back onto the queue
                event.deferred.append(&mut def.deferred);
            }
            iterations -= 1;
        }
    }

    /// Dispatch a single event through the chain **without** deferred processing.
    ///
    /// Used internally by [`process_deferred`] to avoid recursive deferred
    /// dispatch.
    ///
    /// [`process_deferred`]: Application::process_deferred
    fn dispatch_single(&mut self, event: &mut Event) {
        // Link events are owned by the Application and never reach the views.
        if self.handle_link_event(event) {
            return;
        }

        // 1. Overlay
        if self.overlay_manager.handle_event(event) && event.is_cleared() {
            return;
        }

        // 2. Menu bar
        if !event.is_cleared() {
            if let Some(ref mut mb) = self.menu_bar {
                mb.handle_event(event);
            }
        }

        // 2. Status line
        if !event.is_cleared() {
            if let Some(ref mut sl) = self.status_bar {
                sl.handle_event(event);
            }
        }

        // 4. Desktop
        if !event.is_cleared() {
            self.desktop.handle_event(event);
        }

        // 5. Application-level commands
        if !event.is_cleared() {
            self.handle_application_commands(event);
        }
    }

    /// Recalculate the bounds of all components based on `screen_size` and the
    /// presence of a menu bar / status line.
    ///
    /// - `MenuBar`  → row 0, full width
    /// - `StatusBar` → last row, full width
    /// - Desktop  → everything in between
    fn recalculate_layout(&mut self) {
        let s = self.screen_size;
        let mut desktop_y = s.y;
        let mut desktop_h = s.height;

        // Menu bar takes the top row
        if let Some(ref mut mb) = self.menu_bar {
            mb.set_bounds(Rect::new(s.x, s.y, s.width, 1));
            desktop_y = desktop_y.saturating_add(1);
            desktop_h = desktop_h.saturating_sub(1);
        }

        // StatusBar takes the bottom row
        if let Some(ref mut sl) = self.status_bar {
            desktop_h = desktop_h.saturating_sub(1);
            let status_y = s.y.saturating_add(s.height).saturating_sub(1);
            sl.set_bounds(Rect::new(s.x, status_y, s.width, 1));
        }

        // Desktop occupies the remaining area
        self.desktop
            .set_bounds(Rect::new(s.x, desktop_y, s.width, desktop_h));
    }
}

// ============================================================================
// Event coalescing
// ============================================================================

/// Coalesce consecutive mouse motion events into a single event per run.
///
/// Any maximal run of consecutive events of the same kind that are either
/// [`MouseEventKind::Moved`] or [`MouseEventKind::Drag`] is reduced to its last
/// event, so only the most recent cursor position is dispatched. Every other
/// event — keys, button [`MouseEventKind::Down`] / [`MouseEventKind::Up`],
/// scroll and resize — is preserved unchanged and keeps its position, splitting
/// motion runs.
///
/// This is a pure function: it performs no I/O and does not touch the terminal,
/// which makes it unit-testable without a real event source.
///
/// [`MouseEventKind::Moved`]: crossterm::event::MouseEventKind::Moved
/// [`MouseEventKind::Drag`]: crossterm::event::MouseEventKind::Drag
/// [`MouseEventKind::Down`]: crossterm::event::MouseEventKind::Down
/// [`MouseEventKind::Up`]: crossterm::event::MouseEventKind::Up
#[must_use]
pub fn coalesce_mouse_motion_events(
    events: &[crossterm::event::Event],
) -> Vec<crossterm::event::Event> {
    let mut coalesced: Vec<crossterm::event::Event> = Vec::with_capacity(events.len());
    for ev in events {
        if let Some(kind) = motion_kind(ev) {
            if let Some(last) = coalesced.last_mut() {
                if motion_kind(last) == Some(kind) {
                    *last = ev.clone();
                    continue;
                }
            }
        }
        coalesced.push(ev.clone());
    }
    coalesced
}

/// Return the kind of a mouse motion event, or `None` for anything else.
fn motion_kind(ev: &crossterm::event::Event) -> Option<crossterm::event::MouseEventKind> {
    match ev {
        crossterm::event::Event::Mouse(mouse)
            if matches!(
                mouse.kind,
                crossterm::event::MouseEventKind::Moved | crossterm::event::MouseEventKind::Drag(_)
            ) =>
        {
            Some(mouse.kind)
        }
        _ => None,
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{
        CM_CASCADE, CM_CLOSE, CM_CLOSE_ALL, CM_DROPDOWN_CLOSED, CM_OPEN_DROPDOWN, CM_OPEN_LINK,
        CM_QUIT, CM_TILE,
    };
    use crate::core::{Link, LinkTarget, Position, Rect};
    use crate::link_label::LinkLabel;
    use crate::view::{Event, EventKind};
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    fn screen() -> Rect {
        Rect::new(0, 0, 80, 24)
    }

    fn ct_mouse(
        column: u16,
        row: u16,
        kind: MouseEventKind,
        modifiers: KeyModifiers,
    ) -> crossterm::event::Event {
        crossterm::event::Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers,
        })
    }

    /// Builds an application with a window whose first `LinkLabel` sits at the
    /// absolute position `(2, 2)`.
    fn app_with_window_link(target: LinkTarget) -> Application {
        let mut app = Application::new(screen());
        let mut window = Window::new(Rect::new(0, 0, 20, 8), "Links");
        window.add(Box::new(LinkLabel::new(
            Rect::new(1, 1, 10, 1),
            "example",
            Link::new(target),
        )));
        app.add_window(window);
        app
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_new() {
        let app = Application::new(screen());
        assert!(app.is_running(), "new application must be running");
        assert_eq!(app.desktop().window_count(), 0, "desktop starts empty");
        assert!(app.menu_bar().is_none(), "no menu bar by default");
        assert!(app.status_bar().is_none(), "no status bar by default");
        assert!(app.overlay_manager().is_empty(), "no overlays by default");
        assert!(app.hovered_link().is_none(), "no hovered link by default");
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_link_activate_sets_open_link_and_command() {
        let mut app = Application::new(screen());
        let target = LinkTarget::Url("https://example.com".to_owned());

        let mut event = Event::link_activate(target.clone());
        app.dispatch(&mut event);

        assert!(event.handled, "link activation must be handled");
        assert_eq!(app.take_open_link(), Some(target));
        assert_eq!(
            app.take_unhandled_command(),
            Some(CM_OPEN_LINK),
            "activation must surface CM_OPEN_LINK"
        );
        assert!(app.take_open_link().is_none(), "taking clears the target");
    }

    #[test]
    fn test_application_link_hover_set_and_clear() {
        let mut app = Application::new(screen());
        let target = LinkTarget::IssueRef {
            repo: None,
            number: 54,
        };

        let mut hover = Event::link_hover(Some(target.clone()));
        app.dispatch(&mut hover);
        assert_eq!(app.hovered_link(), Some(&target));
        assert!(hover.handled);

        let mut clear = Event::link_hover(None);
        app.dispatch(&mut clear);
        assert!(app.hovered_link().is_none());
        assert!(clear.handled);
    }

    #[test]
    fn test_application_status_hint_set_and_clear() {
        use crate::status_bar::status_bar_from_items;

        let mut app = Application::new(screen());
        // Without a status bar the hint is dropped.
        app.set_status_hint(Some("ignored".to_owned()));
        assert!(app.status_hint().is_none());

        app.set_status_bar(status_bar_from_items(screen(), vec![]));
        app.set_status_hint(Some("hovered".to_owned()));
        assert_eq!(app.status_hint(), Some("hovered"));

        app.set_status_hint(None);
        assert!(app.status_hint().is_none());
    }

    #[test]
    fn test_application_hover_follows_mouse_through_window() {
        let target = LinkTarget::Url("https://example.com".to_owned());
        let mut app = app_with_window_link(target.clone());

        // Move onto the label (interior origin (1,1) + child offset (1,1)).
        app.handle_crossterm_events(&[ct_mouse(2, 2, MouseEventKind::Moved, KeyModifiers::NONE)]);
        assert_eq!(app.hovered_link(), Some(&target));

        // Move far outside the window and every label.
        app.handle_crossterm_events(&[ct_mouse(60, 20, MouseEventKind::Moved, KeyModifiers::NONE)]);
        assert!(
            app.hovered_link().is_none(),
            "leaving all labels must clear the hover"
        );
    }

    #[test]
    fn test_application_hover_batch_ends_outside_labels() {
        let target = LinkTarget::Url("https://example.com".to_owned());
        let mut app = app_with_window_link(target);

        // Inside then outside in one batch: coalescing keeps the last move, so
        // the batch must end with no hover.
        app.handle_crossterm_events(&[
            ct_mouse(2, 2, MouseEventKind::Moved, KeyModifiers::NONE),
            ct_mouse(60, 20, MouseEventKind::Moved, KeyModifiers::NONE),
        ]);

        assert!(app.hovered_link().is_none());
    }

    #[test]
    fn test_application_ctrl_click_link_activates_through_window() {
        let target = LinkTarget::Url("https://example.com".to_owned());
        let mut app = app_with_window_link(target.clone());

        app.handle_crossterm_events(&[ct_mouse(
            2,
            2,
            MouseEventKind::Down(MouseButton::Left),
            KeyModifiers::CONTROL,
        )]);

        assert_eq!(app.take_open_link(), Some(target));
        assert_eq!(
            app.take_unhandled_command(),
            Some(CM_OPEN_LINK),
            "activation must surface CM_OPEN_LINK"
        );
    }

    #[test]
    fn test_application_plain_click_link_activates_through_window() {
        let target = LinkTarget::Url("https://example.com".to_owned());
        let mut app = app_with_window_link(target.clone());

        app.handle_crossterm_events(&[ct_mouse(
            2,
            2,
            MouseEventKind::Down(MouseButton::Left),
            KeyModifiers::NONE,
        )]);

        assert_eq!(
            app.take_open_link(),
            Some(target),
            "a plain click must activate the link"
        );
        assert_eq!(
            app.take_unhandled_command(),
            Some(CM_OPEN_LINK),
            "activation must surface CM_OPEN_LINK"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_quit() {
        let mut app = Application::new(screen());
        assert!(app.is_running());
        app.quit();
        assert!(!app.is_running(), "quit() must stop the application");
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_cm_quit() {
        let mut app = Application::new(screen());
        assert!(app.is_running());

        let mut event = Event::command(CM_QUIT);
        app.dispatch(&mut event);

        assert!(!app.is_running(), "CM_QUIT must stop the application");
        assert!(event.is_cleared(), "CM_QUIT event must be consumed");
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_add_window() {
        let mut app = Application::new(screen());
        assert_eq!(app.desktop().window_count(), 0);

        let window = Window::new(Rect::new(5, 5, 30, 10), "Test");
        let _id = app.add_window(window);

        assert_eq!(
            app.desktop().window_count(),
            1,
            "add_window delegates to desktop"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_close_window() {
        let mut app = Application::new(screen());
        let window = Window::new(Rect::new(5, 5, 30, 10), "Test");
        let id = app.add_window(window);
        assert_eq!(app.desktop().window_count(), 1);

        app.close_window(id);
        assert_eq!(
            app.desktop().window_count(),
            0,
            "close_window delegates to desktop"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_resize() {
        let mut app = Application::new(screen());
        app.resize(120, 40);

        // overlay_manager must know the new size
        assert_eq!(
            app.overlay_manager().screen_size(),
            (120, 40),
            "overlay manager must reflect new screen size"
        );

        // desktop bounds must fit within new size
        let db = app.desktop().bounds();
        assert!(db.width <= 120, "desktop width must be <= screen width");
        assert!(db.height <= 40, "desktop height must be <= screen height");
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_layout_with_menu_and_status() {
        use crate::menu_bar::{menu_bar_from_menus, Menu};
        use crate::status_bar::status_bar_from_items;

        let mut app = Application::new(screen());

        let mb = menu_bar_from_menus(screen(), vec![Menu::new("~F~ile", vec![])]);
        app.set_menu_bar(mb);

        let sl = status_bar_from_items(screen(), vec![]);
        app.set_status_bar(sl);

        // Menu bar must be at row 0
        let mb_bounds = app.menu_bar().unwrap().bounds();
        assert_eq!(mb_bounds.y, 0, "menu bar must occupy row 0");
        assert_eq!(mb_bounds.height, 1, "menu bar must be 1 row tall");

        // Status line must be at the last row
        let sl_bounds = app.status_bar().unwrap().bounds();
        assert_eq!(
            sl_bounds.y,
            screen().height - 1,
            "status line must occupy last row"
        );
        assert_eq!(sl_bounds.height, 1, "status line must be 1 row tall");

        // Desktop must be between menu bar and status line
        let db = app.desktop().bounds();
        assert_eq!(db.y, 1, "desktop must start below menu bar");
        assert_eq!(
            db.height,
            screen().height - 2,
            "desktop height = screen height − menu − status"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_dispatch_reaches_desktop() {
        let mut app = Application::new(screen());

        // Add a window so that the desktop has something to focus
        let window = Window::new(Rect::new(2, 2, 20, 8), "Win");
        let _id = app.add_window(window);
        assert_eq!(app.desktop().window_count(), 1);

        // Dispatch CM_CLOSE: application-level handler should close the focused window
        let mut event = Event::command(CM_CLOSE);
        app.dispatch(&mut event);

        assert_eq!(
            app.desktop().window_count(),
            0,
            "CM_CLOSE must remove the focused window"
        );
        assert!(app.is_running(), "app must still be running after CM_CLOSE");
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_cm_close_multiple_windows() {
        let mut app = Application::new(screen());

        let _id1 = app.add_window(Window::new(Rect::new(0, 0, 20, 8), "W1"));
        let _id2 = app.add_window(Window::new(Rect::new(5, 5, 20, 8), "W2"));
        let _id3 = app.add_window(Window::new(Rect::new(10, 10, 20, 8), "W3"));
        assert_eq!(app.desktop().window_count(), 3);

        // First CM_CLOSE removes front window (W3)
        app.dispatch(&mut Event::command(CM_CLOSE));
        assert_eq!(app.desktop().window_count(), 2, "first CM_CLOSE removes W3");

        // Second CM_CLOSE removes new front (W2)
        app.dispatch(&mut Event::command(CM_CLOSE));
        assert_eq!(
            app.desktop().window_count(),
            1,
            "second CM_CLOSE removes W2"
        );

        // Third CM_CLOSE removes last window (W1)
        app.dispatch(&mut Event::command(CM_CLOSE));
        assert_eq!(app.desktop().window_count(), 0, "third CM_CLOSE removes W1");

        // Fourth CM_CLOSE with no windows — must not panic, app still running
        app.dispatch(&mut Event::command(CM_CLOSE));
        assert!(app.is_running(), "CM_CLOSE with no windows must not crash");
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_cm_close_no_windows() {
        let mut app = Application::new(screen());
        assert_eq!(app.desktop().window_count(), 0);

        // Must not panic when there are no windows
        let mut event = Event::command(CM_CLOSE);
        app.dispatch(&mut event);

        assert!(app.is_running());
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_deferred_events() {
        let mut app = Application::new(screen());
        assert!(app.is_running());

        // Create a "carrier" event with a deferred CM_QUIT inside
        let mut carrier = Event::new(EventKind::None);
        carrier.post(Event::command(CM_QUIT));

        // process_deferred is called inside dispatch; trigger it by dispatching
        // the carrier (which is already cleared — it will fall through to deferred processing)
        app.dispatch(&mut carrier);

        assert!(
            !app.is_running(),
            "deferred CM_QUIT must stop the application"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_open_dropdown_creates_overlay() {
        use crate::command::CM_NEW;
        use crate::menu_bar::{menu_bar_from_menus, Menu, MenuItem};

        let mut app = Application::new(screen());
        let menus = vec![Menu::new("~F~ile", vec![MenuItem::new("~N~ew", CM_NEW)])];
        let mb = menu_bar_from_menus(screen(), menus);
        app.set_menu_bar(mb);

        // Simulate F10 to open dropdown
        let f10 = crossterm::event::KeyEvent {
            code: crossterm::event::KeyCode::F(10),
            modifiers: crossterm::event::KeyModifiers::NONE,
            kind: crossterm::event::KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        };
        app.handle_crossterm_event(&crossterm::event::Event::Key(f10));

        // After dispatch + deferred processing, overlay must exist
        assert!(
            !app.overlay_manager().is_empty(),
            "F10 must create a dropdown overlay"
        );
        assert!(
            app.menu_bar().unwrap().is_active(),
            "menu bar must show active dropdown"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_dropdown_escape_dismisses() {
        use crate::command::CM_NEW;
        use crate::menu_bar::{menu_bar_from_menus, Menu, MenuItem};

        let mut app = Application::new(screen());
        let menus = vec![Menu::new("~F~ile", vec![MenuItem::new("~N~ew", CM_NEW)])];
        let mb = menu_bar_from_menus(screen(), menus);
        app.set_menu_bar(mb);

        // Open dropdown via F10
        let f10 = crossterm::event::KeyEvent {
            code: crossterm::event::KeyCode::F(10),
            modifiers: crossterm::event::KeyModifiers::NONE,
            kind: crossterm::event::KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        };
        app.handle_crossterm_event(&crossterm::event::Event::Key(f10));
        assert!(
            !app.overlay_manager().is_empty(),
            "overlay must exist after F10"
        );

        // Press Escape — OverlayManager dismisses the overlay and posts CM_DROPDOWN_CLOSED
        let esc = crossterm::event::KeyEvent {
            code: crossterm::event::KeyCode::Esc,
            modifiers: crossterm::event::KeyModifiers::NONE,
            kind: crossterm::event::KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        };
        app.handle_crossterm_event(&crossterm::event::Event::Key(esc));

        assert!(
            app.overlay_manager().is_empty(),
            "Escape must dismiss dropdown overlay"
        );
        assert!(
            !app.menu_bar().unwrap().is_active(),
            "menu bar must be deactivated after Escape"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_dropdown_enter_emits_command() {
        use crate::command::CM_NEW;
        use crate::menu_bar::{menu_bar_from_menus, Menu, MenuItem};

        let mut app = Application::new(screen());
        let menus = vec![Menu::new("~F~ile", vec![MenuItem::new("~N~ew", CM_NEW)])];
        let mb = menu_bar_from_menus(screen(), menus);
        app.set_menu_bar(mb);

        // Open dropdown via F10
        let f10 = crossterm::event::KeyEvent {
            code: crossterm::event::KeyCode::F(10),
            modifiers: crossterm::event::KeyModifiers::NONE,
            kind: crossterm::event::KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        };
        app.handle_crossterm_event(&crossterm::event::Event::Key(f10));
        assert!(
            !app.overlay_manager().is_empty(),
            "overlay must exist after F10"
        );

        // Press Enter — selects first item (CM_NEW) and emits the command
        let enter = crossterm::event::KeyEvent {
            code: crossterm::event::KeyCode::Enter,
            modifiers: crossterm::event::KeyModifiers::NONE,
            kind: crossterm::event::KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        };
        app.handle_crossterm_event(&crossterm::event::Event::Key(enter));

        // The command should be stored as unhandled (no window handles CM_NEW)
        let unhandled = app.take_unhandled_command();
        assert_eq!(
            unhandled,
            Some(CM_NEW),
            "Enter in dropdown must emit the selected item's command"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_cm_open_dropdown_without_bar_is_noop() {
        let mut app = Application::new(screen());
        // No menu bar installed — CM_OPEN_DROPDOWN must not panic
        let mut event = Event::command(CM_OPEN_DROPDOWN);
        app.dispatch(&mut event);
        assert!(app.overlay_manager().is_empty());
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_application_cm_dropdown_closed_resets_bar() {
        use crate::command::CM_NEW;
        use crate::menu_bar::{menu_bar_from_menus, Menu, MenuItem};

        let mut app = Application::new(screen());
        let mb = menu_bar_from_menus(
            screen(),
            vec![Menu::new("~F~ile", vec![MenuItem::new("~N~ew", CM_NEW)])],
        );
        app.set_menu_bar(mb);

        // Open dropdown
        let f10 = crossterm::event::KeyEvent {
            code: crossterm::event::KeyCode::F(10),
            modifiers: crossterm::event::KeyModifiers::NONE,
            kind: crossterm::event::KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        };
        app.handle_crossterm_event(&crossterm::event::Event::Key(f10));
        assert!(app.menu_bar().unwrap().is_active());

        // Dispatch CM_DROPDOWN_CLOSED directly
        let mut event = Event::command(CM_DROPDOWN_CLOSED);
        app.dispatch(&mut event);

        assert!(
            app.overlay_manager().is_empty(),
            "overlay must be dismissed"
        );
        assert!(
            !app.menu_bar().unwrap().is_active(),
            "bar must be inactive after CM_DROPDOWN_CLOSED"
        );
    }

    #[test]
    fn test_application_cm_close_all() {
        let mut app = Application::new(screen());
        app.add_window(Window::new(Rect::new(0, 0, 20, 8), "W1"));
        app.add_window(Window::new(Rect::new(5, 5, 20, 8), "W2"));
        app.add_window(Window::new(Rect::new(10, 10, 20, 8), "W3"));
        assert_eq!(app.desktop().window_count(), 3);

        let mut event = Event::command(CM_CLOSE_ALL);
        app.dispatch(&mut event);

        assert_eq!(
            app.desktop().window_count(),
            0,
            "CM_CLOSE_ALL removes all windows"
        );
        assert!(event.is_cleared());
        assert!(app.is_running(), "app still running after close all");
    }

    #[test]
    fn test_application_cm_tile() {
        let mut app = Application::new(screen());
        app.add_window(Window::new(Rect::new(0, 0, 20, 8), "W1"));
        app.add_window(Window::new(Rect::new(5, 5, 20, 8), "W2"));
        assert_eq!(app.desktop().window_count(), 2);

        let mut event = Event::command(CM_TILE);
        app.dispatch(&mut event);

        assert!(event.is_cleared());
        // Windows should now be tiled (arranged in grid)
        let b0 = app.desktop().windows().child_at(0).unwrap().bounds();
        let b1 = app.desktop().windows().child_at(1).unwrap().bounds();
        // Two windows tile into 1x2 or 2x1 grid — just check they've been repositioned
        assert!(b0 != b1, "tiled windows should have different bounds");
    }

    #[test]
    fn test_application_cm_cascade() {
        let mut app = Application::new(screen());
        app.add_window(Window::new(Rect::new(0, 0, 20, 8), "W1"));
        app.add_window(Window::new(Rect::new(0, 0, 20, 8), "W2"));
        assert_eq!(app.desktop().window_count(), 2);

        let mut event = Event::command(CM_CASCADE);
        app.dispatch(&mut event);

        assert!(event.is_cleared());
        // Windows should now be cascaded (offset from each other)
        let b0 = app.desktop().windows().child_at(0).unwrap().bounds();
        let b1 = app.desktop().windows().child_at(1).unwrap().bounds();
        assert!(
            b1.x > b0.x || b1.y > b0.y,
            "cascaded windows should be offset"
        );
    }

    // -------------------------------------------------------------------------

    #[test]
    fn test_desktop_cursor_position_propagates_from_focused_child() {
        use crate::canvas::Canvas;
        use crate::view::{View, ViewBase, ViewId, OF_SELECTABLE};
        use std::any::Any;

        // A custom view that always reports a fixed cursor position.
        struct CursorView {
            base: ViewBase,
            pos: Position,
        }

        impl View for CursorView {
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
            fn handle_event(&mut self, _event: &mut Event) {}
            fn can_focus(&self) -> bool {
                true
            }
            fn options(&self) -> u16 {
                OF_SELECTABLE
            }
            fn state(&self) -> u16 {
                self.base.state()
            }
            fn set_state(&mut self, s: u16) {
                self.base.set_state(s);
            }
            fn cursor_position(&self) -> Option<Position> {
                Some(self.pos)
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }

        let mut app = Application::new(screen());

        // Add a window with a CursorView child
        let mut win = Window::new(Rect::new(5, 2, 40, 15), "Editor");
        let cursor_pos = Position::new(10, 5);
        win.add(Box::new(CursorView {
            base: ViewBase::new(Rect::new(0, 0, 38, 12)),
            pos: cursor_pos,
        }));
        app.add_window(win);

        // The desktop must propagate the cursor position
        let reported = app.desktop().cursor_position();
        assert_eq!(
            reported,
            Some(cursor_pos),
            "desktop.cursor_position() must return the focused child's position"
        );
    }

    #[test]
    fn test_cursor_style_uses_focused_view_shape() {
        use crate::cursor::CursorShape;

        let mut app = Application::new(screen());
        let mut win = Window::new(Rect::new(2, 1, 40, 12), "Editor");
        win.add(Box::new(crate::memo::Memo::new(Rect::new(0, 0, 38, 10))));
        app.add_window(win);

        let theme_style = crate::theme::with_current(crate::theme::Theme::cursor_style);
        let style = app.cursor_style();
        assert_eq!(
            style,
            theme_style.with_shape(CursorShape::Bar),
            "the focused editor's bar must override the theme shape"
        );
    }

    #[test]
    fn test_data_event_invalidates_only_the_matching_chart() {
        use crate::data::DataUpdate;
        use crate::line_chart::LineChart;

        let mut app = Application::new(screen());
        let mut first = Window::new(Rect::new(0, 0, 30, 10), "A");
        first.add(Box::new(
            LineChart::new(Rect::new(1, 1, 20, 6)).with_data_key("a"),
        ));
        let mut second = Window::new(Rect::new(40, 0, 30, 10), "B");
        second.add(Box::new(
            LineChart::new(Rect::new(1, 1, 20, 6)).with_data_key("b"),
        ));
        app.add_window(first);
        app.add_window(second);

        let chart_rect = app
            .desktop()
            .windows()
            .child_at(0)
            .and_then(|window| window.as_any().downcast_ref::<Window>())
            .and_then(|window| window.interior().child_at(0))
            .map(View::bounds)
            .expect("chart A exists");

        app.dirty_rect = None;
        // A freshly added chart starts dirty; drain that so the assertion below
        // measures only the rect the data event marks.
        let window_count = app.desktop().windows().child_count();
        for index in 0..window_count {
            let Some(window_view) = app.desktop.windows_mut().child_at_mut(index) else {
                continue;
            };
            let Some(window) = window_view.as_any_mut().downcast_mut::<Window>() else {
                continue;
            };
            let child_count = window.interior().child_count();
            for child_index in 0..child_count {
                if let Some(child) = window.interior_mut().child_at_mut(child_index) {
                    let _ = child.take_dirty_rect();
                }
            }
        }
        let mut event = Event::data(DataUpdate::sample("a", "cpu", 0.0, 10.0));
        app.dispatch(&mut event);

        assert_eq!(
            app.dirty_rect,
            Some(chart_rect),
            "only the chart addressed by the data key may be repainted"
        );
    }

    // -------------------------------------------------------------------------
    // Partial invalidation tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_invalidate_rect_initial() {
        let mut app = Application::new(screen());
        // By default, dirty_rect is None (full redraw)
        app.invalidate_rect(Rect::new(10, 10, 20, 20));
        let dr = app.dirty_rect.unwrap();
        assert_eq!(dr, Rect::new(10, 10, 20, 20));
    }

    #[test]
    fn test_invalidate_rect_unions() {
        let mut app = Application::new(screen());
        app.invalidate_rect(Rect::new(0, 0, 10, 10));
        app.invalidate_rect(Rect::new(20, 20, 10, 10));
        let dr = app.dirty_rect.unwrap();
        // Union covers (0,0) to (30,30)
        assert_eq!(dr, Rect::new(0, 0, 30, 30));
    }

    #[test]
    fn test_invalidate_rect_non_overlapping_union() {
        let mut app = Application::new(screen());
        app.invalidate_rect(Rect::new(5, 5, 15, 15));
        app.invalidate_rect(Rect::new(50, 50, 20, 20));
        // x=5, y=5 to x=70, y=70
        assert_eq!(app.dirty_rect.unwrap(), Rect::new(5, 5, 65, 65));
    }

    #[test]
    fn test_draw_clears_dirty_rect() {
        use crate::terminal::TestTerminal;

        let mut app = Application::new(screen());
        app.invalidate_rect(Rect::new(5, 5, 10, 10));
        assert!(app.dirty_rect.is_some());

        let mut terminal = TestTerminal::new(80, 24);
        terminal.draw(|buf| app.draw(&mut crate::canvas::CellCanvas::new(buf)));

        // After draw, dirty_rect must be cleared
        assert!(app.dirty_rect.is_none());
    }

    #[test]
    fn test_add_window_invalidates_region() {
        let mut app = Application::new(screen());
        assert!(app.dirty_rect.is_none());

        let win = Window::new(Rect::new(5, 5, 30, 10), "Test");
        let _id = app.add_window(win);

        // add_window should invalidate the window's bounds
        assert!(app.dirty_rect.is_some());
        let dr = app.dirty_rect.unwrap();
        assert!(dr.x <= 5);
        assert!(dr.y <= 5);
        assert!(dr.width >= 30);
        assert!(dr.height >= 10);
    }

    #[test]
    fn test_draw_narrows_clip_to_dirty_rect() {
        use crate::canvas::Canvas;
        use crate::terminal::TestTerminal;
        use crate::view::{ViewBase, OF_SELECTABLE};
        use std::sync::Mutex;

        // A custom view that records the clip rect it receives
        struct ClipRecorder {
            base: ViewBase,
            recorded: std::sync::Arc<Mutex<Option<Rect>>>,
        }

        impl View for ClipRecorder {
            fn id(&self) -> ViewId {
                self.base.id()
            }
            fn bounds(&self) -> Rect {
                self.base.bounds()
            }
            fn set_bounds(&mut self, b: Rect) {
                self.base.set_bounds(b);
            }
            fn state(&self) -> u16 {
                self.base.state()
            }
            fn set_state(&mut self, s: u16) {
                self.base.set_state(s);
            }
            fn draw(&self, _canvas: &mut dyn Canvas, clip: Rect) {
                let mut guard = self.recorded.lock().unwrap();
                *guard = Some(clip);
            }
            fn handle_event(&mut self, _event: &mut Event) {}
            fn can_focus(&self) -> bool {
                true
            }
            fn options(&self) -> u16 {
                OF_SELECTABLE
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }

        // Track the clip rect that was actually passed to child views
        let last_clip: std::sync::Arc<Mutex<Option<Rect>>> = std::sync::Arc::new(Mutex::new(None));

        let recorded_clone = std::sync::Arc::clone(&last_clip);
        let mut app = Application::new(screen());

        // Add a window with the recorder
        let mut win = Window::new(Rect::new(5, 5, 30, 10), "Recorder");
        win.add(Box::new(ClipRecorder {
            base: ViewBase::new(Rect::new(0, 0, 28, 8)),
            recorded: recorded_clone,
        }));
        app.add_window(win);

        // Invalidate a specific region
        app.invalidate_rect(Rect::new(5, 5, 30, 10));

        let mut terminal = TestTerminal::new(80, 24);
        terminal.draw(|buf| app.draw(&mut crate::canvas::CellCanvas::new(buf)));

        // The clip rect passed to the view should be restricted to the
        // intersection of the dirty rect and the window area
        let recorded = *last_clip.lock().unwrap();
        assert!(
            recorded.is_some(),
            "the child view must receive a clip rect"
        );
        let rc = recorded.unwrap();
        // The clip should be at most as large as the dirty rect area
        assert!(rc.width <= 30, "clip width should be <= dirty width");
        assert!(rc.height <= 10, "clip height should be <= dirty height");
    }

    #[test]
    fn test_resize_invalidates_full_screen() {
        let mut app = Application::new(screen());
        app.dirty_rect = None;
        app.resize(120, 40);
        // resize must invalidate the full screen
        assert!(app.dirty_rect.is_some());
        let dr = app.dirty_rect.unwrap();
        assert_eq!(dr.width, 120);
        assert_eq!(dr.height, 40);
    }

    #[test]
    fn test_menu_bar_change_invalidates() {
        use crate::menu_bar::{menu_bar_from_menus, Menu};

        let mut app = Application::new(screen());
        app.dirty_rect = None;

        let mb = menu_bar_from_menus(screen(), vec![Menu::new("~F~ile", vec![])]);
        app.set_menu_bar(mb);
        assert!(app.dirty_rect.is_some(), "set_menu_bar should invalidate");
    }

    #[test]
    fn test_close_window_invalidates() {
        let mut app = Application::new(screen());
        let win = Window::new(Rect::new(5, 5, 30, 10), "Test");
        let id = app.add_window(win);

        // Clear dirty rect after add
        app.dirty_rect = None;

        app.close_window(id);
        assert!(app.dirty_rect.is_some(), "close_window should invalidate");
    }

    #[test]
    fn test_quit_does_not_invalidate() {
        let mut app = Application::new(screen());
        app.dirty_rect = None;

        app.quit();
        // quit() only changes running state, no visual change
        assert!(app.dirty_rect.is_none(), "quit should NOT invalidate");
    }

    // -------------------------------------------------------------------------
    // Event coalescing tests
    // -------------------------------------------------------------------------

    fn mouse_event(
        kind: crossterm::event::MouseEventKind,
        column: u16,
        row: u16,
    ) -> crossterm::event::Event {
        crossterm::event::Event::Mouse(crossterm::event::MouseEvent {
            kind,
            column,
            row,
            modifiers: crossterm::event::KeyModifiers::NONE,
        })
    }

    fn moved_event(column: u16, row: u16) -> crossterm::event::Event {
        mouse_event(crossterm::event::MouseEventKind::Moved, column, row)
    }

    fn key_event(ch: char) -> crossterm::event::Event {
        crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(ch),
            crossterm::event::KeyModifiers::NONE,
        ))
    }

    fn mouse_kinds(events: &[crossterm::event::Event]) -> Vec<crossterm::event::MouseEventKind> {
        events
            .iter()
            .map(|ev| match ev {
                crossterm::event::Event::Mouse(m) => m.kind,
                other => panic!("expected a mouse event, got {other:?}"),
            })
            .collect()
    }

    #[test]
    fn test_coalesce_100_moved_events_yield_single_dispatch() {
        let events: Vec<_> = (0..100u16).map(|i| moved_event(i, 0)).collect();
        let out = coalesce_mouse_motion_events(&events);

        assert_eq!(out.len(), 1, "100 consecutive Moved must coalesce to 1");
        match &out[0] {
            crossterm::event::Event::Mouse(m) => {
                assert_eq!(m.column, 99, "the last Moved position must win");
            }
            other => panic!("expected a mouse event, got {other:?}"),
        }
    }

    #[test]
    fn test_coalesce_drag_run_keeps_last_drag() {
        let events: Vec<_> = (0..20u16)
            .map(|i| {
                mouse_event(
                    crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
                    i,
                    7,
                )
            })
            .collect();
        let out = coalesce_mouse_motion_events(&events);

        assert_eq!(out.len(), 1, "a run of Drag must coalesce to 1");
        match &out[0] {
            crossterm::event::Event::Mouse(m) => {
                assert_eq!((m.column, m.row), (19, 7), "last Drag position wins");
            }
            other => panic!("expected a mouse event, got {other:?}"),
        }
    }

    #[test]
    fn test_coalesce_down_drag_up_preserves_order() {
        let down = mouse_event(
            crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            3,
            3,
        );
        let up = mouse_event(
            crossterm::event::MouseEventKind::Up(crossterm::event::MouseButton::Left),
            9,
            9,
        );

        let mut events = vec![down];
        for i in 0..15u16 {
            events.push(mouse_event(
                crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
                i,
                4,
            ));
        }
        events.push(up);

        let out = coalesce_mouse_motion_events(&events);

        assert_eq!(
            mouse_kinds(&out),
            vec![
                crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
                crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
                crossterm::event::MouseEventKind::Up(crossterm::event::MouseButton::Left),
            ],
            "Down → n×Drag → Up must yield Down, last Drag, Up in order"
        );
        match &out[1] {
            crossterm::event::Event::Mouse(m) => {
                assert_eq!(m.column, 14, "only the last Drag of the run survives");
            }
            other => panic!("expected a mouse event, got {other:?}"),
        }
    }

    #[test]
    fn test_coalesce_never_drops_key_events() {
        let events = vec![
            key_event('a'),
            key_event('b'),
            moved_event(1, 1),
            moved_event(2, 2),
            key_event('c'),
            key_event('d'),
        ];
        let out = coalesce_mouse_motion_events(&events);

        assert_eq!(out.len(), 5, "all keys kept, Moved run coalesced");
        let keys: Vec<_> = out
            .iter()
            .filter_map(|ev| match ev {
                crossterm::event::Event::Key(k) => Some(k.code),
                _ => None,
            })
            .collect();
        assert_eq!(
            keys,
            vec![
                crossterm::event::KeyCode::Char('a'),
                crossterm::event::KeyCode::Char('b'),
                crossterm::event::KeyCode::Char('c'),
                crossterm::event::KeyCode::Char('d'),
            ],
            "key events must never be dropped and must keep their order"
        );
    }

    #[test]
    fn test_coalesce_key_splits_motion_runs() {
        let events = vec![
            moved_event(1, 1),
            moved_event(2, 2),
            key_event('x'),
            moved_event(3, 3),
            moved_event(4, 4),
        ];
        let out = coalesce_mouse_motion_events(&events);

        assert_eq!(out.len(), 3, "Moved run, Key, Moved run → 3 events");
        assert!(
            matches!(&out[1], crossterm::event::Event::Key(_)),
            "the key must sit between the two coalesced runs"
        );
    }

    #[test]
    fn test_coalesce_mixed_moved_and_drag_are_not_merged() {
        let events = vec![
            moved_event(1, 1),
            mouse_event(
                crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
                2,
                2,
            ),
        ];
        let out = coalesce_mouse_motion_events(&events);
        assert_eq!(
            out.len(),
            2,
            "a Moved followed by a Drag are different kinds and stay separate"
        );
    }

    #[test]
    fn test_coalesce_empty_input() {
        let out = coalesce_mouse_motion_events(&[]);
        assert!(out.is_empty(), "empty input stays empty");
    }

    // -------------------------------------------------------------------------
    // Hyperlinks
    // -------------------------------------------------------------------------

    #[test]
    fn test_application_with_hyperlinks_on() {
        let app = Application::new(screen()).with_hyperlinks(HyperlinkMode::On);
        assert_eq!(app.hyperlink_mode(), HyperlinkMode::On);
        assert!(app.hyperlink_support().enabled);
        assert_eq!(app.hyperlink_support().reason, "forced on");
    }

    #[test]
    fn test_application_with_hyperlinks_off() {
        let app = Application::new(screen()).with_hyperlinks(HyperlinkMode::Off);
        assert_eq!(app.hyperlink_mode(), HyperlinkMode::Off);
        assert!(!app.hyperlink_support().enabled);
        assert_eq!(app.hyperlink_support().reason, "disabled by mode");
    }

    #[test]
    fn test_application_mouse_capture_defaults_active() {
        let app = Application::new(screen());
        assert!(app.mouse_capture(), "turbo-tui assumes mouse capture");
    }

    #[test]
    fn test_application_forced_on_survives_default_mouse_capture() {
        let app = Application::new(screen()).with_hyperlinks(HyperlinkMode::On);
        assert!(app.mouse_capture());
        assert!(
            app.hyperlink_support().enabled,
            "HyperlinkMode::On must force emission past mouse capture"
        );
        assert_eq!(app.hyperlink_support().reason, "forced on");
    }

    #[test]
    fn test_application_with_mouse_capture_false_keeps_forced_on() {
        let app = Application::new(screen())
            .with_hyperlinks(HyperlinkMode::On)
            .with_mouse_capture(false);
        assert!(!app.mouse_capture());
        assert!(app.hyperlink_support().enabled);
        assert_eq!(app.hyperlink_support().reason, "forced on");
    }

    #[test]
    fn test_application_mouse_capture_toggle_recomputes_support() {
        let app = Application::new(screen())
            .with_hyperlinks(HyperlinkMode::Off)
            .with_mouse_capture(false)
            .with_mouse_capture(true);
        assert!(app.mouse_capture());
        assert!(!app.hyperlink_support().enabled);
        assert_eq!(app.hyperlink_support().reason, "disabled by mode");
    }

    #[test]
    fn test_application_builder_calls_keep_xtversion_answer() {
        let app = Application::new(screen())
            .with_xtversion("WezTerm 20240203")
            .with_hyperlinks(HyperlinkMode::Auto)
            .with_mouse_capture(false)
            .with_hyperlinks(HyperlinkMode::Off);
        assert_eq!(app.xtversion.as_deref(), Some("WezTerm 20240203"));
    }

    #[test]
    fn test_application_hover_pen_gone_after_pointer_leaves_link() {
        use crate::core::Style;
        use crate::terminal::TestTerminal;

        fn buffer_has_pen(buffer: &crate::core::Buffer, pen: Style) -> bool {
            buffer.content().iter().any(|cell| {
                let style = cell.style();
                style.fg == pen.fg && style.bg == pen.bg && style.add_modifier == pen.add_modifier
            })
        }

        let target = LinkTarget::Url("https://example.com".to_owned());
        let mut app = app_with_window_link(target);
        let hover_pen = crate::theme::with_current(|t| t.link_hover);
        let mut terminal = TestTerminal::new(80, 24);

        // Hover the label at absolute (2, 2), then draw.
        app.handle_crossterm_events(&[ct_mouse(2, 2, MouseEventKind::Moved, KeyModifiers::NONE)]);
        terminal.draw(|buffer| app.draw(&mut crate::canvas::CellCanvas::new(buffer)));
        assert!(
            buffer_has_pen(terminal.buffer(), hover_pen),
            "the hovered label must paint the link_hover pen"
        );

        // Move far away and redraw: no cell may keep the hover pen.
        app.handle_crossterm_events(&[ct_mouse(60, 20, MouseEventKind::Moved, KeyModifiers::NONE)]);
        terminal.draw(|buffer| app.draw(&mut crate::canvas::CellCanvas::new(buffer)));
        assert!(
            !buffer_has_pen(terminal.buffer(), hover_pen),
            "the link_hover pen must not survive after the pointer leaves"
        );
    }

    #[test]
    fn test_moved_window_leaves_no_underline_outside_new_bounds() {
        use crate::canvas::CellCanvas;
        use crate::core::{Modifier, Style};
        use crate::static_text::StaticText;
        use crate::terminal::TestTerminal;
        use crate::window::Window;

        let mut app = Application::new(screen());
        let mut window = Window::new(Rect::new(5, 5, 20, 5), "Underline");
        window.add(Box::new(
            StaticText::new(Rect::new(1, 1, 15, 1), "underlined text")
                .with_style(Style::default().add_modifier(Modifier::UNDERLINED)),
        ));
        app.add_window(window);

        let mut terminal = TestTerminal::new(80, 24);
        terminal.draw(|buffer| app.draw(&mut CellCanvas::new(buffer)));

        let old_bounds = Rect::new(5, 5, 20, 5);
        let mut saw_underline = false;
        for y in old_bounds.y..old_bounds.y + old_bounds.height {
            for x in old_bounds.x..old_bounds.x + old_bounds.width {
                saw_underline |= terminal.buffer()[(x, y)]
                    .modifier
                    .contains(Modifier::UNDERLINED);
            }
        }
        assert!(
            saw_underline,
            "the window must render underlined text first"
        );

        // Move the window right by 20 cells through the real desktop path.
        let child = app
            .desktop_mut()
            .windows_mut()
            .child_at_mut(0)
            .expect("window");
        let window = child
            .as_any_mut()
            .downcast_mut::<Window>()
            .expect("window type");
        window.set_bounds(Rect::new(25, 5, 20, 5));

        terminal.draw(|buffer| app.draw(&mut CellCanvas::new(buffer)));

        let new_bounds = Rect::new(25, 5, 20, 5);
        for y in 0..24 {
            for x in 0..80 {
                if !new_bounds.contains(Position::new(x, y)) {
                    assert!(
                        !terminal.buffer()[(x, y)]
                            .modifier
                            .contains(Modifier::UNDERLINED),
                        "stale underline outside the moved window at ({x},{y})"
                    );
                }
            }
        }
    }

    #[test]
    fn test_browser_key_event_invalidates_only_focused_window() {
        use crate::input_line::InputLine;

        let window_rect = Rect::new(10, 4, 20, 10);
        let mut app = Application::new(screen());
        let mut window = Window::new(window_rect, "Input");
        window.add(Box::new(InputLine::new(Rect::new(1, 1, 18, 1))));
        app.add_window(window);
        app.dirty_rect = None;

        let mut event = Event::key(crossterm::event::KeyEvent::from(
            crossterm::event::KeyCode::Char('a'),
        ));
        app.invalidate_event_region(&event);
        app.dispatch(&mut event);

        assert_eq!(
            app.dirty_rect,
            Some(window_rect),
            "a key event must only repaint the focused window"
        );
    }

    #[test]
    fn test_browser_mouse_event_invalidates_topmost_window() {
        let back = Rect::new(2, 2, 40, 10);
        let front = Rect::new(10, 4, 40, 10);
        let mut app = Application::new(screen());
        app.add_window(Window::new(back, "Back"));
        app.add_window(Window::new(front, "Front"));
        app.dirty_rect = None;

        // Inside both windows; the front (last) one must win.
        let inside = Event::mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 12,
            row: 6,
            modifiers: KeyModifiers::NONE,
        });
        app.invalidate_event_region(&inside);
        assert_eq!(app.dirty_rect, Some(front));

        // Menu/status row outside every window → full screen.
        app.dirty_rect = None;
        let bar = Event::mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 75,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        app.invalidate_event_region(&bar);
        assert_eq!(app.dirty_rect, Some(Rect::new(0, 0, 80, 24)));
    }
}
