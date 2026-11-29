//! Golden rendering tests for the Dual UI display list (#92).
//!
//! The demo scene is recorded through `RecordingCanvas`, decoded headlessly by
//! `turbo_tui::web::reference::render_frame` and compared cell by cell (symbol
//! and style) with the terminal buffer the cell canvas produced. Scenarios:
//! the initial scene, after a real window drag, after a resize, and with a
//! chart window partly off the desktop.
//!
//! A mismatch means the recording lost something the browser needs: geometry,
//! text, styles, layer membership or clipping.

#![cfg(feature = "web")]

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use turbo_tui::application::Application;
use turbo_tui::canvas::CellCanvas;
use turbo_tui::command::CM_QUIT;
use turbo_tui::core::{Buffer, Position, Rect};
use turbo_tui::data::{GaugeSpec, Point, Series};
use turbo_tui::gauge::Gauge;
use turbo_tui::line_chart::LineChart;
use turbo_tui::menu_bar::{menu_bar_from_menus, Menu, MenuItem};
use turbo_tui::sparkline::Sparkline;
use turbo_tui::static_text::StaticText;
use turbo_tui::status_bar::{status_bar_from_items, StatusItem};
use turbo_tui::theme::{self, Theme};
use turbo_tui::view::{Event, View};
use turbo_tui::web::protocol::{BaseMetric, Op};
use turbo_tui::window::Window;

