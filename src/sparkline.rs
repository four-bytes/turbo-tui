//! `Sparkline` — compact block trend, one block row per series.
//!
//! No axes and no legend: the x range is divided into one time bucket per
//! column, so widening the widget raises the resolution instead of stretching
//! the samples. Several samples in a bucket keep the tallest value; a column
//! without a sample holds the previous one, so the plotted range never opens a
//! gap. [`Sparkline::resolution`] reports the columns and the x step per column
//! for a producer. When the widget is taller than one row per series, every
//! series gets a bottom-aligned multi-row band. By default the band is drawn as
//! stacked vertical bars: full blocks `█` from the bottom plus one partial top
//! cell from the eighth blocks `▁▂▃▄▅▆▇`, which gives eight levels per row (four
//! rows = 32 levels). [`SparkStyle::Line`] switches the band to the braille
//! polyline (2 × 4 dots per cell). One-row sparklines draw eighth blocks in
//! either style. The same [`ChartSpec`](crate::data::ChartSpec) that drives a
//! full chart drives a sparkline, so a widget can switch kind without changing
//! the producer.
//!
//! # Example
//!
//! ```
//! use turbo_tui::prelude::*;
//!
//! let spark = Sparkline::new(Rect::new(0, 0, 20, 1))
//!     .with_series(vec![Series::new("load").with_points(vec![
//!         Point::new(0.0, 1.0),
//!         Point::new(1.0, 4.0),
//!         Point::new(2.0, 2.0),
//!     ])]);
//! assert_eq!(spark.spec().series.len(), 1);
//! ```

use crate::canvas::Canvas;
use crate::core::Rect;
use crate::data::{ChartSpec, Point, Series, SparkStyle};
use crate::view::{Event, GrowMode, View, ViewId};
use std::any::Any;

crate::chart::define_chart_widget!(
    Sparkline,
    crate::data::ChartKind::Sparkline,
    "Compact block sparkline: one block row per series, stacked bars (or braille line) when taller."
);

