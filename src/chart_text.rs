//! Cell-based fallback rendering for the semantic chart and gauge primitives.
//!
//! Charts are drawn with braille dots (2 × 4 dots per cell) so a terminal gets
//! a high-resolution line without a pixel backend; gauges use block elements.
//! Everything here is theme-driven and clipped by the caller's `clip`, and no
//! glyph or colour leaks into the neutral [`ChartSpec`] / [`GaugeSpec`] types.
//!
//! [`ChartSpec`]: crate::data::ChartSpec
//! [`GaugeSpec`]: crate::data::GaugeSpec

use crate::canvas::Canvas;
use crate::core::{Rect, Style};
use crate::data::{
    format_value, ChartKind, ChartSpec, GaugeSpec, GaugeStyle, Series, Severity, SparkStyle,
};
use crate::theme;

/// Braille dot bit for each sub-cell position, indexed `[row][column]`.
///
/// A braille cell is a 2 × 4 dot matrix:
///
/// ```text
/// 1 4
/// 2 5
/// 3 6
/// 7 8
/// ```
const BRAILLE_DOTS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

/// Vertical eighth blocks, used for partial bar heights (index 1..=7).
const EIGHTHS_DOWN: [char; 8] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇'];

/// Horizontal eighth blocks, used for partial bar widths (index 1..=7).
const EIGHTHS_RIGHT: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];

/// Sparkline levels: a full block for the top of the range (index 8).
const SPARK_LEVELS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Theme pens resolved once per draw.
struct Pens {
    axis: Style,
    label: Style,
    series: Vec<Style>,
    warning: Style,
    critical: Style,
    track: Style,
}

impl Pens {
    fn current() -> Self {
        theme::with_current(|theme| Self {
            axis: theme.chart_axis,
            label: theme.chart_label,
            series: theme.chart_series.clone(),
            warning: theme.chart_warning,
            critical: theme.chart_critical,
            track: theme.chart_gauge_track,
        })
    }

    fn series(&self, index: usize) -> Style {
        if self.series.is_empty() {
            return self.label;
        }
        self.series[index % self.series.len()]
    }

    fn severity(&self, severity: Option<Severity>) -> Style {
        match severity {
            Some(Severity::Warning) => self.warning,
            Some(Severity::Critical) => self.critical,
            None => self.series(0),
        }
    }
}

/// Draws a chart with the cell fallback.
pub(crate) fn draw_chart<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    spec: &ChartSpec,
    clip: Rect,
) {
    let area = rect.intersection(clip);
    if area.is_empty() {
        return;
    }
    canvas.fill(area, ' ', theme::with_current(|t| t.window_interior));
    if spec.kind == ChartKind::Sparkline {
        draw_sparkline(canvas, rect, spec, area);
        return;
    }

    let pens = Pens::current();
    let inner = spec.inner_area(rect);

    if spec.has_title_row(rect) {
        let title_row = Rect::new(rect.x, rect.y, rect.width, 1);
        put_clamped(
            canvas,
            rect.x,
            rect.y,
            &spec.title,
            pens.label,
            title_row,
            area,
        );
    }

    let legend_row = spec.legend_row(rect);

    let x_bounds = spec.x_bounds();
    let y_bounds = spec.y_bounds();

    let mut plot = inner;
    let mut x_label_row = None;
    let axes = spec.show_axes && inner.width >= 8 && inner.height >= 4;
    if axes {
        let gutter = spec.axis_gutter(inner);
        plot = Rect::new(
            inner.x + gutter,
            inner.y,
            inner.width.saturating_sub(gutter),
            inner.height.saturating_sub(2),
        );
        if plot.height == 0 {
            plot = Rect::new(
                inner.x + gutter,
                inner.y,
                inner.width.saturating_sub(gutter),
                1,
            );
        }
        x_label_row = Some(plot.bottom() + 1);
        draw_axes(
            canvas, inner, plot, x_bounds, y_bounds, &spec.unit, &pens, area,
        );
    }

    if plot.is_empty() {
        draw_legend(canvas, rect, legend_row, spec, &pens, area);
        return;
    }

    match (x_bounds, y_bounds) {
        (Some(x_bounds), Some(y_bounds)) => {
            draw_thresholds(canvas, plot, spec, y_bounds, &pens, area);
            match spec.kind {
                ChartKind::Line => draw_lines(canvas, plot, spec, x_bounds, y_bounds, &pens, area),
                ChartKind::Bars => draw_bars(canvas, plot, spec, x_bounds, y_bounds, &pens, area),
                ChartKind::Sparkline => {}
            }
            draw_x_labels(
                canvas,
                plot,
                x_label_row,
                x_bounds,
                &spec.x_unit,
                &pens,
                area,
            );
        }
        _ => {
            put_centered(canvas, plot, "(no data)", pens.label, area);
        }
    }

    draw_legend(canvas, rect, legend_row, spec, &pens, area);
}

/// Draws a gauge with the cell fallback.
pub(crate) fn draw_gauge<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    spec: &GaugeSpec,
    clip: Rect,
) {
    let area = rect.intersection(clip);
    if area.is_empty() {
        return;
    }
    canvas.fill(area, ' ', theme::with_current(|t| t.window_interior));
    let pens = Pens::current();
    match spec.style {
        GaugeStyle::Bar => draw_bar_gauge(canvas, rect, spec, &pens, area),
        GaugeStyle::Barometer => draw_barometer(canvas, rect, spec, &pens, area),
    }
}

// ============================================================================
// Chart parts
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn draw_axes<C: Canvas + ?Sized>(
    canvas: &mut C,
    inner: Rect,
    plot: Rect,
    x_bounds: Option<(f64, f64)>,
    y_bounds: Option<(f64, f64)>,
    unit: &str,
    pens: &Pens,
    clip: Rect,
) {
    let axis_x = plot.x.saturating_sub(1);
    for y in inner.y..plot.bottom() {
        canvas.put_char(axis_x, y, '│', pens.axis, clip);
    }
    for x in axis_x..plot.right() {
        canvas.put_char(x, plot.bottom(), '─', pens.axis, clip);
    }
    canvas.put_char(axis_x, plot.bottom(), '└', pens.axis, clip);

    if let Some((min, max)) = y_bounds {
        let right = plot.x.saturating_sub(2);
        let top = format_value(max, unit);
        put_right(canvas, inner.x, inner.y, &top, right, pens.label, clip);
        let bottom = format_value(min, unit);
        put_right(
            canvas,
            inner.x,
            plot.bottom().saturating_sub(1),
            &bottom,
            right,
            pens.label,
            clip,
        );
    }

    // The x labels themselves are drawn later, once the row is known.
    let _ = x_bounds;
}

