//! Opt-in real-browser end-to-end test for the web client (#97).
//!
//! The test starts a local [`WebHost`], records the terminal buffer as the
//! expected cell grid, then drives the embedded client in headless Chromium
//! through `tests/e2e/browser.mjs`. The script reads every canvas pixel once
//! and checks per-cell dominant colours, seam-free blank cells, click-to-front
//! and a title drag by cell.
//!
//! It is opt-in because it needs Node.js and Playwright + Chromium:
//!
//! ```text
//! TURBO_TUI_BROWSER_E2E=1 TURBO_TUI_PLAYWRIGHT_DIR=/path/to/pw \
//!   cargo test --features web --test web_browser -- --nocapture
//! ```
//!
//! Without `TURBO_TUI_BROWSER_E2E=1` the test prints a skip line and returns,
//! so a normal `cargo test` stays green and never touches a browser.

#![cfg(feature = "web")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use turbo_tui::application::Application;
use turbo_tui::bar_chart::BarChart;
use turbo_tui::canvas::CellCanvas;
use turbo_tui::command::CM_QUIT;
use turbo_tui::core::{Buffer, Cell, Color, Rect};
use turbo_tui::data::{Point, Series};
use turbo_tui::menu_bar::{menu_bar_from_menus, Menu, MenuItem};
use turbo_tui::static_text::StaticText;
use turbo_tui::status_bar::{status_bar_from_items, StatusItem};
use turbo_tui::theme::{self, Theme};
use turbo_tui::web::{BaseMetric, WebConfig, WebHost};
use turbo_tui::window::Window;
use unicode_width::UnicodeWidthStr;

const COLS: u16 = 80;
const ROWS: u16 = 24;

/// Removes the scratch directory even when an assertion fails.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unique_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("turbo-tui-browser-{}-{stamp}", std::process::id()))
}

/// The VGA palette the client uses for `Color::Named` variants.
fn named_hex(color: Color) -> Option<&'static str> {
    match color {
        Color::Black => Some("#000000"),
        Color::Red => Some("#aa0000"),
        Color::Green => Some("#00aa00"),
        Color::Yellow => Some("#aa5500"),
        Color::Blue => Some("#0000aa"),
        Color::Magenta => Some("#aa00aa"),
        Color::Cyan => Some("#00aaaa"),
        Color::Gray => Some("#aaaaaa"),
        Color::DarkGray => Some("#555555"),
        Color::LightRed => Some("#ff5555"),
        Color::LightGreen => Some("#55ff55"),
        Color::LightYellow => Some("#ffff55"),
        Color::LightBlue => Some("#5555ff"),
        Color::LightMagenta => Some("#ff55ff"),
        Color::LightCyan => Some("#55ffff"),
        Color::White => Some("#ffffff"),
        Color::Reset | Color::Rgb(..) | Color::Indexed(..) => None,
    }
}

/// The client's xterm-256 palette: 16 VGA entries, a 6x6x6 cube, 24 greys.
fn indexed_hex(index: u8) -> String {
    const BASE: [&str; 16] = [
        "#000000", "#aa0000", "#00aa00", "#aa5500", "#0000aa", "#aa00aa", "#00aaaa", "#aaaaaa",
        "#555555", "#ff5555", "#55ff55", "#ffff55", "#5555ff", "#ff55ff", "#55ffff", "#ffffff",
    ];
    const STEPS: [u16; 6] = [0, 95, 135, 175, 215, 255];
    if let Some(hex) = BASE.get(usize::from(index)) {
        return (*hex).to_owned();
    }
    if index < 232 {
        let i = usize::from(index) - 16;
        let r = STEPS[i / 36];
        let g = STEPS[(i % 36) / 6];
        let b = STEPS[i % 6];
        return format!("#{r:02x}{g:02x}{b:02x}");
    }
    let v = 8 + 10 * (u16::from(index) - 232);
    let v = u8::try_from(v).unwrap_or(u8::MAX);
    format!("#{v:02x}{v:02x}{v:02x}")
}

