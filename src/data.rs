//! Data model for charts and gauges (`#44`).
//!
//! The types in this module describe *what* a data widget shows — samples,
//! ranges, units, thresholds — and deliberately contain no colours, glyphs or
//! cell encodings. A renderer decides *how* to draw them: the cell renderer
//! uses braille dots and block bars (see [`Canvas::draw_chart`]), while a
//! pixel or browser renderer can draw anti-aliased lines or SVG from the same
//! spec.
//!
//! Producers update a widget by dispatching [`DataUpdate`] values through the
//! deferred event queue ([`Event::data`](crate::view::Event::data)), so the
//! same path works for a timer, a channel-driven producer task or a test.
//!
//! [`Canvas::draw_chart`]: crate::canvas::Canvas::draw_chart

use crate::core::Rect;

/// One sample in data units.
///
/// `x` is the position along the horizontal axis (time or category index),
/// `y` is the measured value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Horizontal position in data units.
    pub x: f64,
    /// Measured value in data units.
    pub y: f64,
}

impl Point {
    /// Creates a sample.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// A named series of samples.
///
/// `palette` selects a pen from the theme's chart palette; it is a semantic
/// slot, not a colour, so skins own the actual colours.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Series {
    /// Legend label (empty hides it).
    pub label: String,
    /// Palette slot index into the theme's chart series pens.
    pub palette: usize,
    /// Samples, ordered by `x`.
    pub points: Vec<Point>,
}

impl Series {
    /// Creates an empty series with palette slot `0`.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            palette: 0,
            points: Vec::new(),
        }
    }

    /// Creates an empty series with an explicit palette slot.
    #[must_use]
    pub fn with_palette(label: impl Into<String>, palette: usize) -> Self {
        Self {
            label: label.into(),
            palette,
            points: Vec::new(),
        }
    }

    /// Replaces the samples and returns the series (Builder Lite).
    #[must_use]
    pub fn with_points(mut self, points: Vec<Point>) -> Self {
        self.points = points;
        self
    }

    /// Appends a sample.
    pub fn push(&mut self, point: Point) {
        self.points.push(point);
    }

    /// Number of samples.
    #[must_use]
    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// Whether the series has no samples.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }
}

/// Severity of a threshold or of a current value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Warning range (for example above 70 %).
    Warning,
    /// Critical range (for example above 90 %).
    Critical,
}

/// A horizontal threshold line in data units.
///
/// Values greater than or equal to `value` carry `severity`. When several
/// thresholds match, the highest one wins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Threshold {
    /// Threshold position in data units.
    pub value: f64,
    /// Severity of values at or above the threshold.
    pub severity: Severity,
}

impl Threshold {
    /// Creates a threshold.
    #[must_use]
    pub const fn new(value: f64, severity: Severity) -> Self {
        Self { value, severity }
    }
}

/// How a [`ChartSpec`] is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartKind {
    /// Braille polylines over a shared axis frame.
    #[default]
    Line,
    /// Block bars per sample.
    Bars,
    /// A block sparkline without axes: one block row per series, a multi-row band when taller.
    Sparkline,
}

/// How a multi-row sparkline uses its extra height.
///
/// A sparkline only one row per series always draws eighth blocks, whichever
/// style is selected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SparkStyle {
    /// Stacked vertical bars: full blocks from the bottom plus one partial top
    /// cell from the eighth blocks, eight levels per row.
    #[default]
    Bars,
    /// Braille polyline band (2 × 4 dots per cell).
    Line,
}

/// Everything a chart needs to render, independent of the renderer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartSpec {
    /// Drawing style.
    pub kind: ChartKind,
    /// Series to draw.
    pub series: Vec<Series>,
    /// Explicit x range; `None` derives it from the samples.
    pub x_range: Option<(f64, f64)>,
    /// Explicit y range; `None` derives it from the samples and thresholds.
    pub y_range: Option<(f64, f64)>,
    /// Unit appended to axis labels (for example `%`).
    pub unit: String,
    /// Unit appended to the x-axis min/max labels (for example `" s"`).
    pub x_unit: String,
    /// Optional title above the plot.
    pub title: String,
    /// Whether axis lines and labels are drawn.
    pub show_axes: bool,
    /// Whether a one-line legend is drawn when there is room.
    pub show_legend: bool,
    /// Threshold lines and their severities.
    pub thresholds: Vec<Threshold>,
    /// How a multi-row sparkline fills its band; ignored by other kinds.
    pub spark_style: SparkStyle,
}

