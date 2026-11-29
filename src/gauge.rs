//! `Gauge` — bar or barometer value display driven by a [`GaugeSpec`].
//!
//! The value and thresholds live in the neutral spec; the cell fallback draws
//! a block track/fill for [`GaugeStyle::Bar`] or a braille semi-circle with a
//! needle for [`GaugeStyle::Barometer`]. A pixel or browser canvas can override
//! [`Canvas::draw_gauge`] and render the same spec at full resolution.
//!
//! # Example
//!
//! ```
//! use turbo_tui::prelude::*;
//!
//! let gauge = Gauge::new(Rect::new(0, 0, 24, 3))
//!     .with_spec(GaugeSpec::barometer(72.0, "CPU"));
//! assert_eq!(gauge.spec().style, GaugeStyle::Barometer);
//! ```

use crate::canvas::Canvas;
use crate::core::Rect;
use crate::data::{DataUpdate, GaugeSpec, Threshold};
use crate::theme;
use crate::view::{Event, EventKind, GrowMode, View, ViewBase, ViewId};
use std::any::Any;

/// Bar or barometer gauge.
pub struct Gauge {
    base: ViewBase,
    spec: GaugeSpec,
    data_key: String,
}

// ============================================================================
// Construction and data API
// ============================================================================

impl Gauge {
    /// Creates a horizontal bar gauge on a `0..=100` scale.
    ///
    /// The gauge grows with its container on the horizontal axis by default.
    #[must_use]
    pub fn new(bounds: Rect) -> Self {
        let mut base = ViewBase::new(bounds);
        base.set_grow_mode(GrowMode::GROW_HI_X);
        Self {
            base,
            spec: GaugeSpec::bar(0.0, ""),
            data_key: String::new(),
        }
    }

    /// Creates a semi-circular barometer gauge on a `0..=100` scale.
    ///
    /// The gauge grows with its container on the horizontal axis by default.
    #[must_use]
    pub fn barometer(bounds: Rect) -> Self {
        let mut base = ViewBase::new(bounds);
        base.set_grow_mode(GrowMode::GROW_HI_X);
        Self {
            base,
            spec: GaugeSpec::barometer(0.0, ""),
            data_key: String::new(),
        }
    }

    /// Replaces the complete spec (Builder Lite).
    #[must_use]
    pub fn with_spec(mut self, spec: GaugeSpec) -> Self {
        self.spec = spec;
        self
    }

    /// Sets the data key used to route [`DataUpdate::Value`] events.
    #[must_use]
    pub fn with_data_key(mut self, key: impl Into<String>) -> Self {
        self.data_key = key.into();
        self
    }

    /// Sets the initial value (Builder Lite).
    #[must_use]
    pub fn with_value(mut self, value: f64) -> Self {
        self.spec.value = value;
        self
    }