fn color_hex(color: Color) -> Option<String> {
    if let Some(hex) = named_hex(color) {
        return Some(hex.to_owned());
    }
    match color {
        Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        Color::Indexed(index) => Some(indexed_hex(index)),
        _ => named_hex(color).map(str::to_owned),
    }
}

/// One scene snapshot in the format the browser script compares against.
fn snapshot_json(buffer: &Buffer, base: BaseMetric) -> serde_json::Value {
    serde_json::json!({
        "cols": COLS,
        "rows": ROWS,
        "base": { "width": base.width, "height": base.height },
        "cells": expected_cells(buffer),
    })
}

/// Publishes one snapshot for the browser: the JSON is written atomically
/// (tmp + rename) before the revision counter moves, so the script never reads
/// a half-written file after it notices a new revision.
fn write_snapshot(dir: &Path, rev: u64, buffer: &Buffer, base: BaseMetric) {
    let snapshot = snapshot_json(buffer, base);
    let path = dir.join(format!("expected-{rev}.json"));
    let tmp = dir.join(format!(".expected-{rev}.json.tmp"));
    fs::write(&tmp, format!("{snapshot}\n")).expect("write expected snapshot");
    fs::rename(&tmp, &path).expect("rename expected snapshot");
    fs::write(dir.join("expected-rev"), rev.to_string()).expect("write expected revision");
}

fn cell_json(cell: &Cell, symbol: &str) -> serde_json::Value {
    let ink = !symbol.is_empty() && symbol != " ";
    serde_json::json!({
        "ch": symbol,
        "ink": ink,
        "bg": color_hex(cell.bg),
        "fg": color_hex(cell.fg),
    })
}

/// Serialises the terminal buffer into the row-major cell array the browser
/// test compares against. A wide grapheme occupies the first cell; the second
/// cell carries a space.
fn expected_cells(buffer: &Buffer) -> Vec<serde_json::Value> {
    let mut cells = Vec::with_capacity(usize::from(COLS) * usize::from(ROWS));
    for y in 0..ROWS {
        let mut x = 0;
        while x < COLS {
            let cell = &buffer[(x, y)];
            let symbol = cell.symbol();
            let width = UnicodeWidthStr::width(symbol);
            cells.push(cell_json(cell, symbol));
            if width >= 2 && x + 1 < COLS {
                let next = &buffer[(x + 1, y)];
                cells.push(cell_json(next, " "));
                x += 2;
            } else {
                x += 1;
            }
        }
    }
    cells
}