impl ChartSpec {
    /// Creates an empty line chart.
    #[must_use]
    pub fn line() -> Self {
        Self {
            show_axes: true,
            ..Self::default()
        }
    }

    /// Creates an empty bar chart.
    #[must_use]
    pub fn bars() -> Self {
        Self {
            kind: ChartKind::Bars,
            show_axes: true,
            ..Self::default()
        }
    }

    /// Creates an empty sparkline.
    #[must_use]
    pub fn sparkline() -> Self {
        Self {
            kind: ChartKind::Sparkline,
            ..Self::default()
        }
    }

    /// Replaces the series (Builder Lite).
    #[must_use]
    pub fn with_series(mut self, series: Vec<Series>) -> Self {
        self.series = series;
        self
    }

    /// Sets the unit (Builder Lite).
    #[must_use]
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    /// Sets the unit appended to the x-axis min/max labels (Builder Lite).
    ///
    /// For example `" s"` turns `0` / `60` into `0 s` / `60 s`.
    #[must_use]
    pub fn with_x_unit(mut self, unit: impl Into<String>) -> Self {
        self.x_unit = unit.into();
        self
    }

    /// Sets the title (Builder Lite).
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets an explicit x range (Builder Lite).
    ///
    /// Overrides the sample extent, so a rolling window keeps a fixed width
    /// even while samples come and go.
    #[must_use]
    pub fn with_x_range(mut self, min: f64, max: f64) -> Self {
        self.x_range = Some((min, max));
        self
    }

    /// Sets an explicit y range (Builder Lite).
    #[must_use]
    pub fn with_y_range(mut self, min: f64, max: f64) -> Self {
        self.y_range = Some((min, max));
        self
    }

    /// Sets the thresholds (Builder Lite).
    #[must_use]
    pub fn with_thresholds(mut self, thresholds: Vec<Threshold>) -> Self {
        self.thresholds = thresholds;
        self
    }

    /// Selects the multi-row sparkline style (Builder Lite).
    #[must_use]
    pub fn with_spark_style(mut self, style: SparkStyle) -> Self {
        self.spark_style = style;
        self
    }

    /// Effective x range: explicit range, or the sample extent.
    ///
    /// Returns `None` when there is no sample to derive a range from.
    #[must_use]
    pub fn x_bounds(&self) -> Option<(f64, f64)> {
        self.x_range.or_else(|| {
            sample_extent(
                self.series
                    .iter()
                    .flat_map(|series| series.points.iter().map(|point| point.x)),
            )
        })
    }

    /// Effective y range: explicit range, or samples expanded by thresholds.
    ///
    /// The range is always non-degenerate; a flat series is padded so a line
    /// stays visible.
    #[must_use]
    pub fn y_bounds(&self) -> Option<(f64, f64)> {
        if let Some(range) = self.y_range {
            return Some(non_degenerate(range));
        }
        let samples = sample_extent(
            self.series
                .iter()
                .flat_map(|series| series.points.iter().map(|point| point.y)),
        );
        let mut range = match samples {
            Some((min, max)) => (min, max),
            None => return None,
        };
        for threshold in &self.thresholds {
            range = (range.0.min(threshold.value), range.1.max(threshold.value));
        }
        Some(non_degenerate(range))
    }

    /// Severity for a value, if it reaches a threshold.
    #[must_use]
    pub fn severity_at(&self, value: f64) -> Option<Severity> {
        severity_at(&self.thresholds, value)
    }

    /// The area left for the plot frame after the title and legend rows.
    ///
    /// Mirrors the cell renderer's layout, so [`Self::plot_columns`] and
    /// [`Self::resolution`] report the same column count the renderer uses.
    #[must_use]
    pub fn inner_area(&self, bounds: Rect) -> Rect {
        let mut inner = self.area_below_title(bounds);
        if self.has_legend_row(inner) {
            inner.height -= 1;
        }
        inner
    }

    /// Whether a title row is reserved above the plot.
    pub(crate) fn has_title_row(&self, bounds: Rect) -> bool {
        !self.title.is_empty() && bounds.height >= 2
    }