    /// Sets the label shown before the value (Builder Lite).
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.spec.label = label.into();
        self
    }

    /// Sets the unit appended to the value (Builder Lite).
    #[must_use]
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.spec.unit = unit.into();
        self
    }

    /// Sets a free-text detail shown in parentheses after the value (Builder Lite).
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.spec.detail = detail.into();
        self
    }

    /// Sets the scale (Builder Lite).
    #[must_use]
    pub fn with_range(mut self, min: f64, max: f64) -> Self {
        self.spec.min = min;
        self.spec.max = max;
        self
    }

    /// Sets warning/critical thresholds (Builder Lite).
    #[must_use]
    pub fn with_thresholds(mut self, thresholds: Vec<Threshold>) -> Self {
        self.spec.thresholds = thresholds;
        self
    }

    /// Sets the grow mode used when the owning container is resized.
    ///
    /// A gauge defaults to [`GrowMode::GROW_HI_X`] and only grows in width;
    /// pass an explicit mode to override. A fixed size pinned to the bottom
    /// needs [`GrowMode::GROW_LO_Y`] together with [`GrowMode::GROW_HI_Y`]:
    /// the low flag moves the top edge and the high flag keeps the height, so
    /// [`GrowMode::GROW_LO_Y`] alone would shrink the gauge.
    #[must_use]
    pub fn with_grow_mode(mut self, mode: GrowMode) -> Self {
        self.base.set_grow_mode(mode);
        self
    }

    /// Replaces the complete spec, marking the gauge dirty.
    pub fn set_spec(&mut self, spec: GaugeSpec) {
        self.spec = spec;
        self.base.mark_dirty();
    }

    /// Returns the current spec.
    #[must_use]
    pub fn spec(&self) -> &GaugeSpec {
        &self.spec
    }

    /// Returns the widget data key.
    #[must_use]
    pub fn data_key(&self) -> &str {
        &self.data_key
    }

    /// Returns the current value.
    #[must_use]
    pub fn value(&self) -> f64 {
        self.spec.value
    }

    /// Sets the current value and marks the gauge dirty when it changed.
    pub fn set_value(&mut self, value: f64) {
        if self.spec.value.total_cmp(&value) != std::cmp::Ordering::Equal {
            self.spec.value = value;
            self.base.mark_dirty();
        }
    }

    /// Applies a matching value update, returning whether it belonged here.
    fn apply_update(&mut self, update: &DataUpdate) -> bool {
        match update {
            DataUpdate::Value { key, value } if key == &self.data_key => {
                self.set_value(*value);
                true
            }
            DataUpdate::Detail { key, value, detail } if key == &self.data_key => {
                self.set_value(*value);
                self.spec.detail.clone_from(detail);
                self.base.mark_dirty();
                true
            }
            _ => false,
        }
    }
}

// ============================================================================
// View
// ============================================================================

impl View for Gauge {
    fn id(&self) -> ViewId {
        self.base.id()
    }

    fn bounds(&self) -> Rect {
        self.base.bounds()
    }

    fn set_bounds(&mut self, bounds: Rect) {
        self.base.set_bounds(bounds);
        self.base.mark_dirty();
    }

    fn draw(&self, canvas: &mut dyn Canvas, clip: Rect) {
        let rect = self.base.bounds();
        let area = rect.intersection(clip);
        if area.is_empty() {
            return;
        }
        // See ChartCore::draw: gauges fill their own area for partial repaints.
        canvas.fill(area, ' ', theme::with_current(|t| t.window_interior));
        canvas.draw_gauge(rect, &self.spec, area);
    }

    fn handle_event(&mut self, event: &mut Event) {
        let applied = if let EventKind::Data(update) = &event.kind {
            self.apply_update(update)
        } else {
            false
        };
        if applied {
            event.handled = true;
        }
    }

