//! `BarChart` — grouped block bars with axes and threshold colours.
//!
//! Shares the chart core with [`LineChart`](crate::line_chart::LineChart) and
//! [`Sparkline`](crate::sparkline::Sparkline); only the
//! [`ChartKind`](crate::data::ChartKind) and therefore the cell/override
//! rendering differ.
//!
//! # Example
//!
//! ```
//! use turbo_tui::prelude::*;
//!
//! let chart = BarChart::new(Rect::new(0, 0, 30, 10))
//!     .with_series(vec![Series::new("req").with_points(vec![
//!         Point::new(0.0, 3.0),
//!         Point::new(1.0, 7.0),
//!         Point::new(2.0, 5.0),
//!     ])]);
//! assert_eq!(chart.spec().series.len(), 1);
//! ```

use crate::canvas::Canvas;
use crate::core::Rect;
use crate::data::{ChartSpec, Point, Series};
use crate::view::{Event, GrowMode, View, ViewId};
use std::any::Any;

crate::chart::define_chart_widget!(
    BarChart,
    crate::data::ChartKind::Bars,
    "Bar chart with grouped series, axes, labels and threshold colours."
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::CellCanvas;
    use crate::core::{Buffer, Rect};
    use crate::data::{DataUpdate, Point, Series};
    use crate::view::{Event, View};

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
    fn test_bar_chart_new_defaults() {
        let chart = BarChart::new(Rect::new(0, 0, 20, 8));
        assert_eq!(chart.spec().kind, crate::data::ChartKind::Bars);
        assert!(chart.spec().show_axes);
    }

    #[test]
    fn test_bar_chart_data_update_appends_to_named_series() {
        let mut chart = BarChart::new(Rect::new(0, 0, 20, 8)).with_data_key("req");
        let mut update = Event::data(DataUpdate::sample("req", "hits", 0.0, 3.0));
        chart.handle_event(&mut update);
        let mut update = Event::data(DataUpdate::sample("req", "hits", 1.0, 7.0));
        chart.handle_event(&mut update);

        assert_eq!(chart.series().len(), 1);
        assert_eq!(chart.series()[0].points.len(), 2);
        assert_eq!(chart.series()[0].label, "hits");
    }

    #[test]
    fn test_bar_chart_dirty_rect_tracks_own_bounds() {
        let mut chart = BarChart::new(Rect::new(4, 2, 30, 10)).with_data_key("req");
        chart.take_dirty_rect();
        let mut update = Event::data(DataUpdate::sample("req", "hits", 0.0, 1.0));
        chart.handle_event(&mut update);
        assert_eq!(chart.take_dirty_rect(), Some(Rect::new(4, 2, 30, 10)));
    }

    #[test]
    fn test_bar_chart_draws_block_glyphs() {
        let chart = BarChart::new(Rect::new(0, 0, 20, 8))
            .with_y_range(0.0, 10.0)
            .with_series(vec![
                Series::new("hits").with_points(vec![Point::new(0.0, 5.0), Point::new(1.0, 10.0)])
            ]);
        let rows = render(&chart, Rect::new(0, 0, 20, 8));
        assert!(
            rows.iter().any(|row| row.contains('█')),
            "bar chart must draw block bars: {rows:?}"
        );
    }

    #[test]
    fn test_bar_chart_empty_data_draws_no_data_marker() {
        let chart = BarChart::new(Rect::new(0, 0, 24, 8));
        let rows = render(&chart, Rect::new(0, 0, 24, 8));
        assert!(
            rows.iter().any(|row| row.contains("(no data)")),
            "empty chart must show a marker: {rows:?}"
        );
    }

    #[test]
    fn test_bar_chart_snapshot_bars_and_axis_labels() {
        let chart = BarChart::new(Rect::new(0, 0, 20, 6))
            .with_y_range(0.0, 10.0)
            .with_series(vec![
                Series::new("hits").with_points(vec![Point::new(0.0, 5.0), Point::new(1.0, 10.0)])
            ]);
        let rows = render(&chart, Rect::new(0, 0, 20, 6));
        assert_eq!(
            rows,
            vec![
                "10│        ████████ ",
                "  │        ████████ ",
                "  │████████████████ ",
                "0 │████████████████ ",
                "  └─────────────────",
                "   0              1 ",
            ]
        );
    }
}