/// The scene that exercises every fixed #97 symptom.
fn scene() -> (Application, Rect) {
    theme::set(Theme::turbo_vision());
    let screen = Rect::new(0, 0, COLS, ROWS);
    let mut app = Application::new(screen);
    app.set_menu_bar(menu_bar_from_menus(
        screen,
        vec![
            Menu::new("~F~ile", vec![MenuItem::new("~Q~uit", CM_QUIT)]),
            Menu::new("~E~dit", vec![MenuItem::new("~U~ndo", 2)]),
            Menu::new("~W~indow", vec![MenuItem::new("~N~ext", 3)]),
            Menu::new("~H~elp", vec![MenuItem::new("~A~bout", 4)]),
        ],
    ));
    app.set_status_bar(status_bar_from_items(
        screen,
        vec![
            StatusItem::new("~F1~ Help", 1, 0),
            StatusItem::new("~F2~ Theme", 2, 0),
        ],
    ));

    // C is behind both other windows.
    let mut controls = Window::new(Rect::new(30, 2, 24, 8), "Controls");
    controls.add(Box::new(StaticText::new(
        Rect::new(2, 2, 18, 1),
        "Server: running",
    )));
    app.add_window(controls);

    let mut editor = Window::new(Rect::new(9, 4, 58, 16), "Editor — demo.rs");
    editor.add(Box::new(StaticText::new(
        Rect::new(1, 1, 50, 1),
        "fn main() {",
    )));
    editor.add(Box::new(StaticText::new(
        Rect::new(1, 2, 50, 1),
        "    println!(\"hello\");",
    )));
    editor.add(Box::new(StaticText::new(Rect::new(1, 3, 50, 1), "}")));
    // Twelve points in a twelve-cell plot with axes off: the client's
    // pixel bars and the terminal's block bars occupy the same cells. Points
    // with value 0 exercise the zero-height bar case.
    editor.add(Box::new(
        BarChart::new(Rect::new(1, 5, 12, 8))
            .with_axes(false)
            .with_y_range(0.0, 10.0)
            .with_series(vec![Series::new("load").with_points(vec![
                Point::new(0.0, 3.0),
                Point::new(1.0, 0.0),
                Point::new(2.0, 5.0),
                Point::new(3.0, 2.0),
                Point::new(4.0, 0.0),
                Point::new(5.0, 7.0),
                Point::new(6.0, 4.0),
                Point::new(7.0, 1.0),
                Point::new(8.0, 6.0),
                Point::new(9.0, 0.0),
                Point::new(10.0, 2.0),
                Point::new(11.0, 5.0),
            ])]),
    ));
    app.add_window(editor);

    app.add_window(Window::new(
        Rect::new(2, 8, 20, 6),
        "A very long window title that must truncate",
    ));

    (app, screen)
}