fn draw_x_labels<C: Canvas + ?Sized>(
    canvas: &mut C,
    plot: Rect,
    row: Option<u16>,
    x_bounds: (f64, f64),
    x_unit: &str,
    pens: &Pens,
    clip: Rect,
) {
    let Some(row) = row else {
        return;
    };
    let min = format!("{}{}", format_value(x_bounds.0, ""), x_unit);
    let max = format!("{}{}", format_value(x_bounds.1, ""), x_unit);
    put_right(
        canvas,
        plot.x,
        row,
        &max,
        plot.right().saturating_sub(1),
        pens.label,
        clip,
    );
    if min.len() + max.len() < usize::from(plot.width) {
        let row_rect = Rect::new(plot.x, row, plot.width, 1);
        put_clamped(canvas, plot.x, row, &min, pens.label, row_rect, clip);
    }
}

fn draw_thresholds<C: Canvas + ?Sized>(
    canvas: &mut C,
    plot: Rect,
    spec: &ChartSpec,
    y_bounds: (f64, f64),
    pens: &Pens,
    clip: Rect,
) {
    let span = y_bounds.1 - y_bounds.0;
    if span <= 0.0 {
        return;
    }
    for threshold in &spec.thresholds {
        if threshold.value < y_bounds.0 || threshold.value > y_bounds.1 {
            continue;
        }
        let fraction = (threshold.value - y_bounds.0) / span;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let offset = ((1.0 - fraction) * f64::from(plot.height.saturating_sub(1))).round() as u16;
        let row = plot.y + offset.min(plot.height.saturating_sub(1));
        let style = pens.severity(Some(threshold.severity));
        for x in plot.x..plot.right() {
            canvas.put_char(x, row, '·', style, clip);
        }
    }
}

fn draw_lines<C: Canvas + ?Sized>(
    canvas: &mut C,
    plot: Rect,
    spec: &ChartSpec,
    x_bounds: (f64, f64),
    y_bounds: (f64, f64),
    pens: &Pens,
    clip: Rect,
) {
    let width = usize::from(plot.width);
    let height = usize::from(plot.height);
    if width == 0 || height == 0 {
        return;
    }
    let mut masks: Vec<Vec<u8>> = spec
        .series
        .iter()
        .map(|_| vec![0u8; width * height])
        .collect();

    for (index, series) in spec.series.iter().enumerate() {
        let mask = &mut masks[index];
        let mut previous: Option<(i32, i32)> = None;
        let columns = bucket_columns(series, x_bounds, width, BucketAgg::Mean);
        for (col, value) in columns.iter().enumerate() {
            let Some(value) = value else {
                continue;
            };
            let sub_x = bucket_sub_x(col, width);
            let sub_y = map_y_sub(*value, y_bounds, height);
            match previous {
                Some((from_x, from_y)) => {
                    bresenham(mask, width, height, from_x, from_y, sub_x, sub_y);
                }
                None => set_dot(mask, width, height, sub_x, sub_y),
            }
            previous = Some((sub_x, sub_y));
        }
    }

    for row in 0..height {
        for col in 0..width {
            let mut glyph = ' ';
            let mut style = None;
            for (index, series) in spec.series.iter().enumerate() {
                let bits = masks[index][row * width + col];
                if bits != 0 {
                    glyph = braille_char(bits);
                    style = Some(pens.series(series.palette));
                }
            }
            if let Some(style) = style {
                #[allow(clippy::cast_possible_truncation)]
                canvas.put_char(plot.x + col as u16, plot.y + row as u16, glyph, style, clip);
            }
        }
    }
}