    /// The area below the title row, if one is reserved.
    pub(crate) fn area_below_title(&self, bounds: Rect) -> Rect {
        if self.has_title_row(bounds) {
            Rect::new(bounds.x, bounds.y + 1, bounds.width, bounds.height - 1)
        } else {
            bounds
        }
    }

    /// The legend row, when the renderer draws one.
    pub(crate) fn legend_row(&self, bounds: Rect) -> Option<u16> {
        let after_title = self.area_below_title(bounds);
        (self.inner_area(bounds).height < after_title.height)
            .then(|| after_title.bottom().saturating_sub(1))
    }

    /// Whether a legend row is reserved below the plot.
    pub(crate) fn has_legend_row(&self, inner: Rect) -> bool {
        self.show_legend
            && inner.height >= 4
            && self.series.iter().any(|series| !series.label.is_empty())
    }

    /// Width of the y-axis label gutter inside `inner`, zero when axes are off.
    #[must_use]
    pub fn axis_gutter(&self, inner: Rect) -> u16 {
        if !self.show_axes || inner.width < 8 || inner.height < 4 {
            return 0;
        }
        #[allow(clippy::cast_possible_truncation)]
        let label_width = self.y_bounds().map_or(0, |(min, max)| {
            [format_value(max, &self.unit), format_value(min, &self.unit)]
                .iter()
                .map(|label| label.len() as u16)
                .max()
                .unwrap_or(0)
        });
        (label_width + 2).max(3).min(inner.width / 3)
    }

    /// Number of plot columns a widget with `bounds` maps the x range onto.
    ///
    /// The x range is divided into this many time buckets; widening the widget
    /// adds columns (resolution) instead of stretching the same samples.
    #[must_use]
    pub fn plot_columns(&self, bounds: Rect) -> u16 {
        let inner = self.inner_area(bounds);
        inner.width.saturating_sub(self.axis_gutter(inner))
    }

    /// Resolution hint for a producer: columns and the x step per column.
    ///
    /// The bucket-per-column mapping is used by the `LineChart` and `Sparkline`
    /// renderers. Derive the sampling rate from this (`x_step`) so a producer
    /// feeds about one sample per column. Recomputed from `bounds` on every
    /// call, so it follows a resize. Returns `None` when there is no x range
    /// yet.
    #[must_use]
    pub fn resolution(&self, bounds: Rect) -> Option<ChartResolution> {
        let x_range = self.x_bounds()?;
        let columns = self.plot_columns(bounds);
        let span = x_range.1 - x_range.0;
        let x_step = if columns == 0 || span <= 0.0 {
            0.0
        } else {
            span / f64::from(columns)
        };
        Some(ChartResolution {
            columns,
            x_step,
            x_range,
        })
    }
}

/// Resolution of the x axis for a chart drawn at a given size.
///
/// The x range is divided into [`columns`](Self::columns) time buckets; several
/// samples that fall into one bucket are aggregated, and a bucket without a
/// sample holds the previous value, so the plotted range never opens a gap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartResolution {
    /// Plot columns the x range is divided into.
    pub columns: u16,
    /// x units covered by one column; `0.0` when the range is unknown.
    pub x_step: f64,
    /// The x range mapped onto the columns.
    pub x_range: (f64, f64),
}

/// How a [`GaugeSpec`] is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GaugeStyle {
    /// Horizontal bar with a fill and a track.
    #[default]
    Bar,
    /// Semi-circular barometer with a needle.
    Barometer,
}

/// Everything a gauge needs to render, independent of the renderer.
#[derive(Clone, Debug, PartialEq)]
pub struct GaugeSpec {
    /// Current value in data units.
    pub value: f64,
    /// Lower bound of the scale.
    pub min: f64,
    /// Upper bound of the scale.
    pub max: f64,
    /// Label shown before the value (for example `CPU`).
    pub label: String,
    /// Unit appended to the value (for example `%`).
    pub unit: String,
    /// Free-text detail shown in parentheses after the value (for example `5.1/8 GB`).
    pub detail: String,
    /// Drawing style.
    pub style: GaugeStyle,
    /// Thresholds for warning/critical colouring.
    pub thresholds: Vec<Threshold>,
}

