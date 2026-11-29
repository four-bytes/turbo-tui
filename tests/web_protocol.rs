//! Integration tests for the Dual UI server side (#42).
//!
//! Covers the AC: a demo snapshot of the serialized display list, per-layer
//! diffs for moving a window and typing, protocol round trips, the
//! no-new-dependency guard for the default build, and the bytes-per-action
//! measurement the ADR asks for.

#![cfg(feature = "web")]

use serde_json::Value;
use turbo_tui::application::Application;
use turbo_tui::button::Button;
use turbo_tui::command::{CM_OK, CM_QUIT};
use turbo_tui::core::{Link, LinkTarget, Rect};
use turbo_tui::data::{GaugeSpec, Point, Series};
use turbo_tui::editor::Editor;
use turbo_tui::gauge::Gauge;
use turbo_tui::input_line::InputLine;
use turbo_tui::line_chart::LineChart;
use turbo_tui::link_label::LinkLabel;
use turbo_tui::menu_bar::{menu_bar_from_menus, Menu, MenuItem};
use turbo_tui::sparkline::Sparkline;
use turbo_tui::status_bar::status_bar_from_items;
use turbo_tui::theme::{self, Theme};
use turbo_tui::view::{Event, View};
use turbo_tui::web::diff::{DiffEngine, LatestFrame};
use turbo_tui::web::protocol::{
    BaseMetric, ClientKind, ClientMessage, Op, ServerKind, ServerMessage, PROTOCOL_VERSION,
};
use turbo_tui::window::Window;

fn screen() -> Rect {
    Rect::new(0, 0, 100, 32)
}

fn setup_theme() {
    theme::set(Theme::turbo_vision());
}

/// A small dashboard app: menu bar, status bar, an editor window and a data
/// window (chart, gauge, sparkline, link, button, input line).
fn demo_app() -> Application {
    setup_theme();
    let mut app = Application::new(screen());
    app.set_menu_bar(menu_bar_from_menus(
        screen(),
        vec![Menu::new("~F~ile", vec![MenuItem::new("~Q~uit", CM_QUIT)])],
    ));
    app.set_status_bar(status_bar_from_items(screen(), vec![]));

    let mut editor_window = Window::new(Rect::new(2, 2, 45, 16), "Editor — main.rs");
    editor_window.add(Box::new(Editor::new(Rect::new(0, 0, 43, 14))));
    app.add_window(editor_window);

    let mut data_window = Window::new(Rect::new(50, 3, 46, 20), "System monitor");
    data_window.add(Box::new(
        LineChart::new(Rect::new(1, 1, 42, 7))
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
        .add(Box::new(Gauge::new(Rect::new(1, 9, 42, 1)).with_spec(
            GaugeSpec::bar(62.0, "MEM").with_detail("5.1/8 GB"),
        )));
    data_window.add(Box::new(
        Sparkline::new(Rect::new(1, 11, 42, 1)).with_series(vec![
            Series::new("load").with_points(vec![Point::new(0.0, 1.0), Point::new(1.0, 3.0)])
        ]),
    ));
    data_window.add(Box::new(LinkLabel::new(
        Rect::new(1, 13, 20, 1),
        "docs",
        Link::new(LinkTarget::Url("https://example.com".to_owned())),
    )));
    data_window.add(Box::new(Button::new(
        Rect::new(1, 15, 12, 1),
        "~O~K",
        CM_OK,
        true,
    )));
    data_window.add(Box::new(InputLine::new(Rect::new(15, 15, 28, 1))));
    app.add_window(data_window);
    app
}

fn layer_of(
    frame: &turbo_tui::web::protocol::Frame,
    title_w: u16,
) -> &turbo_tui::web::protocol::Layer {
    frame
        .layers
        .iter()
        .find(|layer| layer.origin.cell.x == title_w)
        .expect("layer at the expected origin")
}

/// Replaces ViewId-based ids (`Layer.id`, `WindowState.id`, `WmState.focus`)
/// by first-seen ordinals so the committed fixture is independent of the
/// global `ViewId` counter (tests run in parallel). Op ids are per-frame
/// counters and already deterministic, so they stay untouched.
fn normalize_ids(value: &mut Value) {
    fn mapped(field: &mut Value, map: &mut Vec<u64>) {
        if let Some(raw) = field.as_u64() {
            let index = map.iter().position(|seen| *seen == raw).unwrap_or_else(|| {
                map.push(raw);
                map.len() - 1
            });
            *field = Value::from(index as u64);
        }
    }
    fn walk(value: &mut Value, map: &mut Vec<u64>) {
        match value {
            Value::Object(fields) => {
                let id_is_layer_or_window =
                    fields.contains_key("ops") || fields.contains_key("bounds");
                for (key, field) in fields.iter_mut() {
                    if (key == "id" && id_is_layer_or_window) || key == "focus" {
                        mapped(field, map);
                    } else {
                        walk(field, map);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, map);
                }
            }
            _ => {}
        }
    }
    walk(value, &mut Vec::new());
}

fn snapshot_json(frame: &turbo_tui::web::protocol::Frame) -> String {
    let message = frame.snapshot(1, None);
    let mut value = serde_json::to_value(&message).unwrap();
    normalize_ids(&mut value);
    serde_json::to_string_pretty(&value).unwrap()
}

#[test]
fn test_demo_display_list_snapshot() {
    let mut app = demo_app();
    let frame = app.record_frame(BaseMetric::default());

    // Background + two windows + menu bar + status bar.
    assert_eq!(frame.layers.len(), 5, "one layer per top-level view");
    assert_eq!(frame.wm.windows.len(), 2);
    assert_eq!(frame.base_metric, BaseMetric::default());

    // Data widgets record data, not cells.
    let data_layer = layer_of(&frame, 50);
    let charts: Vec<_> = data_layer
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::Chart { spec, .. } => Some(spec),
            _ => None,
        })
        .collect();
    assert_eq!(charts.len(), 2, "line chart + sparkline");
    assert_eq!(charts[0].series.len(), 2);
    assert!((charts[0].series[0].points[1].y - 42.0).abs() < f64::EPSILON);
    assert!(
        data_layer
            .ops
            .iter()
            .any(|op| matches!(op, Op::Gauge { .. })),
        "gauge recorded as a data op"
    );
    assert!(
        data_layer
            .ops
            .iter()
            .any(|op| matches!(op, Op::Link { .. })),
        "link recorded as a link op"
    );
    assert!(
        data_layer
            .ops
            .iter()
            .any(|op| matches!(op, Op::Frame { .. })),
        "frame recorded as a semantic op with its layout"
    );

    let text = snapshot_json(&frame);
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/web/demo-display-list.json"
    );
    if std::env::var("UPDATE_WEB_SNAPSHOT").is_ok() {
        std::fs::write(path, &text).unwrap();
    }
    let expected = std::fs::read_to_string(path).expect("display-list fixture");
    assert_eq!(text, expected, "serialized display list changed");
}

