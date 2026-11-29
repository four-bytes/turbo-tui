//! `LineChart` — multiple series drawn as braille polylines with axes.
//!
//! The x range is divided into one time bucket per plot column, so widening the
//! widget raises the resolution instead of stretching the samples. Several
//! samples in a bucket are averaged; a column without a sample holds the
//! previous value, so the plotted range never opens a gap. [`LineChart::resolution`]
//! reports the columns and the x step per column for a producer.
//!
//! The widget carries data, not characters: it hands its
//! [`ChartSpec`](crate::data::ChartSpec) to [`Canvas::draw_chart`], whose
//! default implementation renders braille dots (2 × 4 per cell). A pixel or
//! browser canvas can override the same call and draw at its own resolution.
//!
//! # Example
//!
//! ```
//! use turbo_tui::prelude::*;
//!
//! let chart = LineChart::new(Rect::new(0, 0, 40, 10))
//!     .with_data_key("cpu")
//!     .with_unit("%")
//!     .with_y_range(0.0, 100.0)
//!     .with_series(vec![
//!         Series::new("user").with_points(vec![Point::new(0.0, 10.0), Point::new(1.0, 20.0)]),
//!     ]);
//! assert_eq!(chart.spec().series.len(), 1);
//! ```

use crate::canvas::Canvas;
use crate::core::Rect;
use crate::data::{ChartSpec, Point, Series};
use crate::view::{Event, GrowMode, View, ViewId};
use std::any::Any;