impl Default for GaugeSpec {
    fn default() -> Self {
        Self {
            value: 0.0,
            min: 0.0,
            max: 100.0,
            label: String::new(),
            unit: String::new(),
            detail: String::new(),
            style: GaugeStyle::Bar,
            thresholds: Vec::new(),
        }
    }
}

impl GaugeSpec {
    /// Creates a bar gauge on a `0..=100` scale with a `%` unit.
    #[must_use]
    pub fn bar(value: f64, label: impl Into<String>) -> Self {
        Self {
            value,
            label: label.into(),
            unit: "%".to_owned(),
            ..Self::default()
        }
    }

    /// Creates a barometer gauge on a `0..=100` scale with a `%` unit.
    #[must_use]
    pub fn barometer(value: f64, label: impl Into<String>) -> Self {
        Self {
            style: GaugeStyle::Barometer,
            ..Self::bar(value, label)
        }
    }

    /// Creates a gauge on an explicit scale (Builder Lite).
    #[must_use]
    pub fn with_range(mut self, min: f64, max: f64) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    /// Sets the unit (Builder Lite).
    #[must_use]
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    /// Sets a free-text detail shown in parentheses after the value (Builder Lite).
    ///
    /// For example `"5.1/8 GB"` renders as `MEM 62% (5.1/8 GB)`.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// Sets the thresholds (Builder Lite).
    #[must_use]
    pub fn with_thresholds(mut self, thresholds: Vec<Threshold>) -> Self {
        self.thresholds = thresholds;
        self
    }

    /// Position on the scale as `0.0..=1.0`, clamped.
    #[must_use]
    pub fn fraction(&self) -> f64 {
        let span = self.max - self.min;
        if !span.is_finite() || span <= 0.0 {
            return 0.0;
        }
        ((self.value - self.min) / span).clamp(0.0, 1.0)
    }

    /// Severity of the current value, if any.
    #[must_use]
    pub fn severity(&self) -> Option<Severity> {
        severity_at(&self.thresholds, self.value)
    }
}

/// A live data update addressed to widgets by key.
///
/// Widgets expose a data key ([`LineChart::with_data_key`] and friends). A
/// [`DataUpdate`] whose key matches is applied and marks only that widget
/// dirty, so unrelated windows are not repainted.
///
/// [`LineChart::with_data_key`]: crate::line_chart::LineChart::with_data_key
#[derive(Clone, Debug, PartialEq)]
pub enum DataUpdate {
    /// Append one sample to a series (created when missing).
    Sample {
        /// Widget data key.
        key: String,
        /// Series label to append to.
        label: String,
        /// The sample.
        point: Point,
    },
    /// Replace all samples of a series.
    Series {
        /// Widget data key.
        key: String,
        /// Series label to replace.
        label: String,
        /// New samples.
        points: Vec<Point>,
    },
    /// Set a gauge value.
    Value {
        /// Widget data key.
        key: String,
        /// New value in data units.
        value: f64,
    },
    /// Set a gauge value plus a human-readable detail.
    Detail {
        /// Widget data key.
        key: String,
        /// New value in data units.
        value: f64,
        /// Detail shown in parentheses after the value.
        detail: String,
    },
}

impl DataUpdate {
    /// Creates a single-sample update.
    #[must_use]
    pub fn sample(key: impl Into<String>, label: impl Into<String>, x: f64, y: f64) -> Self {
        Self::Sample {
            key: key.into(),
            label: label.into(),
            point: Point::new(x, y),
        }
    }

    /// Creates a series-replacement update.
    #[must_use]
    pub fn series(key: impl Into<String>, label: impl Into<String>, points: Vec<Point>) -> Self {
        Self::Series {
            key: key.into(),
            label: label.into(),
            points,
        }
    }

    /// Creates a gauge-value update.
    #[must_use]
    pub fn value(key: impl Into<String>, value: f64) -> Self {
        Self::Value {
            key: key.into(),
            value,
        }
    }

    /// Creates a gauge update that sets the value and its human-readable detail.
    #[must_use]
    pub fn value_detail(key: impl Into<String>, value: f64, detail: impl Into<String>) -> Self {
        Self::Detail {
            key: key.into(),
            value,
            detail: detail.into(),
        }
    }