#[test]
fn test_moving_one_window_resends_only_its_layer_and_wm() {
    let mut app = demo_app();
    let first = app.record_frame(BaseMetric::default());
    let moved_id = layer_of(&first, 50).id;

    // Move the data window: cell bounds change, content does not.
    {
        let windows = app.desktop_mut().windows_mut();
        let window = windows
            .child_at_mut(1)
            .expect("second window")
            .as_any_mut()
            .downcast_mut::<Window>()
            .expect("a window");
        window.set_bounds(Rect::new(52, 8, 46, 20));
    }
    let second = app.record_frame(BaseMetric::default());

    let mut engine = DiffEngine::new();
    engine.diff(&first);
    let messages = engine.diff(&second);
    let kinds: Vec<&str> = messages
        .iter()
        .map(|m| match &m.kind {
            ServerKind::Wm { .. } => "wm",
            ServerKind::Layer { .. } => "layer",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, vec!["wm", "layer"], "WM state + the moved layer");
    match &messages[1].kind {
        ServerKind::Layer { layer } => {
            assert_eq!(layer.id, moved_id);
            assert_eq!(layer.origin.cell.x, 52);
            assert_eq!(layer.origin.cell.y, 8);
        }
        other => panic!("expected layer, got {other:?}"),
    }
}

#[test]
fn test_typing_resends_only_the_affected_layer() {
    setup_theme();
    let mut app = Application::new(screen());
    let mut window = Window::new(Rect::new(2, 2, 40, 8), "Input");
    window.add(Box::new(InputLine::new(Rect::new(1, 1, 36, 1))));
    app.add_window(window);

    let first = app.record_frame(BaseMetric::default());
    let input_layer = first.layers.last().expect("window layer").id;

    // Route a printable key through the real dispatch chain.
    let mut key = Event::key(crossterm::event::KeyEvent {
        code: crossterm::event::KeyCode::Char('y'),
        modifiers: crossterm::event::KeyModifiers::NONE,
        kind: crossterm::event::KeyEventKind::Press,
        state: crossterm::event::KeyEventState::NONE,
    });
    app.dispatch(&mut key);
    let second = app.record_frame(BaseMetric::default());

    let mut engine = DiffEngine::new();
    engine.diff(&first);
    let messages = engine.diff(&second);
    // Typing may also move the caret (a small `cursor` message); no WM state
    // and no other layer may be resent.
    assert!(
        !messages
            .iter()
            .any(|message| matches!(message.kind, ServerKind::Wm { .. })),
        "typing must not resend WM state"
    );
    let layers: Vec<_> = messages
        .iter()
        .filter_map(|message| match &message.kind {
            ServerKind::Layer { layer } => Some(layer),
            _ => None,
        })
        .collect();
    assert_eq!(layers.len(), 1, "only the edited layer is resent");
    assert_eq!(layers[0].id, input_layer);
    assert!(
        messages.iter().all(|message| matches!(
            message.kind,
            ServerKind::Layer { .. } | ServerKind::Cursor { .. }
        )),
        "no layer_remove or other message during typing"
    );
}

#[test]
fn test_protocol_round_trips_through_json_text() {
    let mut app = demo_app();
    let frame = app.record_frame(BaseMetric::default());
    let snapshot = frame.snapshot(1, None);
    let text = snapshot.encode().unwrap();
    assert!(text.contains("\"protocol\":1"));
    assert_eq!(snapshot, ServerMessage::decode(&text).unwrap());

    let input = ClientMessage::new(
        1,
        ClientKind::Input {
            events: vec![turbo_tui::web::protocol::ClientInputEvent::Paste {
                text: "hello".to_owned(),
            }],
        },
    );
    let text = input.encode().unwrap();
    assert_eq!(input, ClientMessage::decode(&text).unwrap());
    assert_eq!(PROTOCOL_VERSION, 1);
}

#[test]
fn test_latest_frame_wins_for_slow_clients() {
    let slot = LatestFrame::new();
    let mut engine = DiffEngine::new();
    let mut app = demo_app();

    // A slow client: the UI publishes several frames before the encoder takes one.
    for step in 0..3_u16 {
        let frame = app.record_frame(BaseMetric::default());
        slot.publish(frame);
        let _ = step;
    }
    assert_eq!(slot.skipped(), 2, "intermediate frames were overwritten");

    let newest = slot.take_latest().expect("newest frame");
    let messages = engine.diff(&newest);
    assert_eq!(messages.len(), 1);
    assert!(matches!(messages[0].kind, ServerKind::Snapshot { .. }));
}

#[test]
fn test_bytes_per_keystroke_and_drag_are_measured() {
    setup_theme();
    let mut app = Application::new(screen());
    let mut window = Window::new(Rect::new(2, 2, 60, 12), "Input");
    window.add(Box::new(InputLine::new(Rect::new(1, 1, 56, 1))));
    app.add_window(window);

    let first = app.record_frame(BaseMetric::default());
    let mut engine = DiffEngine::new();
    engine.diff(&first);

    let mut key = Event::key(crossterm::event::KeyEvent {
        code: crossterm::event::KeyCode::Char('k'),
        modifiers: crossterm::event::KeyModifiers::NONE,
        kind: crossterm::event::KeyEventKind::Press,
        state: crossterm::event::KeyEventState::NONE,
    });
    app.dispatch(&mut key);
    let typed = app.record_frame(BaseMetric::default());
    let keystroke_bytes: usize = engine
        .diff(&typed)
        .iter()
        .map(|message| message.encode().unwrap().len())
        .sum();

    {
        let windows = app.desktop_mut().windows_mut();
        let window = windows
            .child_at_mut(0)
            .unwrap()
            .as_any_mut()
            .downcast_mut::<Window>()
            .unwrap();
        window.set_bounds(Rect::new(4, 3, 60, 12));
    }
    let moved = app.record_frame(BaseMetric::default());
    let drag_bytes: usize = engine
        .diff(&moved)
        .iter()
        .map(|message| message.encode().unwrap().len())
        .sum();

    eprintln!("web diff bytes: keystroke={keystroke_bytes} drag={drag_bytes}");
    assert!(keystroke_bytes > 0);
    assert!(drag_bytes > 0);
    // v1 whole-layer JSON must stay in a sane range for a small window.
    assert!(keystroke_bytes < 150_000, "keystroke diff too large");
    assert!(drag_bytes < 150_000, "drag diff too large");
}

#[test]
fn test_default_build_gains_no_dependencies() {
    let manifest = include_str!("../Cargo.toml");
    let flattened: String = manifest.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flattened.contains("default = [\"json-themes\"]"),
        "web must stay off by default"
    );
    assert!(
        flattened.contains(
            "web = [\"dep:serde\", \"dep:serde_json\", \"dep:tokio\", \"dep:axum\", \"dep:getrandom\"]"
        ),
        "web enables the optional serialization and host deps"
    );
    assert!(
        flattened.contains("serde = { version = \"1\", features = [\"derive\"], optional = true }"),
        "serde stays optional"
    );
    assert!(
        flattened.contains("serde_json = { version = \"1\", optional = true }"),
        "serde_json stays optional"
    );
}