#[test]
#[allow(clippy::too_many_lines)]
fn test_web_browser_e2e() {
    if std::env::var("TURBO_TUI_BROWSER_E2E").as_deref() != Ok("1") {
        eprintln!("skipping web browser e2e: set TURBO_TUI_BROWSER_E2E=1 to run it");
        return;
    }
    let playwright_dir =
        std::env::var("TURBO_TUI_PLAYWRIGHT_DIR").unwrap_or_else(|_| "/tmp/opencode/pw".to_owned());
    let playwright = Path::new(&playwright_dir).join("node_modules/playwright");
    assert!(
        playwright.exists(),
        "TURBO_TUI_BROWSER_E2E=1 but Playwright is not installed at {}",
        playwright.display()
    );

    let (mut app, screen) = scene();
    let base = BaseMetric::default();

    // Expected grid: exactly what the terminal cell canvas draws.
    let mut buffer = Buffer::empty(screen);
    app.invalidate_rect(screen);
    let _ = app.draw(&mut CellCanvas::new(&mut buffer));

    let dir = TempDir(unique_dir());
    fs::create_dir_all(&dir.0).expect("create scratch dir");
    let expected_path = dir.0.join("expected-1.json");
    let result_path = dir.0.join("result.json");
    let done_path = dir.0.join("done");
    // Revision 1 is the initial scene; it is also what the script starts from.
    write_snapshot(&dir.0, 1, &buffer, base);

    let (mut host, bridge) = WebHost::start(
        WebConfig::localhost(0)
            .with_control(true)
            .with_token("browser-e2e-97")
            .with_desktop(COLS, ROWS)
            .with_skin(turbo_tui::web::host::current_skin()),
    )
    .expect("start web host");

    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e/browser.mjs");
    let access_url = host.access_url().to_owned();
    let node = {
        let expected_path = expected_path.clone();
        let result_path = result_path.clone();
        let done_path = done_path.clone();
        let playwright_dir = playwright_dir.clone();
        let temp_dir = dir.0.clone();
        thread::spawn(move || {
            let output = Command::new("node")
                .arg(&script)
                .arg(&access_url)
                .arg(&expected_path)
                .arg(&result_path)
                .arg(&temp_dir)
                .env("TURBO_TUI_PLAYWRIGHT_DIR", &playwright_dir)
                .output();
            match output {
                Ok(output) => {
                    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                    let _ = fs::write(&done_path, b"1");
                    (stdout, stderr)
                }
                Err(error) => {
                    let _ = fs::write(&done_path, b"1");
                    (String::new(), format!("failed to run node: {error}"))
                }
            }
        })
    };

    // Keep the UI alive: service real browser input, re-record after it and
    // publish the frame the client paints.
    let mut frame = app.record_frame(base);
    bridge.publish(frame.clone());
    let mut rev: u64 = 1;
    let started = Instant::now();
    while !done_path.exists() && started.elapsed() < Duration::from_secs(60) {
        let events = bridge.drain_input();
        if !events.is_empty() {
            for mut event in events {
                app.dispatch(&mut event);
            }
            app.invalidate_rect(screen);
            frame = app.record_frame(base);

            // Re-render the settled state into the terminal cell grid for the
            // browser's post-input comparison, then announce the revision.
            let mut snapshot_buffer = Buffer::empty(screen);
            app.invalidate_rect(screen);
            let _ = app.draw(&mut CellCanvas::new(&mut snapshot_buffer));
            rev += 1;
            write_snapshot(&dir.0, rev, &snapshot_buffer, base);
        }
        bridge.publish(frame.clone());
        thread::sleep(Duration::from_millis(8));
    }

    let (stdout, stderr) = node.join().expect("browser test thread");
    host.shutdown();

    let result_text = fs::read_to_string(&result_path).unwrap_or_else(|error| {
        panic!("read result.json: {error}\nstdout:\n{stdout}\nstderr:\n{stderr}")
    });
    let result: serde_json::Value = serde_json::from_str(&result_text).expect("parse result.json");

    let ok = result.get("ok").and_then(serde_json::Value::as_bool) == Some(true);
    let failures = result
        .get("failures")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        ok && failures.is_empty(),
        "browser e2e failed: {failures:?}\nresult:\n{result_text}\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let cells_checked = result
        .get("cellsChecked")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let seams_checked = result
        .get("seamsChecked")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    assert_eq!(
        cells_checked,
        u64::from(COLS) * u64::from(ROWS),
        "every cell must be checked"
    );
    assert!(
        seams_checked > 500,
        "seam scan sanity floor not reached: {seams_checked} blank/block boundaries"
    );

    let snapshots = result
        .get("snapshots")
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    for step in ["load", "click", "drag", "dropdown"] {
        let compared = snapshots
            .get(step)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        assert!(
            compared > 0,
            "snapshot {step} compared no cells\nresult:\n{result_text}"
        );
    }

    let titles = result
        .get("titles")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(!titles.is_empty(), "no title runs recorded");
    let mut long_title_ok = false;
    for title in &titles {
        let text = title
            .get("text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let name = title
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        assert!(!text.is_empty(), "empty title run for {name:?}");
        assert!(
            !text.contains("undefined"),
            "title run for {name:?} painted 'undefined': {text:?}"
        );
        let stripped = text.strip_suffix('…').unwrap_or(text);
        let full = format!(" {name} ");
        assert!(
            full.starts_with(stripped),
            "title run {text:?} is not a prefix of {full:?}"
        );
        if name == "A very long window title that must truncate"
            && (text == " A very long window title that must truncate " || text.ends_with('…'))
        {
            long_title_ok = true;
        }
    }
    assert!(
        long_title_ok,
        "the long title was neither complete nor truncated with an ellipsis: {titles:?}"
    );

    let click_ok = result
        .get("click")
        .and_then(|click| click.get("ok"))
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    let drag_ok = result
        .get("drag")
        .and_then(|drag| drag.get("ok"))
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    assert!(click_ok, "click-to-front failed: {result_text}");
    assert!(drag_ok, "title drag failed: {result_text}");

    eprintln!(
        "browser e2e: {} titles, {} cells, {} seams, snapshots {}, click {}, drag {}",
        titles.len(),
        cells_checked,
        seams_checked,
        serde_json::Value::Object(snapshots),
        result
            .get("click")
            .and_then(|click| click.get("ok"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        result
            .get("drag")
            .and_then(|drag| drag.get("ok"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    );
}