fn screen() -> Rect {
    Rect::new(0, 0, 80, 24)
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Event {
    Event::mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

/// The demo scene: menu bar, status bar, a content window and a data window.
fn demo_app() -> Application {
    theme::set(Theme::turbo_vision());
    let mut app = Application::new(screen());
    app.set_menu_bar(menu_bar_from_menus(
        screen(),
        vec![Menu::new("~F~ile", vec![MenuItem::new("~Q~uit", CM_QUIT)])],
    ));
    app.set_status_bar(status_bar_from_items(
        screen(),
        vec![StatusItem::new("~F1~ Help", 1, 0)],
    ));

    let mut editor_window = Window::new(Rect::new(2, 2, 45, 16), "Editor — main.rs");
    editor_window.add(Box::new(StaticText::new(
        Rect::new(1, 1, 40, 1),
        "fn main() {",
    )));
    editor_window.add(Box::new(StaticText::new(
        Rect::new(1, 2, 40, 1),
        "    println!(\"hello\");",
    )));
    editor_window.add(Box::new(StaticText::new(Rect::new(1, 3, 40, 1), "}")));
    app.add_window(editor_window);

    let mut data_window = Window::new(Rect::new(50, 3, 28, 14), "System monitor");
    data_window.add(Box::new(
        LineChart::new(Rect::new(1, 1, 24, 6))
            .with_title("CPU")
            .with_unit("%")
            .with_y_range(0.0, 100.0)
            .with_series(vec![
                Series::new("user").with_points(vec![Point::new(0.0, 10.0), Point::new(1.0, 42.0)]),
                Series::new("system")
                    .with_points(vec![Point::new(0.0, 5.0), Point::new(1.0, 18.0)]),
            ]),
    ));
    data_window
        .add(Box::new(Gauge::new(Rect::new(1, 8, 24, 1)).with_spec(
            GaugeSpec::bar(62.0, "MEM").with_detail("5.1/8 GB"),
        )));
    data_window.add(Box::new(
        Sparkline::new(Rect::new(1, 10, 24, 1)).with_series(vec![
            Series::new("load").with_points(vec![Point::new(0.0, 1.0), Point::new(1.0, 3.0)])
        ]),
    ));
    app.add_window(data_window);
    app
}

/// Renders the app into a fresh terminal buffer with a forced full repaint.
fn terminal_buffer(app: &mut Application) -> Buffer {
    let area = app.screen_size();
    app.invalidate_rect(area);
    let mut buffer = Buffer::empty(area);
    app.draw(&mut CellCanvas::new(&mut buffer));
    buffer
}

fn assert_matches(app: &mut Application, context: &str) {
    let expected = terminal_buffer(app);
    let frame = app.record_frame(BaseMetric::default());
    let actual = turbo_tui::web::reference::render_frame(&frame);

    assert_eq!(expected.area, actual.area, "{context}: buffer size");
    // The announced desktop must cover the menu and status bar rows too.
    assert_eq!(
        (frame.desktop.cols, frame.desktop.rows),
        (expected.area.width, expected.area.height),
        "{context}: announced desktop size"
    );

    let mut differences = Vec::new();
    for y in 0..expected.area.height {
        for x in 0..expected.area.width {
            let position = Position::new(x, y);
            let want = expected.cell(position).expect("terminal cell");
            let got = actual.cell(position).expect("decoded cell");
            if want.symbol() != got.symbol() || want.style() != got.style() {
                differences.push(format!(
                    "({x},{y}) terminal {:?}/{:?} != web {:?}/{:?}",
                    want.symbol(),
                    want.style(),
                    got.symbol(),
                    got.style()
                ));
                if differences.len() == 20 {
                    break;
                }
            }
        }
        if differences.len() == 20 {
            break;
        }
    }
    assert!(
        differences.is_empty(),
        "{context}: display list differs from the terminal buffer:\n{}",
        differences.join("\n")
    );
}

#[test]
fn test_initial_scene_matches_terminal() {
    let mut app = demo_app();
    assert_matches(&mut app, "initial");

    let frame = app.record_frame(BaseMetric::default());
    let menu = frame
        .layers
        .iter()
        .find(|layer| layer.origin.cell.x == 0 && layer.origin.cell.y == 0)
        .expect("menu bar layer");
    assert!(
        !menu.ops.is_empty(),
        "menu bar must contribute ops to the display list"
    );
    let status = frame
        .layers
        .iter()
        .find(|layer| layer.origin.cell.y == screen().height - 1)
        .expect("status bar layer");
    assert!(
        !status.ops.is_empty(),
        "status bar must contribute ops to the display list"
    );
}

#[test]
fn test_scene_matches_terminal_after_drag() {
    let mut app = demo_app();
    // The desktop starts below the menu bar, so the window's global title row
    // is its relative y plus one.
    app.dispatch(&mut mouse(MouseEventKind::Down(MouseButton::Left), 51, 4));
    app.dispatch(&mut mouse(MouseEventKind::Drag(MouseButton::Left), 57, 7));
    app.dispatch(&mut mouse(MouseEventKind::Up(MouseButton::Left), 57, 7));
    assert_matches(&mut app, "after drag");
}

#[test]
fn test_scene_matches_terminal_after_resize() {
    let mut app = demo_app();
    let bounds = {
        let windows = app.desktop_mut().windows_mut();
        windows
            .child_at_mut(1)
            .expect("data window")
            .as_any_mut()
            .downcast_mut::<Window>()
            .expect("a window")
            .bounds()
    };
    let grip_x = bounds.x + bounds.width - 1;
    let grip_y = bounds.y + bounds.height - 1;
    app.dispatch(&mut mouse(
        MouseEventKind::Down(MouseButton::Left),
        grip_x,
        grip_y,
    ));
    app.dispatch(&mut mouse(
        MouseEventKind::Drag(MouseButton::Left),
        grip_x + 4,
        grip_y + 2,
    ));
    app.dispatch(&mut mouse(
        MouseEventKind::Up(MouseButton::Left),
        grip_x + 4,
        grip_y + 2,
    ));
    assert_matches(&mut app, "after resize");
}

#[test]
fn test_scene_matches_terminal_with_chart_window_off_area() {
    theme::set(Theme::turbo_vision());
    let mut app = Application::new(screen());
    // The window starts at x=55 and is 50 cells wide, so it leaves the 80-column
    // screen; its chart spans the full interior and is clipped by the screen.
    let mut window = Window::new(Rect::new(55, 8, 50, 14), "Off-area charts");
    window.add(Box::new(
        LineChart::new(Rect::new(1, 1, 40, 10))
            .with_title("GPU")
            .with_unit("%")
            .with_series(vec![Series::new("usage")
                .with_points(vec![Point::new(0.0, 10.0), Point::new(1.0, 90.0)])]),
    ));
    app.add_window(window);

    assert_matches(&mut app, "chart window partly off-area");

    let frame = app.record_frame(BaseMetric::default());
    let clipped = frame.layers.iter().flat_map(|layer| &layer.ops).any(|op| {
        matches!(
            op,
            Op::Chart { rect, clip: Some(clip), .. }
                if clip.width < rect.width || clip.height < rect.height
        )
    });
    assert!(
        clipped,
        "an off-area chart must carry a clip rectangle on the wire"
    );
}
