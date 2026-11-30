//! Chart bounds (#93).
//!
//! A chart lays out from its own rectangle and never draws outside it, and a
//! window that is squeezed smaller than its content and grown back must return
//! every chart to its slot instead of leaving it oversized and clipped.

use turbo_tui::prelude::*;

/// Marker written into the whole canvas before a widget draws. Anything left
/// outside the widget rectangle proves the widget wrote beyond its bounds.
const SENTINEL: char = '~';

fn series() -> Vec<Series> {
    vec![Series::new("cpu").with_points(vec![
        Point::new(0.0, 10.0),
        Point::new(30.0, 55.0),
        Point::new(60.0, 90.0),
    ])]
}

/// One widget per chart kind, all with axes, title, legend and thresholds so
/// every layout path (gutter, labels, legend, bands) is exercised.
fn charts() -> Vec<Box<dyn View>> {
    let thresholds = vec![Threshold::new(70.0, Severity::Warning)];
    vec![
        Box::new(
            LineChart::new(Rect::ZERO)
                .with_title("CPU (%)")
                .with_unit("%")
                .with_x_unit(" s")
                .with_x_range(0.0, 60.0)
                .with_y_range(0.0, 100.0)
                .with_legend(true)
                .with_thresholds(thresholds.clone())
                .with_series(series()),
        ),
        Box::new(
            BarChart::new(Rect::ZERO)
                .with_title("Requests")
                .with_x_range(0.0, 60.0)
                .with_y_range(0.0, 100.0)
                .with_legend(true)
                .with_thresholds(thresholds.clone())
                .with_series(series()),
        ),
        Box::new(
            Sparkline::new(Rect::ZERO)
                .with_title("MEM")
                .with_unit("%")
                .with_x_range(0.0, 60.0)
                .with_y_range(0.0, 100.0)
                .with_series(series()),
        ),
        Box::new(
            Sparkline::new(Rect::ZERO)
                .with_style(SparkStyle::Line)
                .with_x_range(0.0, 60.0)
                .with_y_range(0.0, 100.0)
                .with_series(series()),
        ),
    ]
}

/// Draws `widget` at `bounds` inside a much larger canvas and asserts that no
/// cell outside `bounds` was touched. The clip handed to the widget is the
/// whole canvas, so only the widget's own layout keeps it inside.
fn assert_draws_inside_bounds(widget: &mut dyn View, canvas: Rect, bounds: Rect, label: &str) {
    let mut buffer = Buffer::empty(canvas);
    for y in canvas.y..canvas.bottom() {
        for x in canvas.x..canvas.right() {
            let cell = buffer
                .cell_mut(Position::new(x, y))
                .expect("cell in canvas");
            cell.set_char(SENTINEL);
        }
    }

    widget.set_bounds(bounds);
    widget.draw(&mut CellCanvas::new(&mut buffer), canvas);

    for y in canvas.y..canvas.bottom() {
        for x in canvas.x..canvas.right() {
            let position = Position::new(x, y);
            if bounds.contains(position) {
                continue;
            }
            let cell = buffer.cell(position).expect("cell in canvas");
            assert_eq!(
                cell.symbol().chars().next(),
                Some(SENTINEL),
                "{label} wrote at {position:?}, outside its bounds {bounds:?}"
            );
        }
    }
}

#[test]
fn test_charts_never_draw_outside_their_bounds() {
    let canvas = Rect::new(0, 0, 90, 40);
    // A range of interior sizes, including very small and degenerate ones.
    let sizes = [
        (0, 0),
        (1, 1),
        (2, 1),
        (3, 2),
        (5, 3),
        (7, 2),
        (8, 4),
        (9, 5),
        (12, 6),
        (20, 4),
        (24, 8),
        (49, 6),
        (90, 1),
        (1, 30),
        (0, 12),
        (12, 0),
    ];

    for (kind, chart) in charts().iter_mut().enumerate() {
        for &(width, height) in &sizes {
            let bounds = Rect::new(3, 2, width, height);
            assert_draws_inside_bounds(
                chart.as_mut(),
                canvas,
                bounds,
                &format!("chart {kind} at {width}x{height}"),
            );
        }
    }
}

/// The demo "System monitor" layout: two gauges, a six-row chart, a four-row
/// sparkline pinned to the bottom.
fn monitor_window() -> Window {
    let mut window = Window::new(Rect::new(16, 2, 52, 16), "System monitor").with_min_size(30, 16);
    window.add(Box::new(Gauge::new(Rect::new(1, 0, 49, 2))));
    window.add(Box::new(Gauge::new(Rect::new(1, 2, 49, 2))));
    window.add(Box::new(
        LineChart::new(Rect::new(1, 4, 49, 6))
            .with_title("CPU history (60 s)")
            .with_x_range(0.0, 60.0)
            .with_y_range(0.0, 100.0)
            .with_legend(true)
            .with_series(series()),
    ));
    window.add(Box::new(
        Sparkline::new(Rect::new(1, 10, 49, 4))
            .with_grow_mode(GrowMode::GROW_HI_X | GrowMode::GROW_LO_Y | GrowMode::GROW_HI_Y)
            .with_title("MEM history (60 s)")
            .with_x_range(0.0, 60.0)
            .with_y_range(0.0, 100.0)
            .with_series(series()),
    ));
    window
}

fn child_bounds(window: &Window) -> Vec<Rect> {
    window
        .interior()
        .children()
        .iter()
        .map(|child| child.bounds())
        .collect()
}

#[test]
fn test_chart_slots_survive_squeeze_and_regrow() {
    let mut window = monitor_window();
    let original = child_bounds(&window);
    assert_eq!(original.len(), 4);

    // Sizes a tile/cascade or a programmatic layout can produce. Two of them
    // squeeze the window below the content height, which used to clamp the
    // chart and sparkline to height 0 and make the next grow overshoot.
    let sizes = [
        (52, 16),
        (30, 16),
        (52, 8),
        (36, 6),
        (52, 16),
        (70, 24),
        (52, 16),
    ];
    for &(width, height) in &sizes {
        window.set_bounds(Rect::new(16, 2, width, height));
        let interior = window.interior().bounds();
        for (index, bounds) in child_bounds(&window).iter().enumerate() {
            if bounds.is_empty() {
                continue;
            }
            assert!(
                bounds.x >= interior.x && bounds.right() <= interior.right(),
                "child {index} leaves the interior horizontally at window {width}x{height}: \
                 {bounds:?} vs {interior:?}"
            );
            assert!(
                bounds.y >= interior.y && bounds.bottom() <= interior.bottom(),
                "child {index} leaves the interior vertically at window {width}x{height}: \
                 {bounds:?} vs {interior:?}"
            );
        }
    }

    // Back at the original size, every slot is restored exactly. Before #93 the
    // chart grew to the full interior height and the sparkline to twice its
    // height, so both were clipped at the window edge.
    window.set_bounds(Rect::new(16, 2, 52, 16));
    assert_eq!(child_bounds(&window), original);
}