    fn can_focus(&self) -> bool {
        false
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

    fn take_dirty_rect(&mut self) -> Option<Rect> {
        if !self.base.is_dirty() {
            return None;
        }
        let rect = self.base.dirty_rect().unwrap_or_else(|| self.base.bounds());
        self.base.mark_clean();
        Some(rect)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::canvas::CellCanvas;
    use crate::core::Buffer;
    use crate::data::{GaugeStyle, Severity};
    use crate::view::View;

    fn render(widget: &dyn View, area: Rect) -> Vec<String> {
        let mut buffer = Buffer::empty(area);
        widget.draw(&mut CellCanvas::new(&mut buffer), area);
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn test_gauge_new_defaults() {
        let gauge = Gauge::new(Rect::new(0, 0, 20, 3));
        assert_eq!(gauge.spec().style, GaugeStyle::Bar);
        assert_eq!(gauge.value(), 0.0);
        assert!(!gauge.can_focus());
    }

    #[test]
    fn test_gauge_barometer_constructor() {
        let gauge = Gauge::barometer(Rect::new(0, 0, 20, 6));
        assert_eq!(gauge.spec().style, GaugeStyle::Barometer);
    }

    #[test]
    fn test_gauge_default_grow_mode_is_hi_x() {
        assert_eq!(
            Gauge::new(Rect::new(0, 0, 20, 3)).grow_mode(),
            GrowMode::GROW_HI_X
        );
        assert_eq!(
            Gauge::barometer(Rect::new(0, 0, 20, 6)).grow_mode(),
            GrowMode::GROW_HI_X
        );
    }

    #[test]
    fn test_gauge_with_grow_mode_builder_overrides_default() {
        let gauge = Gauge::new(Rect::new(0, 0, 20, 3))
            .with_grow_mode(GrowMode::GROW_HI_X | GrowMode::GROW_LO_Y);
        assert_eq!(gauge.grow_mode(), GrowMode::GROW_HI_X | GrowMode::GROW_LO_Y);
    }

    #[test]
    fn test_gauge_detail_update_applies_value_and_detail() {
        let mut gauge = Gauge::new(Rect::new(1, 2, 20, 3)).with_data_key("mem");
        gauge.take_dirty_rect();

        let mut update = Event::data(DataUpdate::value_detail("mem", 62.0, "5.1/8 GB"));
        gauge.handle_event(&mut update);

        assert!(update.handled);
        assert_eq!(gauge.value(), 62.0);
        assert_eq!(gauge.spec().detail, "5.1/8 GB");
        assert_eq!(gauge.take_dirty_rect(), Some(Rect::new(1, 2, 20, 3)));
    }

    #[test]
    fn test_gauge_detail_update_ignores_foreign_key() {
        let mut gauge = Gauge::new(Rect::new(0, 0, 20, 3)).with_data_key("mem");
        gauge.take_dirty_rect();
        let mut update = Event::data(DataUpdate::value_detail("cpu", 42.0, "1/4"));
        gauge.handle_event(&mut update);
        assert!(!update.handled);
        assert_eq!(gauge.value(), 0.0);
        assert!(gauge.spec().detail.is_empty());
        assert_eq!(gauge.take_dirty_rect(), None);
    }

    #[test]
    fn test_gauge_with_detail_builder() {
        let gauge = Gauge::new(Rect::new(0, 0, 20, 3)).with_detail("5.1/8 GB");
        assert_eq!(gauge.spec().detail, "5.1/8 GB");
    }

    #[test]
    fn test_gauge_value_update_marks_dirty_only_on_change() {
        let mut gauge = Gauge::new(Rect::new(1, 2, 20, 3)).with_data_key("cpu");
        gauge.take_dirty_rect();

        let mut same = Event::data(DataUpdate::value("cpu", 0.0));
        gauge.handle_event(&mut same);
        assert_eq!(gauge.take_dirty_rect(), None, "unchanged value stays clean");

        let mut update = Event::data(DataUpdate::value("cpu", 42.0));
        gauge.handle_event(&mut update);
        assert!(update.handled);
        assert_eq!(gauge.value(), 42.0);
        assert_eq!(gauge.take_dirty_rect(), Some(Rect::new(1, 2, 20, 3)));
    }

    #[test]
    fn test_gauge_ignores_foreign_value_key() {
        let mut gauge = Gauge::new(Rect::new(0, 0, 20, 3)).with_data_key("cpu");
        gauge.take_dirty_rect();
        let mut update = Event::data(DataUpdate::value("memory", 42.0));
        gauge.handle_event(&mut update);
        assert!(!update.handled);
        assert_eq!(gauge.value(), 0.0);
        assert_eq!(gauge.take_dirty_rect(), None);
    }

    #[test]
    fn test_gauge_bar_draws_fill_and_track() {
        let gauge =
            Gauge::new(Rect::new(0, 0, 20, 3)).with_spec(crate::data::GaugeSpec::bar(50.0, "CPU"));
        let rows = render(&gauge, Rect::new(0, 0, 20, 3));
        assert!(rows[0].starts_with("CPU 50%"), "text row: {:?}", rows[0]);
        let bar = format!("{}{}", rows[1], rows[2]);
        assert!(bar.contains('█'), "gauge fill must be drawn: {rows:?}");
        assert!(bar.contains('░'), "gauge track must be drawn: {rows:?}");
    }

    #[test]
    fn test_gauge_threshold_uses_critical_pen() {
        let gauge = Gauge::new(Rect::new(0, 0, 20, 3)).with_spec(
            crate::data::GaugeSpec::bar(95.0, "CPU")
                .with_thresholds(vec![Threshold::new(90.0, Severity::Critical)]),
        );
        let expected = crate::theme::with_current(|theme| theme.chart_critical);
        let mut buffer = Buffer::empty(Rect::new(0, 0, 20, 3));
        gauge.draw(&mut CellCanvas::new(&mut buffer), Rect::new(0, 0, 20, 3));
        let fg = buffer[(0, 1)].fg;
        assert_eq!(Some(fg), expected.fg, "filled cells use the critical pen");
    }

    #[test]
    fn test_gauge_barometer_draws_braille_arc() {
        let gauge = Gauge::barometer(Rect::new(0, 0, 20, 6))
            .with_spec(crate::data::GaugeSpec::barometer(50.0, "MEM"));
        let rows = render(&gauge, Rect::new(0, 0, 20, 6));
        assert!(
            rows.iter()
                .any(|row| row.chars().any(|c| ('\u{2800}'..='\u{28ff}').contains(&c))),
            "barometer must draw braille dots: {rows:?}"
        );
    }

    #[test]
    fn test_gauge_fills_whole_area_with_window_background() {
        use crate::core::Color;
        let area = Rect::new(0, 0, 20, 3);
        let gauge = Gauge::new(area);
        let mut buffer = Buffer::empty(area);
        gauge.draw(&mut CellCanvas::new(&mut buffer), area);
        let expected = crate::theme::with_current(|t| t.window_interior.bg.unwrap_or(Color::Reset));
        for y in 0..area.height {
            for x in 0..area.width {
                assert_eq!(
                    buffer[(x, y)].bg,
                    expected,
                    "cell ({x},{y}) must carry the theme background"
                );
            }
        }
    }

    #[test]
    fn test_gauge_tiny_rect_does_not_panic() {
        let gauge = Gauge::barometer(Rect::new(0, 0, 2, 1));
        let _ = render(&gauge, Rect::new(0, 0, 2, 1));
    }

    #[test]
    fn test_gauge_bar_snapshot() {
        let gauge =
            Gauge::new(Rect::new(0, 0, 20, 3)).with_spec(crate::data::GaugeSpec::bar(50.0, "CPU"));
        let rows = render(&gauge, Rect::new(0, 0, 20, 3));
        assert_eq!(
            rows,
            vec![
                "CPU 50%             ",
                "░░░░░░░░░░░░░░░░░░░░",
                "████████████████████",
            ]
        );
    }

    #[test]
    fn test_gauge_barometer_snapshot() {
        let gauge = Gauge::barometer(Rect::new(0, 0, 20, 6))
            .with_spec(crate::data::GaugeSpec::barometer(50.0, "MEM"));
        let rows = render(&gauge, Rect::new(0, 0, 20, 6));
        assert_eq!(
            rows,
            vec![
                "        MEM         ",
                "    ⢀⣠⣴⠶⠟⠛⡄⠛⠷⢶⣤⣀    ",
                "  ⢀⣴⡟⠉    ⡇   ⠈⠙⣷⣄  ",
                " ⢠⡿⠁⠈     ⡇    ⠈ ⠹⣧ ",
                "⢀⣿⠁     50%       ⢹⣇",
                "⢸⣇⡀       ⡇       ⣀⣿",
            ]
        );
    }
}