fn draw_bars<C: Canvas + ?Sized>(
    canvas: &mut C,
    plot: Rect,
    spec: &ChartSpec,
    x_bounds: (f64, f64),
    y_bounds: (f64, f64),
    pens: &Pens,
    clip: Rect,
) {
    let slots = spec
        .series
        .iter()
        .map(Series::len)
        .max()
        .unwrap_or(0)
        .max(1);
    #[allow(clippy::cast_possible_truncation)]
    let slot_width = (usize::from(plot.width) / slots).max(1) as u16;
    #[allow(clippy::cast_possible_truncation)]
    let series_count = spec.series.len().max(1) as u16;
    let bar_width = (slot_width / series_count).max(1);
    let span = y_bounds.1 - y_bounds.0;

    for (index, series) in spec.series.iter().enumerate() {
        #[allow(clippy::cast_possible_truncation)]
        let offset = index as u16 * bar_width;
        for point in &series.points {
            let fraction = if span <= 0.0 {
                0.0
            } else {
                ((point.y - y_bounds.0) / span).clamp(0.0, 1.0)
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let slot = ((point.x - x_bounds.0) / (x_bounds.1 - x_bounds.0).max(f64::EPSILON)
                * f64::from(slots.saturating_sub(1) as u16))
            .round() as u16;
            let x = (plot.x + slot * slot_width + offset).min(plot.right().saturating_sub(1));
            let style = pens.severity(spec.severity_at(point.y));
            draw_bar_column(canvas, plot, x, bar_width, fraction, style, clip);
        }
    }
}

fn draw_bar_column<C: Canvas + ?Sized>(
    canvas: &mut C,
    plot: Rect,
    x: u16,
    width: u16,
    fraction: f64,
    style: Style,
    clip: Rect,
) {
    if plot.height == 0 {
        return;
    }
    let total = fraction * f64::from(plot.height);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let full = total.floor() as u16;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let eighth = ((total - f64::from(full)) * 8.0).round() as usize;
    for row in 0..plot.height {
        let from_bottom = row;
        let glyph = if from_bottom < full.min(plot.height) {
            '█'
        } else if from_bottom == full && eighth > 0 {
            EIGHTHS_DOWN[eighth.min(7)]
        } else {
            continue;
        };
        let y = plot.bottom().saturating_sub(1 + row);
        for dx in 0..width {
            if x + dx < plot.right() {
                canvas.put_char(x + dx, y, glyph, style, clip);
            }
        }
    }
}

fn draw_sparkline<C: Canvas + ?Sized>(canvas: &mut C, rect: Rect, spec: &ChartSpec, clip: Rect) {
    if rect.is_empty() {
        return;
    }
    let pens = Pens::current();
    let Some(x_bounds) = spec.x_bounds() else {
        return;
    };
    let Some(y_bounds) = spec.y_bounds() else {
        return;
    };

    // Reserve the top row for a title and the current value when the widget is
    // tall enough and the spec actually carries a header.
    let has_header = rect.height >= 2
        && (!spec.title.is_empty() || spec.series.iter().any(|series| !series.label.is_empty()));
    let mut plot = rect;
    if has_header {
        let header = Rect::new(rect.x, rect.y, rect.width, 1);
        if !spec.title.is_empty() {
            put_clamped(
                canvas,
                header.x,
                header.y,
                &spec.title,
                pens.label,
                header,
                clip,
            );
        }
        if let Some(point) = spec
            .series
            .iter()
            .find(|series| !series.is_empty())
            .and_then(|series| series.points.last())
        {
            let current = format_value(point.y, &spec.unit);
            put_right(
                canvas,
                header.x,
                header.y,
                &current,
                header.right(),
                pens.label,
                clip,
            );
        }
        plot = Rect::new(rect.x, rect.y + 1, rect.width, rect.height - 1);
    }

    let width = usize::from(plot.width);
    #[allow(clippy::cast_possible_truncation)]
    let series_count = u16::try_from(spec.series.len().max(1)).unwrap_or(u16::MAX);
    // A compact sparkline keeps one block row per series. When the widget is
    // taller than that, every series gets a bottom-aligned multi-row band, so
    // the extra height adds vertical resolution instead of leaving blank rows.
    // The band is drawn as stacked bars (default) or as a braille polyline,
    // selected by `spec.spark_style`. Bands stay bottom-aligned, so growing the
    // widget adds rows above the compact layout instead of shifting it.
    let band_height = (plot.height / series_count).max(1);
    let used_rows = band_height.saturating_mul(series_count).min(plot.height);
    let first_band_y = plot.bottom().saturating_sub(used_rows);

    for (index, series) in spec.series.iter().enumerate() {
        #[allow(clippy::cast_possible_truncation)]
        let band_y = first_band_y.saturating_add((index as u16).saturating_mul(band_height));
        let band_h = band_height.min(plot.bottom().saturating_sub(band_y));
        if band_h == 0 {
            continue;
        }
        if band_h == 1 {
            draw_sparkline_row(
                canvas, plot.x, band_y, width, spec, series, x_bounds, y_bounds, &pens, clip,
            );
            continue;
        }
        match spec.spark_style {
            SparkStyle::Bars => draw_sparkline_bars(
                canvas,
                Rect::new(plot.x, band_y, plot.width, band_h),
                spec,
                series,
                x_bounds,
                y_bounds,
                &pens,
                clip,
            ),
            SparkStyle::Line => draw_sparkline_band(
                canvas,
                Rect::new(plot.x, band_y, plot.width, band_h),
                spec,
                series,
                x_bounds,
                y_bounds,
                &pens,
                clip,
            ),
        }
    }
}

/// Draws one compact block row of a single series (eighth blocks, one cell per
/// x position).
#[allow(clippy::too_many_arguments)]
fn draw_sparkline_row<C: Canvas + ?Sized>(
    canvas: &mut C,
    x: u16,
    y: u16,
    width: usize,
    spec: &ChartSpec,
    series: &Series,
    x_bounds: (f64, f64),
    y_bounds: (f64, f64),
    pens: &Pens,
    clip: Rect,
) {
    let span = y_bounds.1 - y_bounds.0;
    let columns = bucket_columns(series, x_bounds, width, BucketAgg::Max);
    for (col, value) in columns.iter().enumerate() {
        let Some(value) = value else {
            continue;
        };
        let fraction = if span <= 0.0 {
            0.0
        } else {
            ((value - y_bounds.0) / span).clamp(0.0, 1.0)
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let level = (fraction * 8.0).round() as usize;
        let glyph = SPARK_LEVELS[level.clamp(1, 8)];
        let style = pens.severity(spec.severity_at(*value));
        #[allow(clippy::cast_possible_truncation)]
        canvas.put_char(x + col as u16, y, glyph, style, clip);
    }
}

/// Draws one series as stacked eighth-block bars filling a multi-row band.
///
/// Each row contributes eight levels, so a four-row band resolves 32 heights
/// instead of the braille band's 16. Full blocks stack from the bottom and the
/// topmost partial cell uses the matching eighth block (level 4 is `▄`). Every
/// column keeps the threshold severity colour of its sample; cells above the
/// bar keep the background pen.
#[allow(
    clippy::too_many_arguments,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn draw_sparkline_bars<C: Canvas + ?Sized>(
    canvas: &mut C,
    band: Rect,
    spec: &ChartSpec,
    series: &Series,
    x_bounds: (f64, f64),
    y_bounds: (f64, f64),
    pens: &Pens,
    clip: Rect,
) {
    let width = usize::from(band.width);
    let height = usize::from(band.height);
    if width == 0 || height == 0 {
        return;
    }
    let span = y_bounds.1 - y_bounds.0;
    let levels = height * 8;
    let columns = bucket_columns(series, x_bounds, width, BucketAgg::Max);
    for (col, value) in columns.iter().enumerate() {
        let Some(value) = value else {
            continue;
        };
        let fraction = if span <= 0.0 {
            0.0
        } else {
            ((value - y_bounds.0) / span).clamp(0.0, 1.0)
        };
        // A present sample always shows at least one eighth, matching the
        // compact one-row rendering where zero draws `▁`.
        let level = ((fraction * levels as f64).round() as usize).clamp(1, levels);
        let style = pens.severity(spec.severity_at(*value));
        let full = level / 8;
        let partial = level % 8;
        let x = band.x + col as u16;
        for row in 0..full {
            let y = band.bottom() - 1 - row as u16;
            canvas.put_char(x, y, '█', style, clip);
        }
        if partial > 0 {
            let y = band.bottom() - 1 - full as u16;
            canvas.put_char(x, y, EIGHTHS_DOWN[partial], style, clip);
        }
    }
}

/// Draws one series as a braille polyline filling a multi-row sparkline band.
///
/// Dots keep the threshold severity colour of the sample that painted them:
/// normal, warning and critical each get their own mask (critical wins in a
/// cell painted by several classes), so a tall sparkline stays consistent with
/// the compact block row.
#[allow(clippy::too_many_arguments)]
fn draw_sparkline_band<C: Canvas + ?Sized>(
    canvas: &mut C,
    band: Rect,
    spec: &ChartSpec,
    series: &Series,
    x_bounds: (f64, f64),
    y_bounds: (f64, f64),
    pens: &Pens,
    clip: Rect,
) {
    let width = usize::from(band.width);
    let height = usize::from(band.height);
    if width == 0 || height == 0 {
        return;
    }
    let mut masks = [
        vec![0u8; width * height],
        vec![0u8; width * height],
        vec![0u8; width * height],
    ];
    let mut previous: Option<(i32, i32)> = None;
    let columns = bucket_columns(series, x_bounds, width, BucketAgg::Mean);
    for (col, value) in columns.iter().enumerate() {
        let Some(value) = value else {
            continue;
        };
        let sub_x = bucket_sub_x(col, width);
        let sub_y = map_y_sub(*value, y_bounds, height);
        let class = match spec.severity_at(*value) {
            Some(Severity::Critical) => 2,
            Some(Severity::Warning) => 1,
            None => 0,
        };
        match previous {
            Some((from_x, from_y)) => {
                bresenham(
                    &mut masks[class],
                    width,
                    height,
                    from_x,
                    from_y,
                    sub_x,
                    sub_y,
                );
            }
            None => set_dot(&mut masks[class], width, height, sub_x, sub_y),
        }
        previous = Some((sub_x, sub_y));
    }
    for row in 0..height {
        for col in 0..width {
            let cell = row * width + col;
            let (bits, style) = if masks[2][cell] != 0 {
                (masks[2][cell], pens.critical)
            } else if masks[1][cell] != 0 {
                (masks[1][cell], pens.warning)
            } else {
                (masks[0][cell], pens.series(series.palette))
            };
            if bits != 0 {
                #[allow(clippy::cast_possible_truncation)]
                canvas.put_char(
                    band.x + col as u16,
                    band.y + row as u16,
                    braille_char(bits),
                    style,
                    clip,
                );
            }
        }
    }
}

fn draw_legend<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    row: Option<u16>,
    spec: &ChartSpec,
    pens: &Pens,
    clip: Rect,
) {
    let Some(row) = row else {
        return;
    };
    let mut x = rect.x;
    for series in &spec.series {
        if series.label.is_empty() {
            continue;
        }
        let pen = pens.series(series.palette);
        let label = format!("■ {}", series.label);
        #[allow(clippy::cast_possible_truncation)]
        let width = u16::try_from(label.chars().count()).unwrap_or(u16::MAX);
        if x + width > rect.right() {
            break;
        }
        put_clamped(canvas, x, row, &label, pen, rect, clip);
        x = x.saturating_add(width + 1);
    }
}

// ============================================================================
// Gauges
// ============================================================================

fn gauge_text(spec: &GaugeSpec) -> String {
    let value = format_value(spec.value, &spec.unit);
    let base = if spec.label.is_empty() {
        value
    } else {
        format!("{} {value}", spec.label)
    };
    if spec.detail.is_empty() {
        base
    } else {
        format!("{base} ({})", spec.detail)
    }
}

fn draw_bar_gauge<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    spec: &GaugeSpec,
    pens: &Pens,
    clip: Rect,
) {
    let style = pens.severity(spec.severity());
    let text = gauge_text(spec);

    if rect.height == 1 {
        let text_len = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
        let bar_width = if rect.width > text_len + 2 {
            rect.width.saturating_sub(text_len + 1)
        } else {
            rect.width
        };
        draw_horizontal_bar(
            canvas,
            rect.x,
            rect.y,
            bar_width,
            spec.fraction(),
            style,
            pens,
            clip,
        );
        if rect.width > text_len + 2 {
            put_clamped(
                canvas,
                rect.right().saturating_sub(text_len),
                rect.y,
                &text,
                pens.label,
                rect,
                clip,
            );
        }
        return;
    }

    put_clamped(canvas, rect.x, rect.y, &text, pens.label, rect, clip);
    let bar = Rect::new(
        rect.x,
        rect.y + 1,
        rect.width,
        rect.height.saturating_sub(1),
    );
    if bar.is_empty() {
        return;
    }
    let total = spec.fraction() * f64::from(bar.width) * f64::from(bar.height);
    for row in 0..bar.height {
        let y = bar.bottom().saturating_sub(1 + row);
        let before = f64::from(row) * f64::from(bar.width);
        let in_row = (total - before).clamp(0.0, f64::from(bar.width));
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let full_cells = in_row.floor() as u16;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let eighth = ((in_row - f64::from(full_cells)) * 8.0).round() as usize;
        for dx in 0..bar.width {
            let (glyph, pen) = if dx < full_cells {
                ('█', style)
            } else if dx == full_cells && eighth > 0 && full_cells < bar.width {
                (EIGHTHS_RIGHT[eighth.min(7)], style)
            } else {
                ('░', pens.track)
            };
            canvas.put_char(bar.x + dx, y, glyph, pen, clip);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_horizontal_bar<C: Canvas + ?Sized>(
    canvas: &mut C,
    x: u16,
    y: u16,
    width: u16,
    fraction: f64,
    style: Style,
    pens: &Pens,
    clip: Rect,
) {
    let total = fraction * f64::from(width);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let full = total.floor() as u16;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let eighth = ((total - f64::from(full)) * 8.0).round() as usize;
    for dx in 0..width {
        let (glyph, pen) = if dx < full.min(width) {
            ('█', style)
        } else if dx == full && eighth > 0 {
            (EIGHTHS_RIGHT[eighth.min(7)], style)
        } else {
            ('░', pens.track)
        };
        canvas.put_char(x + dx, y, glyph, pen, clip);
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
fn draw_barometer<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    spec: &GaugeSpec,
    pens: &Pens,
    clip: Rect,
) {
    if rect.width < 6 || rect.height < 4 {
        draw_bar_gauge(canvas, rect, spec, pens, clip);
        return;
    }
    let style = pens.severity(spec.severity());
    let width = usize::from(rect.width);
    let height = usize::from(rect.height);
    let sub_width = (width * 2) as i32;
    let sub_height = (height * 4) as i32;
    let center_x = sub_width / 2;
    let center_y = sub_height - 1;
    let radius = (sub_width / 2 - 1).min(sub_height - 2).max(2);
    let mut arc = vec![0u8; width * height];
    let mut needle = vec![0u8; width * height];

    // Semi-circle from 180° to 0°.
    for step in 0..=360 {
        let angle = std::f64::consts::PI - f64::from(step) * std::f64::consts::PI / 360.0;
        for offset in 0..=1 {
            let r = radius - offset;
            #[allow(clippy::cast_possible_truncation)]
            let x = center_x + (f64::from(r) * angle.cos()).round() as i32;
            #[allow(clippy::cast_possible_truncation)]
            let y = center_y - (f64::from(r) * angle.sin()).round() as i32;
            set_dot(&mut arc, width, height, x, y);
        }
    }

    // Quarter ticks.
    for quarter in 0..=4 {
        let fraction = f64::from(quarter) / 4.0;
        let angle = std::f64::consts::PI - fraction * std::f64::consts::PI;
        for r in (radius - 3).max(1)..=radius {
            #[allow(clippy::cast_possible_truncation)]
            let x = center_x + (f64::from(r) * angle.cos()).round() as i32;
            #[allow(clippy::cast_possible_truncation)]
            let y = center_y - (f64::from(r) * angle.sin()).round() as i32;
            set_dot(&mut arc, width, height, x, y);
        }
    }

    // Needle.
    let angle = std::f64::consts::PI - spec.fraction() * std::f64::consts::PI;
    let tip_radius = f64::from((radius - 2).max(1));
    #[allow(clippy::cast_possible_truncation)]
    let tip_x = center_x + (tip_radius * angle.cos()).round() as i32;
    #[allow(clippy::cast_possible_truncation)]
    let tip_y = center_y - (tip_radius * angle.sin()).round() as i32;
    bresenham(&mut needle, width, height, center_x, center_y, tip_x, tip_y);

    for row in 0..height {
        for col in 0..width {
            let bits = needle[row * width + col];
            let (mask, pen) = if bits != 0 {
                (bits, style)
            } else {
                (arc[row * width + col], pens.axis)
            };
            if mask != 0 {
                #[allow(clippy::cast_possible_truncation)]
                canvas.put_char(
                    rect.x + col as u16,
                    rect.y + row as u16,
                    braille_char(mask),
                    pen,
                    clip,
                );
            }
        }
    }

    if !spec.label.is_empty() && height >= 5 {
        put_centered(
            canvas,
            Rect::new(rect.x, rect.y, rect.width, 1),
            &spec.label,
            pens.label,
            clip,
        );
    }
    let value = format_value(spec.value, &spec.unit);
    let display = if spec.detail.is_empty() {
        value
    } else {
        let with_detail = format!("{value} ({})", spec.detail);
        if with_detail.chars().count() <= usize::from(rect.width) {
            with_detail
        } else {
            value
        }
    };
    let value_row = rect.y + rect.height.saturating_sub(2);
    put_centered(
        canvas,
        Rect::new(rect.x, value_row, rect.width, 1),
        &display,
        pens.label,
        clip,
    );
}

// ============================================================================
// Braille / geometry helpers
// ============================================================================

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn map_y_sub(value: f64, (min, max): (f64, f64), cells: usize) -> i32 {
    let span = max - min;
    if span.abs() <= f64::EPSILON || cells == 0 {
        return 0;
    }
    let sub = (cells * 4).saturating_sub(1);
    let fraction = ((value - min) / span).clamp(0.0, 1.0);
    ((1.0 - fraction) * sub as f64)
        .round()
        .clamp(0.0, sub as f64) as i32
}

/// How several samples that fall into the same column are combined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BucketAgg {
    /// The tallest sample wins (bars).
    Max,
    /// Arithmetic mean (lines).
    Mean,
}

/// Column index for `value` in `width` time buckets.
///
/// The x range is divided into `width` buckets, so widening a widget adds
/// buckets (resolution) instead of stretching the same samples across the
/// plot. Values at or beyond the right edge clamp onto the last column.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn bucket_index(value: f64, (min, max): (f64, f64), width: usize) -> usize {
    if width == 0 {
        return 0;
    }
    let span = max - min;
    if span.abs() <= f64::EPSILON {
        return 0;
    }
    let index = ((value - min) / span * width as f64).floor();
    if !index.is_finite() {
        return 0;
    }
    index.clamp(0.0, (width - 1) as f64) as usize
}

/// Aggregates a series into one value per column.
///
/// Every column inside the data range gets a value: samples sharing a column
/// are combined by `agg`, and a column without a sample holds the previous
/// value. Columns before the first and after the last sample stay empty, so
/// the trend never invents data outside the measured range.
fn bucket_columns(
    series: &Series,
    x_bounds: (f64, f64),
    width: usize,
    agg: BucketAgg,
) -> Vec<Option<f64>> {
    let mut columns = vec![None; width];
    if width == 0 {
        return columns;
    }
    let mut counts = vec![0_u32; width];
    for point in &series.points {
        if !point.x.is_finite() || !point.y.is_finite() {
            continue;
        }
        let col = bucket_index(point.x, x_bounds, width);
        columns[col] = Some(match (agg, columns[col]) {
            (BucketAgg::Max, Some(current)) => current.max(point.y),
            (BucketAgg::Mean, Some(sum)) => sum + point.y,
            (_, None) => point.y,
        });
        counts[col] += 1;
    }
    if agg == BucketAgg::Mean {
        for (value, &count) in columns.iter_mut().zip(&counts) {
            if let Some(sum) = value {
                if count > 1 {
                    #[allow(clippy::cast_precision_loss)]
                    {
                        *sum /= f64::from(count);
                    }
                }
            }
        }
    }
    hold_previous(&mut columns);
    columns
}

/// Fills empty columns between the first and the last sample by holding the
/// previous value; empty columns before the first and after the last stay
/// empty.
fn hold_previous(columns: &mut [Option<f64>]) {
    let Some(last) = columns.iter().rposition(Option::is_some) else {
        return;
    };
    let mut previous = None;
    for value in &mut columns[..=last] {
        match *value {
            Some(current) => previous = Some(current),
            None => *value = previous,
        }
    }
}

/// Dot column for a bucket: the middle of its two braille sub-columns.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
fn bucket_sub_x(col: usize, width: usize) -> i32 {
    (col * 2 + 1).min(width * 2 - 1) as i32
}

fn set_dot(mask: &mut [u8], width: usize, height: usize, x: i32, y: i32) {
    if x < 0 || y < 0 {
        return;
    }
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
    let (x, y) = (x as usize, y as usize);
    if x >= width * 2 || y >= height * 4 {
        return;
    }
    let cell = (y / 4) * width + x / 2;
    mask[cell] |= BRAILLE_DOTS[y % 4][x % 2];
}

fn bresenham(mask: &mut [u8], width: usize, height: usize, x0: i32, y0: i32, x1: i32, y1: i32) {
    let (mut x, mut y) = (x0, y0);
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut error = dx + dy;
    loop {
        set_dot(mask, width, height, x, y);
        if x == x1 && y == y1 {
            break;
        }
        let doubled = 2 * error;
        if doubled >= dy {
            error += dy;
            x += sx;
        }
        if doubled <= dx {
            error += dx;
            y += sy;
        }
    }
}

fn braille_char(bits: u8) -> char {
    char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ')
}

// ============================================================================
// Text helpers
// ============================================================================

/// Writes `text` at `(x, y)`, truncated to `bounds` and clipped to `clip`.
fn put_clamped<C: Canvas + ?Sized>(
    canvas: &mut C,
    x: u16,
    y: u16,
    text: &str,
    style: Style,
    bounds: Rect,
    clip: Rect,
) {
    if y < bounds.y || y >= bounds.bottom() || x < bounds.x || x >= bounds.right() {
        return;
    }
    let max_chars = usize::from(bounds.right().saturating_sub(x));
    let truncated: String = text.chars().take(max_chars).collect();
    canvas.draw_text(x, y, &truncated, style, clip);
}

/// Writes `text` right-aligned so it ends at `right`.
fn put_right<C: Canvas + ?Sized>(
    canvas: &mut C,
    left: u16,
    y: u16,
    text: &str,
    right: u16,
    style: Style,
    clip: Rect,
) {
    #[allow(clippy::cast_possible_truncation)]
    let len = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
    let x = right.saturating_sub(len);
    if x >= left {
        canvas.draw_text(x, y, text, style, clip);
    }
}

/// Writes `text` centered inside `rect`.
fn put_centered<C: Canvas + ?Sized>(
    canvas: &mut C,
    rect: Rect,
    text: &str,
    style: Style,
    clip: Rect,
) {
    if rect.width == 0 {
        return;
    }
    #[allow(clippy::cast_possible_truncation)]
    let len = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
    if len > rect.width {
        put_clamped(canvas, rect.x, rect.y, text, style, rect, clip);
        return;
    }
    let x = rect.x + (rect.width - len) / 2;
    canvas.draw_text(x, rect.y, text, style, clip);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::CellCanvas;
    use crate::core::{Buffer, Color};
    use crate::data::{Point, Threshold};

    fn expected_bg() -> Color {
        crate::theme::with_current(|t| t.window_interior.bg.unwrap_or(Color::Reset))
    }

    #[test]
    fn test_draw_chart_primitive_fills_area_with_window_background() {
        let area = Rect::new(0, 0, 24, 8);
        let spec = ChartSpec::line().with_y_range(0.0, 100.0);
        let mut buffer = Buffer::empty(area);
        let mut canvas = CellCanvas::new(&mut buffer);
        canvas.draw_chart(area, &spec, area);
        for y in 0..area.height {
            for x in 0..area.width {
                assert_eq!(buffer[(x, y)].bg, expected_bg(), "({x},{y})");
            }
        }
    }

    #[test]
    fn test_draw_gauge_primitive_fills_area_with_window_background() {
        let area = Rect::new(0, 0, 24, 4);
        let spec = GaugeSpec::bar(42.0, "MEM");
        let mut buffer = Buffer::empty(area);
        let mut canvas = CellCanvas::new(&mut buffer);
        canvas.draw_gauge(area, &spec, area);
        for y in 0..area.height {
            for x in 0..area.width {
                assert_eq!(buffer[(x, y)].bg, expected_bg(), "({x},{y})");
            }
        }
    }

    #[test]
    fn test_braille_char_uses_dot_bits() {
        assert_eq!(braille_char(0), '⠀');
        assert_eq!(braille_char(0x01), '⠁');
        assert_eq!(braille_char(0xFF), '⣿');
    }

    #[test]
    fn test_set_dot_maps_corner_bits() {
        let mut mask = vec![0u8; 1];
        set_dot(&mut mask, 1, 1, 0, 0);
        assert_eq!(mask[0], 0x01);
        set_dot(&mut mask, 1, 1, 1, 3);
        assert_eq!(mask[0], 0x01 | 0x80);
    }

    #[test]
    fn test_set_dot_ignores_out_of_bounds() {
        let mut mask = vec![0u8; 1];
        set_dot(&mut mask, 1, 1, -1, 0);
        set_dot(&mut mask, 1, 1, 2, 0);
        set_dot(&mut mask, 1, 1, 0, 4);
        assert_eq!(mask[0], 0);
    }

    #[test]
    fn test_bresenham_draws_horizontal_line() {
        let mut mask = vec![0u8; 2];
        bresenham(&mut mask, 2, 1, 0, 0, 3, 0);
        assert_eq!(mask[0], 0x01 | 0x08);
        assert_eq!(mask[1], 0x01 | 0x08);
    }

    #[test]
    fn test_map_y_sub_inverts_axis() {
        assert_eq!(map_y_sub(0.0, (0.0, 10.0), 2), 7);
        assert_eq!(map_y_sub(10.0, (0.0, 10.0), 2), 0);
    }

    #[test]
    fn test_bucket_index_uses_width_buckets_and_clamps() {
        assert_eq!(bucket_index(0.0, (0.0, 10.0), 5), 0);
        assert_eq!(bucket_index(4.0, (0.0, 10.0), 5), 2);
        assert_eq!(bucket_index(9.99, (0.0, 10.0), 5), 4);
        assert_eq!(bucket_index(10.0, (0.0, 10.0), 5), 4);
        assert_eq!(bucket_index(-5.0, (0.0, 10.0), 4), 0);
        assert_eq!(bucket_index(50.0, (0.0, 10.0), 4), 3);
    }

    #[test]
    fn test_bucket_columns_aggregate_bars_by_max() {
        let series = Series::new("s").with_points(vec![
            Point::new(0.1, 1.0),
            Point::new(0.2, 4.0),
            Point::new(0.9, 2.0),
        ]);
        let columns = bucket_columns(&series, (0.0, 10.0), 5, BucketAgg::Max);
        assert_eq!(
            columns[0],
            Some(4.0),
            "bars keep the tallest sample per bucket"
        );
        assert!(
            columns[1..].iter().all(Option::is_none),
            "no data after the last sample: {columns:?}"
        );
    }

    #[test]
    fn test_bucket_columns_aggregate_lines_by_mean_and_hold() {
        let series = Series::new("s").with_points(vec![
            Point::new(0.0, 10.0),
            Point::new(0.5, 20.0),
            Point::new(5.0, 30.0),
        ]);
        let columns = bucket_columns(&series, (0.0, 10.0), 10, BucketAgg::Mean);
        assert_eq!(columns[0], Some(15.0), "lines average samples per bucket");
        assert_eq!(
            columns[4],
            Some(15.0),
            "sparse columns hold the previous sample"
        );
        assert_eq!(columns[5], Some(30.0));
        assert!(
            columns[6..].iter().all(Option::is_none),
            "no data after the last sample: {columns:?}"
        );
    }

    #[test]
    fn test_hold_previous_stays_inside_data_range() {
        let mut columns = vec![None, Some(1.0), None, Some(3.0), None];
        hold_previous(&mut columns);
        assert_eq!(columns, vec![None, Some(1.0), Some(1.0), Some(3.0), None]);
    }

    #[test]
    fn test_gauge_text_includes_detail() {
        let spec = GaugeSpec::bar(62.0, "MEM").with_detail("5.1/8 GB");
        assert_eq!(gauge_text(&spec), "MEM 62% (5.1/8 GB)");
        let plain = GaugeSpec::bar(62.0, "MEM");
        assert_eq!(gauge_text(&plain), "MEM 62%");
    }

    fn render_chart(spec: &ChartSpec, area: Rect) -> Vec<String> {
        let mut buffer = Buffer::empty(area);
        draw_chart(&mut CellCanvas::new(&mut buffer), area, spec, area);
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn test_sparkline_header_shows_title_and_current_value() {
        let spec = ChartSpec::sparkline()
            .with_title("CPU")
            .with_unit("%")
            .with_y_range(0.0, 100.0)
            .with_series(vec![
                Series::new("load").with_points(vec![Point::new(0.0, 10.0), Point::new(1.0, 42.0)])
            ]);
        let rows = render_chart(&spec, Rect::new(0, 0, 20, 2));
        assert!(
            rows[0].contains("CPU"),
            "title on header row: {:?}",
            rows[0]
        );
        assert!(
            rows[0].contains("42%"),
            "current value right-aligned on header row: {:?}",
            rows[0]
        );
        assert!(
            rows[1].chars().any(|c| c != ' '),
            "spark blocks must stay on the second row: {:?}",
            rows[1]
        );
    }

    #[test]
    fn test_sparkline_height_one_is_unchanged_by_header() {
        let spec = ChartSpec::sparkline()
            .with_title("CPU")
            .with_unit("%")
            .with_y_range(0.0, 10.0)
            .with_series(vec![Series::new("load").with_points(vec![
                Point::new(0.0, 1.0),
                Point::new(1.0, 5.0),
                Point::new(2.0, 2.0),
                Point::new(3.0, 8.0),
            ])]);
        let rows = render_chart(&spec, Rect::new(0, 0, 12, 1));
        assert_eq!(rows, vec!["▁▁▁▁▄▄▄▄▂▂▂▆"]);
    }

    #[test]
    fn test_sparkline_widening_keeps_range_and_fills_columns() {
        let spec = ChartSpec::sparkline()
            .with_x_range(0.0, 60.0)
            .with_y_range(0.0, 100.0)
            .with_series(vec![
                Series::new("MEM").with_points(vec![Point::new(0.0, 40.0), Point::new(5.0, 60.0)])
            ]);
        for width in [20_u16, 48, 80] {
            let area = Rect::new(0, 0, width, 3);
            let rows = render_chart(&spec, area);
            let bottom = rows.last().expect("bottom row");
            let drawn: Vec<usize> = bottom
                .chars()
                .enumerate()
                .filter(|(_, glyph)| *glyph != ' ')
                .map(|(col, _)| col)
                .collect();
            let last = bucket_index(5.0, (0.0, 60.0), usize::from(width));
            assert_eq!(
                drawn,
                (0..=last).collect::<Vec<_>>(),
                "width {width}: every column inside the data range is drawn: {bottom:?}"
            );
        }
    }

    #[test]
    fn test_sparkline_band_keeps_threshold_severity_colour() {
        let spec = ChartSpec::sparkline()
            .with_y_range(0.0, 100.0)
            .with_thresholds(vec![Threshold::new(50.0, Severity::Warning)])
            .with_series(vec![
                Series::new("MEM").with_points(vec![Point::new(0.0, 90.0), Point::new(1.0, 90.0)])
            ]);
        let area = Rect::new(0, 0, 12, 3);
        let mut buffer = Buffer::empty(area);
        draw_chart(&mut CellCanvas::new(&mut buffer), area, &spec, area);
        let warning = crate::theme::with_current(|t| t.chart_warning.fg);
        let coloured = (1..area.height)
            .any(|y| (0..area.width).any(|x| warning.is_some_and(|pen| buffer[(x, y)].fg == pen)));
        assert!(
            coloured,
            "multi-row sparkline band must keep the warning threshold pen {warning:?}: {:?}",
            (1..area.height)
                .map(|y| (0..area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_x_labels_include_unit() {
        let spec = ChartSpec::line()
            .with_x_unit(" s")
            .with_y_range(0.0, 100.0)
            .with_series(vec![
                Series::new("t").with_points(vec![Point::new(0.0, 10.0), Point::new(60.0, 40.0)])
            ]);
        let rows = render_chart(&spec, Rect::new(0, 0, 24, 7));
        let labels = &rows[6];
        assert!(labels.contains("0 s"), "min x label with unit: {labels:?}");
        assert!(labels.contains("60 s"), "max x label with unit: {labels:?}");
    }

    #[test]
    fn test_plot_columns_matches_rendered_axis_width() {
        let spec = ChartSpec::line()
            .with_unit("%")
            .with_y_range(0.0, 100.0)
            .with_series(vec![
                Series::new("t").with_points(vec![Point::new(0.0, 10.0), Point::new(60.0, 90.0)])
            ]);
        let area = Rect::new(0, 0, 40, 8);
        let rows = render_chart(&spec, area);
        let axis = &rows[6];
        let drawn = axis.chars().filter(|c| matches!(c, '─' | '└')).count();
        assert_eq!(
            drawn,
            usize::from(spec.plot_columns(area)) + 1,
            "plot_columns must match the rendered axis width: {axis:?}"
        );
    }

    #[test]
    fn test_line_chart_sparse_samples_fill_every_column_in_range() {
        let spec = ChartSpec::line()
            .with_x_range(0.0, 60.0)
            .with_y_range(0.0, 100.0)
            .with_series(vec![
                Series::new("t").with_points(vec![Point::new(0.0, 20.0), Point::new(6.0, 60.0)])
            ]);
        let area = Rect::new(0, 0, 40, 8);
        let rows = render_chart(&spec, area);
        let columns = usize::from(spec.plot_columns(area));
        let gutter = usize::from(area.width) - columns;
        let last = bucket_index(6.0, (0.0, 60.0), columns);
        let plot_rows = &rows[..6];
        for col in 0..=last {
            assert!(
                plot_rows.iter().any(|row| row
                    .chars()
                    .nth(gutter + col)
                    .is_some_and(|glyph| glyph != ' ')),
                "column {col} inside the data range is empty: {rows:?}"
            );
        }
        for col in (last + 1)..columns {
            assert!(
                plot_rows.iter().all(|row| row
                    .chars()
                    .nth(gutter + col)
                    .is_some_and(|glyph| glyph == ' ')),
                "column {col} after the last sample must stay empty: {rows:?}"
            );
        }
    }

    #[test]
    fn test_chart_keeps_top_y_axis_label() {
        let spec = ChartSpec::line()
            .with_unit("%")
            .with_y_range(0.0, 100.0)
            .with_series(vec![
                Series::new("t").with_points(vec![Point::new(0.0, 10.0), Point::new(60.0, 90.0)])
            ]);
        let rows = render_chart(&spec, Rect::new(0, 0, 40, 8));
        assert!(
            rows.iter().any(|row| row.contains("100%")),
            "top y label 100% must be visible: {rows:?}"
        );
        assert!(
            rows.iter()
                .any(|row| row.contains("0%") && !row.contains("100%")),
            "bottom y label 0% must be visible on another row: {rows:?}"
        );
    }

    fn render_gauge_bar(spec: &GaugeSpec, area: Rect) -> Vec<String> {
        let mut buffer = Buffer::empty(area);
        draw_bar_gauge(
            &mut CellCanvas::new(&mut buffer),
            area,
            spec,
            &Pens::current(),
            area,
        );
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn test_bar_gauge_fills_left_to_right_then_track() {
        let spec = GaugeSpec::bar(50.0, "");
        let rows = render_gauge_bar(&spec, Rect::new(0, 0, 10, 2));
        assert_eq!(rows[1], "█████░░░░░", "50% fills half the row: {rows:?}");
    }

    #[test]
    fn test_bar_gauge_zero_percent_is_all_track() {
        let spec = GaugeSpec::bar(0.0, "");
        let rows = render_gauge_bar(&spec, Rect::new(0, 0, 10, 2));
        assert_eq!(rows[1], "░░░░░░░░░░", "0% is all track: {rows:?}");
    }

    #[test]
    fn test_bar_gauge_multi_row_fills_bottom_up() {
        let spec = GaugeSpec::bar(50.0, "");
        let rows = render_gauge_bar(&spec, Rect::new(0, 0, 4, 4));
        assert_eq!(rows[3], "████", "bottom row full: {rows:?}");
        assert_eq!(rows[2], "██░░", "next row half: {rows:?}");
        assert_eq!(rows[1], "░░░░", "top row empty: {rows:?}");
    }

    #[test]
    fn test_bar_gauge_low_value_is_one_partial_cell_not_whole_row() {
        let spec = GaugeSpec::bar(8.0, "");
        let rows = render_gauge_bar(&spec, Rect::new(0, 0, 10, 2));
        let row = &rows[1];
        assert!(row.contains('░'), "rest of the row is track: {row:?}");
        assert!(
            row.chars()
                .collect::<Vec<_>>()
                .windows(2)
                .any(|pair| pair[0] != pair[1]),
            "8% must not paint one glyph across the whole row: {row:?}"
        );
        assert!(
            row.chars().next().is_some_and(|c| c != '░' && c != '█'),
            "first cell is a partial block: {row:?}"
        );
    }
}