crate::chart::define_chart_widget!(
    LineChart,
    crate::data::ChartKind::Line,
    "Line chart with multiple series, axes, labels and threshold lines."
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::CellCanvas;
    use crate::core::{Buffer, Rect};
    use crate::data::{DataUpdate, Point, Series};
    use crate::view::{Event, EventKind, View};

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
    fn test_line_chart_new_defaults() {
        let chart = LineChart::new(Rect::new(0, 0, 20, 8));
        assert_eq!(chart.bounds(), Rect::new(0, 0, 20, 8));
        assert_eq!(chart.spec().kind, crate::data::ChartKind::Line);
        assert!(chart.spec().show_axes);
        assert!(!chart.can_focus());
        assert!(chart.series().is_empty());
    }

    #[test]
    fn test_line_chart_default_grow_mode_fills_container() {
        let chart = LineChart::new(Rect::new(0, 0, 20, 8));
        assert_eq!(chart.grow_mode(), GrowMode::GROW_HI_X | GrowMode::GROW_HI_Y);
    }

    #[test]
    fn test_line_chart_explicit_grow_mode_overrides_default() {
        let mut chart = LineChart::new(Rect::new(0, 0, 20, 8));
        chart.set_grow_mode(GrowMode::NONE);
        assert_eq!(chart.grow_mode(), GrowMode::NONE);
    }

    #[test]
    fn test_line_chart_with_grow_mode_builder_overrides_default() {
        let chart = LineChart::new(Rect::new(0, 0, 20, 8))
            .with_grow_mode(GrowMode::GROW_HI_X | GrowMode::GROW_LO_Y);
        assert_eq!(chart.grow_mode(), GrowMode::GROW_HI_X | GrowMode::GROW_LO_Y);
    }

    #[test]
    fn test_line_chart_with_x_unit_reaches_spec() {
        let chart = LineChart::new(Rect::new(0, 0, 20, 8)).with_x_unit(" s");
        assert_eq!(chart.spec().x_unit, " s");
    }

    #[test]
    fn test_line_chart_builder_sets_spec() {
        let chart = LineChart::new(Rect::new(0, 0, 20, 8))
            .with_data_key("cpu")
            .with_unit("%")
            .with_title("CPU")
            .with_y_range(0.0, 100.0)
            .with_thresholds(vec![crate::data::Threshold::new(
                90.0,
                crate::data::Severity::Critical,
            )]);
        assert_eq!(chart.data_key(), "cpu");
        assert_eq!(chart.spec().unit, "%");
        assert_eq!(chart.spec().title, "CPU");
        assert_eq!(chart.spec().y_range, Some((0.0, 100.0)));
        assert_eq!(chart.spec().thresholds.len(), 1);
    }

    #[test]
    fn test_line_chart_data_update_appends_and_marks_dirty() {
        let mut chart = LineChart::new(Rect::new(2, 3, 20, 8)).with_data_key("cpu");
        let mut update = Event::data(DataUpdate::sample("cpu", "user", 1.0, 42.0));
        chart.handle_event(&mut update);

        assert!(update.handled);
        assert_eq!(chart.series().len(), 1);
        assert_eq!(chart.series()[0].points, vec![Point::new(1.0, 42.0)]);
        assert_eq!(chart.take_dirty_rect(), Some(Rect::new(2, 3, 20, 8)));
        assert_eq!(chart.take_dirty_rect(), None, "dirty rect is consumed once");
    }

    #[test]
    fn test_line_chart_ignores_foreign_data_key() {
        let mut chart = LineChart::new(Rect::new(0, 0, 20, 8)).with_data_key("cpu");
        chart.take_dirty_rect();
        let mut update = Event::data(DataUpdate::sample("memory", "used", 1.0, 42.0));
        chart.handle_event(&mut update);

        assert!(!update.handled);
        assert!(chart.series().is_empty());
        assert_eq!(chart.take_dirty_rect(), None);
    }

    #[test]
    fn test_line_chart_series_update_replaces_points() {
        let mut chart = LineChart::new(Rect::new(0, 0, 20, 8))
            .with_data_key("cpu")
            .with_series(vec![
                Series::new("user").with_points(vec![Point::new(0.0, 1.0)])
            ]);
        let mut update = Event::data(DataUpdate::series(
            "cpu",
            "user",
            vec![Point::new(0.0, 5.0), Point::new(1.0, 7.0)],
        ));
        chart.handle_event(&mut update);

        assert_eq!(chart.series()[0].points.len(), 2);
        assert!(matches!(update.kind, EventKind::Data(_)));
    }

    #[test]
    fn test_line_chart_set_spec_keeps_kind() {
        let mut chart = LineChart::new(Rect::new(0, 0, 20, 8));
        chart.set_spec(crate::data::ChartSpec::bars());
        assert_eq!(chart.spec().kind, crate::data::ChartKind::Line);
    }

    #[test]
    fn test_line_chart_empty_and_tiny_rect_draw_do_not_panic() {
        let chart = LineChart::new(Rect::new(0, 0, 0, 0));
        let rows = render(&chart, Rect::new(0, 0, 4, 2));
        assert_eq!(rows.len(), 2);
        let tiny = LineChart::new(Rect::new(0, 0, 3, 2)).with_series(vec![
            Series::new("a").with_points(vec![Point::new(0.0, 0.0), Point::new(1.0, 1.0)])
        ]);
        let _ = render(&tiny, Rect::new(0, 0, 3, 2));
    }

    #[test]
    fn test_line_chart_fills_whole_area_with_window_background() {
        use crate::core::Color;
        let area = Rect::new(0, 0, 20, 6);
        let chart = LineChart::new(area);
        let mut buffer = Buffer::empty(area);
        chart.draw(&mut CellCanvas::new(&mut buffer), area);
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
    fn test_line_chart_resolution_follows_resize_and_keeps_x_range() {
        let mut chart = LineChart::new(Rect::new(0, 0, 40, 8))
            .with_x_range(0.0, 60.0)
            .with_y_range(0.0, 100.0)
            .with_unit("%")
            .with_series(vec![
                Series::new("cpu").with_points(vec![Point::new(0.0, 1.0)])
            ]);
        let before = chart.resolution().expect("resolution with an x range");
        assert_eq!(before.x_range, (0.0, 60.0));
        assert_eq!(
            before.columns,
            chart.spec().plot_columns(Rect::new(0, 0, 40, 8))
        );
        assert!(before.columns < 40, "the y-axis gutter narrows the plot");

        chart.set_bounds(Rect::new(0, 0, 60, 8));
        let after = chart.resolution().expect("resolution after resize");
        assert_eq!(after.x_range, before.x_range, "the time axis is unchanged");
        assert!(after.columns > before.columns, "widening adds columns");
        assert!((after.x_step - 60.0 / f64::from(after.columns)).abs() < 1e-9);
    }

    #[test]
    fn test_line_chart_x_labels_keep_range_after_widening() {
        let series = vec![
            Series::new("cpu").with_points(vec![Point::new(0.0, 10.0), Point::new(5.0, 50.0)])
        ];
        let narrow = LineChart::new(Rect::new(0, 0, 30, 8))
            .with_x_range(0.0, 60.0)
            .with_x_unit(" s")
            .with_series(series.clone());
        let wide = LineChart::new(Rect::new(0, 0, 60, 8))
            .with_x_range(0.0, 60.0)
            .with_x_unit(" s")
            .with_series(series);
        for chart in [&narrow, &wide] {
            let rows = render(chart, chart.bounds());
            let labels = rows.last().expect("label row");
            assert!(labels.contains("0 s"), "min label: {labels:?}");
            assert!(labels.contains("60 s"), "max label: {labels:?}");
        }
    }

    #[test]
    fn test_line_chart_snapshot_with_axes_threshold_and_braille() {
        let chart = LineChart::new(Rect::new(0, 0, 24, 7))
            .with_title("CPU")
            .with_unit("%")
            .with_y_range(0.0, 100.0)
            .with_thresholds(vec![crate::data::Threshold::new(
                80.0,
                crate::data::Severity::Warning,
            )])
            .with_series(vec![Series::new("user").with_points(vec![
                Point::new(0.0, 10.0),
                Point::new(1.0, 50.0),
                Point::new(2.0, 30.0),
                Point::new(3.0, 90.0),
            ])]);
        let rows = render(&chart, Rect::new(0, 0, 24, 7));
        assert_eq!(
            rows,
            vec![
                "CPU                     ",
                "100% │                 ⢰",
                "     │·················⡇",
                "     │      ⡜⠉⠉⠉⠉⠉⢆⣀⣀⣀⣰⠁",
                "  0% │⠠⠤⠤⠤⠤⠴⠁           ",
                "     └──────────────────",
                "      0               3 ",
            ]
        );
    }
}