    /// The widget key this update is addressed to.
    #[must_use]
    pub fn key(&self) -> &str {
        match self {
            Self::Sample { key, .. }
            | Self::Series { key, .. }
            | Self::Value { key, .. }
            | Self::Detail { key, .. } => key,
        }
    }

    /// The series label, for sample and series updates.
    #[must_use]
    pub fn label(&self) -> Option<&str> {
        match self {
            Self::Sample { label, .. } | Self::Series { label, .. } => Some(label),
            Self::Value { .. } | Self::Detail { .. } => None,
        }
    }
}

/// Formats a value with its unit, trimming trailing zeros.
#[must_use]
pub(crate) fn format_value(value: f64, unit: &str) -> String {
    let value = if value.abs() >= 100.0 {
        format!("{value:.0}")
    } else if value.abs() >= 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    };
    let value = if value.contains('.') {
        value.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        value
    };
    if unit.is_empty() {
        value
    } else {
        format!("{value}{unit}")
    }
}

fn severity_at(thresholds: &[Threshold], value: f64) -> Option<Severity> {
    let mut best: Option<Threshold> = None;
    for threshold in thresholds {
        if value >= threshold.value {
            best = Some(match best {
                Some(current) if current.value >= threshold.value => current,
                _ => *threshold,
            });
        }
    }
    best.map(|threshold| threshold.severity)
}

fn sample_extent(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    let mut extent: Option<(f64, f64)> = None;
    for value in values {
        if !value.is_finite() {
            continue;
        }
        extent = Some(match extent {
            Some((min, max)) => (min.min(value), max.max(value)),
            None => (value, value),
        });
    }
    extent
}