impl Sparkline {
    /// Selects the multi-row drawing style (Builder Lite).
    ///
    /// [`SparkStyle::Bars`] (default) stacks eighth-block bars; [`SparkStyle::Line`]
    /// keeps the braille polyline band. One-row sparklines always draw blocks.
    #[must_use]
    pub fn with_style(mut self, style: SparkStyle) -> Self {
        self.core.spec_mut().spark_style = style;
        self
    }
}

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
    fn test_sparkline_new_defaults() {
        let spark = Sparkline::new(Rect::new(0, 0, 20, 1));
        assert_eq!(spark.spec().kind, crate::data::ChartKind::Sparkline);
        assert!(!spark.spec().show_axes);
        assert_eq!(spark.spec().spark_style, SparkStyle::Bars);
    }

    #[test]
    fn test_sparkline_data_update_appends_samples() {
        let mut spark = Sparkline::new(Rect::new(0, 0, 20, 1)).with_data_key("load");
        for (x, y) in [(0.0, 1.0), (1.0, 4.0), (2.0, 2.0)] {
            let mut update = Event::data(DataUpdate::sample("load", "cpu", x, y));
            spark.handle_event(&mut update);
        }
        assert_eq!(spark.series()[0].points.len(), 3);
        assert_eq!(spark.take_dirty_rect(), Some(Rect::new(0, 0, 20, 1)));
    }

    #[test]
    fn test_sparkline_draws_eighth_blocks() {
        let spark = Sparkline::new(Rect::new(0, 0, 20, 1))
            .with_y_range(0.0, 10.0)
            .with_series(vec![Series::new("load").with_points(vec![
                Point::new(0.0, 0.0),
                Point::new(1.0, 5.0),
                Point::new(2.0, 10.0),
            ])]);
        let rows = render(&spark, Rect::new(0, 0, 20, 1));
        let row = &rows[0];
        assert!(row.contains('▁'), "low sample must use a low block: {row}");
        assert!(
            row.contains('█'),
            "high sample must use a full block: {row}"
        );
    }

    #[test]
    fn test_sparkline_empty_draw_does_not_panic() {
        let spark = Sparkline::new(Rect::new(0, 0, 0, 0));
        let _ = render(&spark, Rect::new(0, 0, 4, 1));
    }

    #[test]
    fn test_sparkline_snapshot_block_levels() {
        let spark = Sparkline::new(Rect::new(0, 0, 12, 1))
            .with_y_range(0.0, 10.0)
            .with_series(vec![Series::new("load").with_points(vec![
                Point::new(0.0, 1.0),
                Point::new(1.0, 5.0),
                Point::new(2.0, 2.0),
                Point::new(3.0, 8.0),
            ])]);
        let rows = render(&spark, Rect::new(0, 0, 12, 1));
        assert_eq!(rows, vec!["▁▁▁▁▄▄▄▄▂▂▂▆"]);
    }

    #[test]
    fn test_sparkline_resolution_follows_resize() {
        let mut spark = Sparkline::new(Rect::new(0, 0, 20, 3))
            .with_x_range(0.0, 60.0)
            .with_series(vec![
                Series::new("mem").with_points(vec![Point::new(0.0, 1.0)])
            ]);
        let before = spark.resolution().expect("resolution with an x range");
        assert_eq!(before.columns, 20);
        assert!((before.x_step - 3.0).abs() < f64::EPSILON);
        assert_eq!(before.x_range, (0.0, 60.0));

        spark.set_bounds(Rect::new(0, 0, 60, 3));
        let after = spark.resolution().expect("resolution after resize");
        assert_eq!(after.columns, 60, "widening adds columns, not x range");
        assert!((after.x_step - 1.0).abs() < 1e-9);
        assert_eq!(after.x_range, before.x_range, "the time axis is unchanged");
    }

    #[test]
    fn test_sparkline_resolution_without_x_range_is_none() {
        let spark = Sparkline::new(Rect::new(0, 0, 20, 1));
        assert!(spark.resolution().is_none());
    }

    #[test]
    fn test_sparkline_line_style_fills_braille_band() {
        let spark = Sparkline::new(Rect::new(0, 0, 12, 3))
            .with_style(SparkStyle::Line)
            .with_y_range(0.0, 10.0)
            .with_series(vec![Series::new("load").with_points(vec![
                Point::new(0.0, 1.0),
                Point::new(1.0, 8.0),
                Point::new(2.0, 2.0),
                Point::new(3.0, 9.0),
            ])]);
        let rows = render(&spark, Rect::new(0, 0, 12, 3));
        let is_braille = |row: &str| row.chars().any(|c| ('\u{2800}'..='\u{28ff}').contains(&c));
        assert!(
            is_braille(&rows[1]) && is_braille(&rows[2]),
            "a 3-row sparkline must use both plot rows as a braille band: {rows:?}"
        );
    }

    #[test]
    fn test_sparkline_bars_snapshot_block_levels() {
        let spark = Sparkline::new(Rect::new(0, 0, 8, 4))
            .with_x_range(0.0, 7.0)
            .with_y_range(0.0, 10.0)
            .with_series(vec![Series::new("").with_points(vec![
                Point::new(0.0, 0.0),    // level 0 clamps to one eighth: ▁
                Point::new(1.0, 1.25),   // level 4: half-step ▄
                Point::new(2.0, 2.5),    // level 8: one full block
                Point::new(3.0, 6.25),   // level 20: 2 full blocks + ▄
                Point::new(4.0, 10.0),   // level 32: four full blocks
                Point::new(5.0, 3.75),   // level 12: 1 full block + ▄
                Point::new(7.0, 0.3125), // level 1: ▁
            ])]);
        let rows = render(&spark, Rect::new(0, 0, 8, 4));
        assert_eq!(rows, vec!["    █   ", "   ▄█   ", "   ██▄▄ ", "▁▄█████▁"]);
    }

    #[test]
    fn test_sparkline_multi_series_bands_stay_bottom_aligned() {
        let spark = Sparkline::new(Rect::new(0, 0, 12, 4))
            .with_y_range(0.0, 10.0)
            .with_series(vec![
                Series::new("a").with_points(vec![Point::new(0.0, 5.0)]),
                Series::new("b").with_points(vec![Point::new(1.0, 5.0)]),
            ]);
        let rows = render(&spark, Rect::new(0, 0, 12, 4));
        assert!(
            rows[1].trim().is_empty(),
            "spare rows stay above the bands: {rows:?}"
        );
        assert!(
            !rows[2].trim().is_empty() && !rows[3].trim().is_empty(),
            "the two compact bands sit on the bottom rows: {rows:?}"
        );
    }
}