fn non_degenerate((min, max): (f64, f64)) -> (f64, f64) {
    if (max - min).abs() > f64::EPSILON {
        (min, max)
    } else {
        let pad = if min.abs() > 1.0 {
            min.abs() * 0.1
        } else {
            1.0
        };
        (min - pad, max + pad)
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn test_point_new() {
        let point = Point::new(1.5, 42.0);
        assert_eq!(point.x, 1.5);
        assert_eq!(point.y, 42.0);
    }

    #[test]
    fn test_chart_spec_line_defaults_to_axes() {
        let spec = ChartSpec::line();
        assert_eq!(spec.kind, ChartKind::Line);
        assert!(spec.show_axes);
        assert!(spec.series.is_empty());
    }

    #[test]
    fn test_chart_spec_bars_and_sparkline_kind() {
        assert_eq!(ChartSpec::bars().kind, ChartKind::Bars);
        assert_eq!(ChartSpec::sparkline().kind, ChartKind::Sparkline);
        assert!(!ChartSpec::sparkline().show_axes);
    }

    #[test]
    fn test_chart_spec_sparkline_defaults_to_bar_style() {
        assert_eq!(ChartSpec::sparkline().spark_style, SparkStyle::Bars);
        assert_eq!(
            ChartSpec::sparkline()
                .with_spark_style(SparkStyle::Line)
                .spark_style,
            SparkStyle::Line
        );
    }

    #[test]
    fn test_chart_spec_with_x_range_overrides_sample_extent() {
        let spec = ChartSpec::line()
            .with_series(vec![
                Series::new("a").with_points(vec![Point::new(3.0, 1.0), Point::new(7.0, 2.0)])
            ])
            .with_x_range(0.0, 60.0);
        assert_eq!(spec.x_bounds(), Some((0.0, 60.0)));
    }

    #[test]
    fn test_chart_spec_x_bounds_from_samples() {
        let spec = ChartSpec::line().with_series(vec![
            Series::new("a").with_points(vec![Point::new(3.0, 1.0), Point::new(7.0, 2.0)]),
            Series::new("b").with_points(vec![Point::new(1.0, 5.0)]),
        ]);
        assert_eq!(spec.x_bounds(), Some((1.0, 7.0)));
    }

    #[test]
    fn test_chart_spec_y_bounds_includes_thresholds() {
        let spec = ChartSpec::line()
            .with_series(vec![
                Series::new("cpu").with_points(vec![Point::new(0.0, 10.0), Point::new(1.0, 40.0)])
            ])
            .with_thresholds(vec![Threshold::new(90.0, Severity::Critical)]);
        let (min, max) = spec.y_bounds().expect("bounds");
        assert_eq!(min, 10.0);
        assert_eq!(max, 90.0);
    }

    #[test]
    fn test_chart_spec_flat_series_y_range_is_non_degenerate() {
        let spec =
            ChartSpec::line()
                .with_series(vec![Series::new("flat")
                    .with_points(vec![Point::new(0.0, 5.0), Point::new(1.0, 5.0)])]);
        let (min, max) = spec.y_bounds().expect("bounds");
        assert!(max > min, "a flat series must still get a visible range");
    }

    #[test]
    fn test_chart_spec_y_bounds_empty_without_samples_or_range() {
        assert_eq!(ChartSpec::line().y_bounds(), None);
    }

    #[test]
    fn test_chart_spec_severity_at_picks_highest_matching_threshold() {
        let spec = ChartSpec::line().with_thresholds(vec![
            Threshold::new(70.0, Severity::Warning),
            Threshold::new(90.0, Severity::Critical),
        ]);
        assert_eq!(spec.severity_at(10.0), None);
        assert_eq!(spec.severity_at(70.0), Some(Severity::Warning));
        assert_eq!(spec.severity_at(95.0), Some(Severity::Critical));
    }

    #[test]
    fn test_gauge_fraction_clamps() {
        let gauge = GaugeSpec::bar(150.0, "CPU");
        assert_eq!(gauge.fraction(), 1.0);
        let gauge = GaugeSpec::bar(-5.0, "CPU");
        assert_eq!(gauge.fraction(), 0.0);
    }

    #[test]
    fn test_gauge_fraction_handles_zero_span() {
        let gauge = GaugeSpec::bar(5.0, "flat").with_range(5.0, 5.0);
        assert_eq!(gauge.fraction(), 0.0);
    }

    #[test]
    fn test_gauge_severity() {
        let gauge = GaugeSpec::barometer(92.0, "MEM")
            .with_thresholds(vec![Threshold::new(90.0, Severity::Critical)]);
        assert_eq!(gauge.severity(), Some(Severity::Critical));
        assert_eq!(gauge.style, GaugeStyle::Barometer);
    }

    #[test]
    fn test_data_update_key_and_label() {
        let update = DataUpdate::sample("monitor", "cpu", 1.0, 42.0);
        assert_eq!(update.key(), "monitor");
        assert_eq!(update.label(), Some("cpu"));
        assert_eq!(DataUpdate::value("monitor", 3.0).label(), None);
    }

    #[test]
    fn test_series_push_and_len() {
        let mut series = Series::new("cpu");
        assert!(series.is_empty());
        series.push(Point::new(0.0, 1.0));
        assert_eq!(series.len(), 1);
        assert!(!series.is_empty());
    }

    #[test]
    fn test_format_value_trims_trailing_zeros() {
        assert_eq!(format_value(42.0, "%"), "42%");
        assert_eq!(format_value(12.5, "%"), "12.5%");
        assert_eq!(format_value(3.25, ""), "3.25");
        assert_eq!(format_value(1234.0, "%"), "1234%");
        assert_eq!(format_value(100.0, "%"), "100%");
    }

    #[test]
    fn test_chart_spec_x_unit_builder_persists() {
        let spec = ChartSpec::line().with_x_unit(" s");
        assert_eq!(spec.x_unit, " s");
        assert_eq!(ChartSpec::default().x_unit, "");
    }

    #[test]
    fn test_chart_spec_x_unit_does_not_change_format_value() {
        let spec = ChartSpec::line().with_x_unit(" s");
        assert_eq!(format_value(60.0, &spec.unit), "60");
    }

    #[test]
    fn test_gauge_spec_detail_builder_persists() {
        let spec = GaugeSpec::bar(62.0, "MEM").with_detail("5.1/8 GB");
        assert_eq!(spec.detail, "5.1/8 GB");
        assert_eq!(GaugeSpec::default().detail, "");
    }

    #[test]
    fn test_data_update_value_detail_key_and_label() {
        let update = DataUpdate::value_detail("monitor", 62.0, "5.1/8 GB");
        assert_eq!(update.key(), "monitor");
        assert_eq!(update.label(), None);
        assert_eq!(
            update,
            DataUpdate::Detail {
                key: "monitor".to_owned(),
                value: 62.0,
                detail: "5.1/8 GB".to_owned(),
            }
        );
    }
}
