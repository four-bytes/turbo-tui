//! The opt-in tmux scenarios for issue #74.
//!
//! Every test is `#[ignore]`d so the default `cargo test` run stays free of
//! tmux. Run them explicitly:
//!
//! ```text
//! TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored --test-threads=1 --nocapture
//! ```

use std::collections::HashSet;
use std::time::Duration;

use crate::harness::{
    wait_until, Attr, CheckFailure, Color, Grid, Harness, Rect80, REACTION_TIMEOUT,
};

// ---------------------------------------------------------------------------
// 1 — drag must not leave underline streaks
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_1_drag_leaves_no_underline_streaks() {
    let Some(harness) = Harness::start() else {
        return;
    };

    assert!(
        harness.click_window_title("Control"),
        "Control window title not found"
    );
    std::thread::sleep(Duration::from_millis(150));

    let before = harness.capture();
    let before_underlines: HashSet<(u16, u16)> = before
        .cells_with_attr(Attr::Underline)
        .into_iter()
        .collect();
    let before_count = before_underlines.len();
    let (title_x, title_y) = before
        .find_text("Control")
        .expect("Control title must be on screen");
    let from = (title_x, title_y);
    let to = (title_x.saturating_sub(6), title_y);
    harness.drag(from, to, 3);
    std::thread::sleep(Duration::from_millis(200));

    let after = harness.capture();
    let after_underlines = after.cells_with_attr(Attr::Underline);
    let after_count = after_underlines.len();
    let moved = after
        .window_rect("Control")
        .expect("Control frame after drag");

    // Accept underlines that already existed at the same cell (the Links window
    // is visible next to Control and keeps its own links underlined). The
    // regression this guards is a *new* underlined cell outside the moved frame.
    let stray: Vec<(u16, u16)> = after_underlines
        .into_iter()
        .filter(|(x, y)| !moved.contains(*x, *y))
        .filter(|position| !before_underlines.contains(position))
        .collect();

    let bold = after.cells_with_attr(Attr::Bold).len();
    let reverse = after.cells_with_attr(Attr::Reverse).len();
    println!(
        "scenario 1: underline cells before={before_count} after={after_count} \
         stray_outside_moved_control={} bold={bold} reverse={reverse}",
        stray.len()
    );

    assert_eq!(
        before_count, after_count,
        "underline cell count changed after dragging Control"
    );
    assert!(
        stray.is_empty(),
        "new underlined cells outside the moved Control frame: {stray:?}"
    );
}

// ---------------------------------------------------------------------------
// 2 — scrollbars (#70): Scroll Demo vertical + horizontal
// ---------------------------------------------------------------------------

/// Acceptance test for the `Scroll Demo` frame scrollbars.
///
/// On main `84407c3` the `Scroll Demo` vertical **and** horizontal bars work
/// under tmux: an arrow click moves one step, a track click jumps a page and a
/// thumb drag moves further. #70 therefore does not reproduce for this window;
/// this test is its acceptance test — any future failure means #70 is live
/// again. The Editor frame scrollbar is a passing regression guard, covered by
/// [`scenario_2b_scrollbars_editor`].
#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_2_scrollbars_scroll_demo() {
    let Some(harness) = Harness::start() else {
        return;
    };

    match check_scroll_demo_scrollbars(&harness) {
        Ok(evidence) => println!("PASS #70 Scroll Demo bars — {evidence}"),
        Err(reason) => panic!("#70 reproduced on Scroll Demo — {reason}"),
    }
}

fn check_scroll_demo_scrollbars(harness: &Harness) -> Result<String, String> {
    // The Scroll Demo interior is 28 columns wide, so the full first line is
    // clipped. Match a prefix that fits.
    const FIRST: &str = "Scroll with mouse wheel";
    const KNOWN: [&str; 4] = [
        "Scroll with mouse wheel",
        "Drag scrollbar thumb",
        "Click arrows for single-line",
        "Click track for page scroll",
    ];

    if !harness.click_window_title("Scroll Demo") {
        return Err("Scroll Demo title not found".to_owned());
    }
    if !harness.wait_for_text(FIRST, REACTION_TIMEOUT) {
        return Err(format!("first content line not visible: {FIRST:?}"));
    }
    std::thread::sleep(Duration::from_millis(150));

    let grid = harness.capture();
    let rect = grid
        .window_rect("Scroll Demo")
        .ok_or_else(|| "Scroll Demo frame not found".to_owned())?;
    let (_, content_row) = grid
        .find_text(FIRST)
        .ok_or_else(|| format!("first content line missing: {FIRST:?}"))?;
    let scrollbar = rect.right();
    let down_arrow = rect.bottom().saturating_sub(1);

    // Vertical down arrow: one line.
    harness.click(scrollbar, down_arrow);
    std::thread::sleep(Duration::from_millis(150));
    let after_arrow = harness.capture();
    let arrow_row = after_arrow.row_text(content_row);
    let arrow_index = line_index(&arrow_row, &KNOWN);
    if arrow_index != 1 {
        return Err(format!(
            "vertical down arrow did not advance exactly one line; row {content_row} = {arrow_row:?}"
        ));
    }

    // Vertical track click: at least a page (more than one line).
    let mid = rect.y + rect.height / 2;
    harness.click(scrollbar, mid);
    std::thread::sleep(Duration::from_millis(150));
    let after_track = harness.capture();
    let track_row = after_track.row_text(content_row);
    let track_index = line_index(&track_row, &KNOWN);
    if track_index < arrow_index + 2 {
        return Err(format!(
            "vertical track click did not page the content; row {content_row} = {track_row:?}"
        ));
    }

    // Vertical thumb drag: three rows down must scroll further.
    let thumb_y = (rect.y + 1..rect.bottom())
        .find(|&y| {
            after_track
                .cell(scrollbar, y)
                .is_some_and(|cell| cell.symbol == "█")
        })
        .unwrap_or(mid);
    harness.drag(
        (scrollbar, thumb_y),
        (scrollbar, thumb_y.saturating_add(3)),
        3,
    );
    std::thread::sleep(Duration::from_millis(200));
    let after_drag = harness.capture();
    let drag_row = after_drag.row_text(content_row);
    let drag_index = line_index(&drag_row, &KNOWN);
    if drag_index <= track_index {
        return Err(format!(
            "vertical thumb drag did not scroll further; row {content_row} = {drag_row:?}"
        ));
    }

    let horizontal = check_horizontal_scrollbar(harness, rect, content_row, &after_drag)?;

    Ok(format!(
        "vertical arrow→{arrow_row:?}, track→{track_row:?}, drag→{drag_row:?}; {horizontal}"
    ))
}

fn check_horizontal_scrollbar(
    harness: &Harness,
    rect: Rect80,
    content_row: u16,
    grid_before: &Grid,
) -> Result<String, String> {
    let hbar_row = rect.bottom();
    let h_left = rect.x + 1;
    let h_right = rect.right().saturating_sub(1);
    let h_before = row_slice(grid_before, content_row, h_left, h_right);

    // Right arrow: a one-step left shift.
    harness.click(h_right, hbar_row);
    std::thread::sleep(Duration::from_millis(180));
    let after_h_arrow = harness.capture();
    let h_arrow = row_slice(&after_h_arrow, content_row, h_left, h_right);
    if h_arrow == h_before {
        return Err(format!(
            "horizontal right arrow did not shift the content; before={h_before:?} after={h_arrow:?}"
        ));
    }
    let arrow_shift = horizontal_shift(&h_before, &h_arrow).ok_or_else(|| {
        format!("horizontal arrow was not a left shift; before={h_before:?} after={h_arrow:?}")
    })?;
    let arrow_thumb = find_horizontal_thumb(&after_h_arrow, hbar_row, h_left, h_right);

    // Track click: one page.
    let h_mid = u16::midpoint(h_left, h_right);
    harness.click(h_mid, hbar_row);
    std::thread::sleep(Duration::from_millis(180));
    let after_h_track = harness.capture();
    let h_track = row_slice(&after_h_track, content_row, h_left, h_right);
    if h_track == h_arrow {
        return Err(format!(
            "horizontal track click did not page the content; row={h_track:?}"
        ));
    }
    let track_shift = horizontal_shift(&h_arrow, &h_track);
    let track_thumb = find_horizontal_thumb(&after_h_track, hbar_row, h_left, h_right);
    let thumb_jump = matches!(
        (arrow_thumb, track_thumb),
        (Some(before), Some(after)) if after >= before.saturating_add(2)
    );
    // A page can be wider than the visible span, leaving no common text; that
    // case is already proven by the thumb jump. A matched shift must exceed a
    // single arrow step.
    let text_page = track_shift.is_some_and(|shift| shift >= arrow_shift + 2);
    if !(thumb_jump || text_page) {
        return Err(format!(
            "horizontal track click did not page; arrow_shift={arrow_shift}, \
             track_shift={track_shift:?}, thumb={arrow_thumb:?}->{track_thumb:?}, row={h_track:?}"
        ));
    }

    // Thumb drag: further movement to the right.
    let thumb_x = track_thumb.unwrap_or(h_mid);
    harness.drag(
        (thumb_x, hbar_row),
        (thumb_x.saturating_add(3), hbar_row),
        3,
    );
    std::thread::sleep(Duration::from_millis(200));
    let after_h_drag = harness.capture();
    let h_drag = row_slice(&after_h_drag, content_row, h_left, h_right);
    if h_drag == h_track {
        return Err(format!(
            "horizontal thumb drag did not move further; row={h_drag:?}"
        ));
    }
    let drag_shift = horizontal_shift(&h_track, &h_drag);
    let drag_thumb = find_horizontal_thumb(&after_h_drag, hbar_row, h_left, h_right);
    let thumb_moved = matches!(
        (track_thumb, drag_thumb),
        (Some(before), Some(after)) if after > before
    );
    if !(thumb_moved || drag_shift.is_some()) {
        return Err(format!(
            "horizontal thumb drag did not move further; \
             thumb={track_thumb:?}->{drag_thumb:?}, row={h_drag:?}"
        ));
    }

    Ok(format!(
        "horizontal arrow shift={arrow_shift} ({h_arrow:?}), \
         track shift={track_shift:?} thumb={arrow_thumb:?}->{track_thumb:?} ({h_track:?}), \
         drag shift={drag_shift:?} thumb={track_thumb:?}->{drag_thumb:?} ({h_drag:?})"
    ))
}

fn find_horizontal_thumb(grid: &Grid, row: u16, left: u16, right: u16) -> Option<u16> {
    (left..=right).find(|&x| grid.cell(x, row).is_some_and(|cell| cell.symbol == "█"))
}

/// Concatenates the symbols of `y` between `x0` and `x1` (inclusive).
fn row_slice(grid: &Grid, y: u16, x0: u16, x1: u16) -> String {
    let mut text = String::new();
    for x in x0..=x1 {
        if let Some(cell) = grid.cell(x, y) {
            if !cell.symbol.is_empty() {
                text.push_str(&cell.symbol);
            }
        }
    }
    text
}

/// Returns the number of columns `after` is shifted left relative to `before`,
/// if `after` is a clean suffix-of-`before` window (the horizontal-scroll case).
fn horizontal_shift(before: &str, after: &str) -> Option<usize> {
    let old: Vec<char> = before.chars().collect();
    let new: Vec<char> = after.chars().collect();
    let width = old.len().min(new.len());
    if width < 2 {
        return None;
    }
    (1..width).find(|&shift| {
        old[shift..width]
            .iter()
            .zip(new[..width - shift].iter())
            .all(|(a, b)| a == b)
    })
}

// ---------------------------------------------------------------------------
// 2b — Editor vertical scrollbar (#70, fixed)
// ---------------------------------------------------------------------------

/// Regression guard for #70 on the Editor frame: the vertical down arrow must
/// scroll the self-scrolling Editor exactly one line, so the frame scrollbar and
/// the editor viewport stay in sync.
#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_2b_scrollbars_editor() {
    let Some(harness) = Harness::start() else {
        return;
    };

    if let Err(failure) = check_editor_scrollbar(&harness) {
        panic!("editor frame scrollbar did not scroll the editor: {failure:?}");
    }
}

fn check_editor_scrollbar(harness: &Harness) -> Result<(), CheckFailure> {
    const ANCHOR: &str = "//! turbo-tui";
    const TITLE: &str = "Editor — demo.rs";

    if !harness.click_text(ANCHOR) {
        return Err(CheckFailure::Setup(format!(
            "editor anchor not found: {ANCHOR:?}"
        )));
    }
    if !wait_until(REACTION_TIMEOUT, || {
        harness.capture().window_rect(TITLE).is_some()
    }) {
        return Err(CheckFailure::Setup(
            "editor frame did not become visible".to_owned(),
        ));
    }
    std::thread::sleep(Duration::from_millis(150));

    let before = harness.capture();
    let outer = before
        .window_rect(TITLE)
        .ok_or_else(|| CheckFailure::Setup("editor frame not found".to_owned()))?;
    let interior = outer.inner(before.width, before.height);
    let first_row = interior.y;
    let first_before = row_slice(&before, first_row, interior.x, interior.right());
    let second_before = row_slice(
        &before,
        first_row.saturating_add(1),
        interior.x,
        interior.right(),
    );

    let arrow_x = outer.right();
    let arrow_y = outer.bottom().saturating_sub(1);
    harness.click(arrow_x, arrow_y);
    std::thread::sleep(Duration::from_millis(250));
    let after = harness.capture();
    let first_after = row_slice(&after, first_row, interior.x, interior.right());

    if first_after == first_before {
        return Err(CheckFailure::Reproduced(format!(
            "editor down arrow did not scroll; row {first_row} (arrow at {arrow_x},{arrow_y}):              {first_before:?} -> {first_after:?}"
        )));
    }
    if first_before != second_before && first_after != second_before {
        return Err(CheckFailure::Reproduced(format!(
            "editor down arrow did not scroll exactly one line; row {first_row}:              before={first_before:?}, expected={second_before:?}, got={first_after:?}"
        )));
    }

    Ok(())
}

fn line_index(row: &str, known: &[&str]) -> usize {
    if let Some(position) = row.find("Line ") {
        let digits: String = row[position + "Line ".len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(number) = digits.trim().parse::<usize>() {
            return 100 + number;
        }
    }
    known
        .iter()
        .position(|needle| row.contains(needle))
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 3 — editor black holes (#73) — promoted with the interior-fill fix
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_3_editor_no_black_holes() {
    let Some(harness) = Harness::start() else {
        return;
    };

    // The check compares every interior cell with the majority background, not
    // only against `Color::Default`, because the Dark theme's holes were the
    // window background `Rgb(30, 30, 30)` instead of the editor's `Ansi(4)`.
    match check_editor_background(&harness) {
        Ok(summary) => println!("scenario 3 (#73): {summary}"),
        Err(CheckFailure::Reproduced(reason)) => panic!("#73 reproduced: {reason}"),
        Err(CheckFailure::Setup(reason)) => panic!("scenario 3 setup: {reason}"),
    }
}

fn check_editor_background(harness: &Harness) -> Result<String, CheckFailure> {
    const ANCHOR: &str = "//! turbo-tui";
    const TITLE: &str = "Editor — demo.rs";

    if !harness.click_text(ANCHOR) {
        return Err(CheckFailure::Setup(format!(
            "editor anchor not found: {ANCHOR:?}"
        )));
    }
    let raised = wait_until(REACTION_TIMEOUT, || {
        harness
            .capture()
            .window_rect(TITLE)
            .is_some_and(|rect| rect.y < 10)
    });
    if !raised {
        return Err(CheckFailure::Setup(
            "editor frame did not become visible".to_owned(),
        ));
    }
    // A second click places the caret and focuses the editor child.
    harness.click_text(ANCHOR);
    std::thread::sleep(Duration::from_millis(120));

    let before = harness.capture();
    let outer = before
        .window_rect(TITLE)
        .ok_or_else(|| CheckFailure::Setup("editor frame not found".to_owned()))?;
    let mut interior = outer.inner(before.width, before.height);
    // The vertical scrollbar sits on the right border; its track styling bleeds
    // one cell into the interior. Exclude that column from the background check
    // so a legitimate scrollbar colour is not reported as a hole.
    let has_vertical_scrollbar = (outer.y..=outer.bottom()).any(|y| {
        before
            .cell(outer.right(), y)
            .is_some_and(|cell| matches!(cell.symbol.as_str(), "▲" | "▼" | "█" | "░"))
    });
    if has_vertical_scrollbar && interior.width > 1 {
        interior.width -= 1;
    }
    let majority = majority_bg(&before, interior);
    let reference = before.row_text(interior.y);

    let centre_x = interior.x + interior.width / 2;
    let centre_y = interior.y + interior.height / 2;
    for _ in 0..3 {
        harness.wheel_down(centre_x, centre_y);
        std::thread::sleep(Duration::from_millis(30));
    }
    harness.wheel_up(centre_x, centre_y);
    for _ in 0..8 {
        harness.send_key("PageDown");
    }
    harness.send_key("PPage");
    std::thread::sleep(Duration::from_millis(200));

    let after = harness.capture();
    let scrolled = after.row_text(interior.y) != reference;
    if !scrolled {
        return Err(CheckFailure::Reproduced(
            "the editor did not scroll; the background check would be vacuous".to_owned(),
        ));
    }
    let holes: Vec<(u16, u16, Color)> = interior_cells(interior)
        .filter(|(x, y)| after.bg_at(*x, *y) != majority)
        .map(|(x, y)| (x, y, after.bg_at(x, y)))
        .collect();

    if let Some((x, y, color)) = holes.first() {
        let default_cells = holes
            .iter()
            .filter(|(_, _, cell)| *cell == Color::Default)
            .count();
        return Err(CheckFailure::Reproduced(format!(
            "{} interior cells differ from {majority:?} after scrolling \
             ({default_cells} default-bg holes, scrolled={scrolled}), e.g. ({x},{y}) = {color:?}",
            holes.len()
        )));
    }

    Ok(format!(
        "majority={majority:?}, scrolled={scrolled}, mismatched_bg_cells=0"
    ))
}

fn majority_bg(grid: &Grid, rect: Rect80) -> Color {
    let mut counts: Vec<(Color, usize)> = Vec::new();
    for (x, y) in interior_cells(rect) {
        let color = grid.bg_at(x, y);
        if let Some(entry) = counts.iter_mut().find(|(known, _)| *known == color) {
            entry.1 += 1;
        } else {
            counts.push((color, 1));
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map_or(Color::Default, |(color, _)| color)
}

fn interior_cells(rect: Rect80) -> impl Iterator<Item = (u16, u16)> {
    let right = rect.right();
    let bottom = rect.bottom();
    (rect.y..=bottom).flat_map(move |y| (rect.x..=right).map(move |x| (x, y)))
}

/// Converts a core theme colour into the harness colour model.
fn theme_color(color: turbo_tui::core::Color) -> Color {
    match color {
        turbo_tui::core::Color::Reset => Color::Default,
        turbo_tui::core::Color::Black => Color::Ansi(0),
        turbo_tui::core::Color::Red => Color::Ansi(1),
        turbo_tui::core::Color::Green => Color::Ansi(2),
        turbo_tui::core::Color::Yellow => Color::Ansi(3),
        turbo_tui::core::Color::Blue => Color::Ansi(4),
        turbo_tui::core::Color::Magenta => Color::Ansi(5),
        turbo_tui::core::Color::Cyan => Color::Ansi(6),
        turbo_tui::core::Color::Gray => Color::Ansi(7),
        turbo_tui::core::Color::DarkGray => Color::Ansi(8),
        turbo_tui::core::Color::LightRed => Color::Ansi(9),
        turbo_tui::core::Color::LightGreen => Color::Ansi(10),
        turbo_tui::core::Color::LightYellow => Color::Ansi(11),
        turbo_tui::core::Color::LightBlue => Color::Ansi(12),
        turbo_tui::core::Color::LightMagenta => Color::Ansi(13),
        turbo_tui::core::Color::LightCyan => Color::Ansi(14),
        turbo_tui::core::Color::White => Color::Ansi(15),
        turbo_tui::core::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
        turbo_tui::core::Color::Indexed(index) => Color::Ansi(index),
    }
}

/// The demo's initial theme (JSON "Dark"), converted to the harness colours.
fn dark_theme() -> turbo_tui::theme::Theme {
    turbo_tui::theme_json::ThemeData::load_from_file(std::path::Path::new("themes/dark.json"))
        .expect("themes/dark.json must load")
        .to_theme()
}

fn dark_editor_bg() -> Color {
    theme_color(
        dark_theme()
            .memo_focused
            .bg
            .expect("Dark focused memo background"),
    )
}

fn dark_selection_bg() -> Color {
    theme_color(
        dark_theme()
            .memo_selection
            .bg
            .expect("Dark selection background"),
    )
}

// ---------------------------------------------------------------------------
// 4 — cursor visibility per theme (#71)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_4_cursor_visible_per_theme() {
    let Some(harness) = Harness::start() else {
        return;
    };

    let themes = discover_themes(&harness);
    assert!(
        !themes.is_empty(),
        "no `Theme: ` entries found in the Window menu"
    );
    println!("scenario 4: discovered themes {themes:?}");

    // #71 is fixed: the cursor must now be visible in every theme. A setup
    // failure is not an acceptable outcome and panics separately.
    match check_cursor_per_theme(&harness, &themes) {
        Ok(()) => {}
        Err(CheckFailure::Setup(reason)) => {
            panic!("#71 check could not run (setup failure): {reason}");
        }
        Err(CheckFailure::Reproduced(reason)) => {
            panic!("cursor must be visible in every theme (#71): {reason}");
        }
    }
}

fn discover_themes(harness: &Harness) -> Vec<String> {
    if !harness.click_text("Window") {
        return Vec::new();
    }
    if !harness.wait_for_text("Theme: ", REACTION_TIMEOUT) {
        return Vec::new();
    }
    let grid = harness.capture();
    let mut themes = Vec::new();
    for y in 0..grid.height {
        let text = grid.row_text(y);
        let Some(position) = text.find("Theme: ") else {
            continue;
        };
        // The dropdown row continues with the pane content to its right, so
        // stop at the dropdown's right border instead of trimming the whole
        // terminal line.
        let rest = &text[position + "Theme: ".len()..];
        let name = rest.split('│').next().unwrap_or(rest).trim().to_owned();
        if !name.is_empty() && !themes.contains(&name) {
            themes.push(name);
        }
    }
    harness.send_key("Escape");
    std::thread::sleep(Duration::from_millis(100));
    themes
}

fn check_cursor_per_theme(harness: &Harness, themes: &[String]) -> Result<(), CheckFailure> {
    const TITLE: &str = "Editor — demo.rs";
    const ANCHOR: &str = "//! turbo-tui";

    // Bring the editor to the front once so it stays visible while themes are
    // switched through the menu, and remember its interior: selecting a theme
    // does not move windows, so the frame glyphs changing between themes must
    // not invalidate the geometry we measure against.
    let _ = harness.click_text(ANCHOR);
    std::thread::sleep(Duration::from_millis(150));
    let initial = harness.capture();
    let interior = initial
        .window_rect(TITLE)
        .ok_or_else(|| {
            CheckFailure::Setup("editor frame not visible before theme switch".to_owned())
        })?
        .inner(initial.width, initial.height);

    let mut failures = Vec::new();
    for theme in themes {
        if !select_theme(harness, theme) {
            return Err(CheckFailure::Setup(format!(
                "{theme}: menu entry could not be selected"
            )));
        }
        if !harness.click_text(ANCHOR) {
            return Err(CheckFailure::Setup(format!(
                "{theme}: editor anchor not visible"
            )));
        }
        std::thread::sleep(Duration::from_millis(120));

        let cursor = harness.cursor();
        let grid = harness.capture();
        // tmux reports the cursor on a 0-based cell convention that may be one
        // cell off at the pane edge, so allow ±1 on each axis.
        let inside = cursor.x >= interior.x.saturating_sub(1)
            && cursor.x <= interior.right().saturating_add(1)
            && cursor.y >= interior.y.saturating_sub(1)
            && cursor.y <= interior.bottom().saturating_add(1);
        let distinguishable = grid
            .cell(cursor.x, cursor.y)
            .is_some_and(|cell| cell.reverse || cell.fg != cell.bg);

        if !(cursor.visible && inside && distinguishable) {
            let cell = grid
                .cell(cursor.x, cursor.y)
                .map_or_else(|| "off-grid".to_owned(), |cell| format!("{cell:?}"));
            failures.push(format!(
                "{theme}: cursor=({}, {}) visible={} inside={inside} distinguishable={distinguishable} cell={cell}",
                cursor.x, cursor.y, cursor.visible
            ));
        }
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(CheckFailure::Reproduced(format!(
            "{} theme(s): {}",
            failures.len(),
            failures.join("; ")
        )))
    }
}

fn select_theme(harness: &Harness, theme: &str) -> bool {
    if !harness.click_text("Window") {
        return false;
    }
    if !harness.wait_for_text("Theme: ", REACTION_TIMEOUT) {
        return false;
    }
    let needle = format!("Theme: {theme}");
    if !harness.click_text(&needle) {
        harness.send_key("Escape");
        return false;
    }
    // The dropdown closes once the command is dispatched.
    wait_until(REACTION_TIMEOUT, || !harness.contains_text("Theme: "))
}

// ---------------------------------------------------------------------------
// 5 — clicking a link reports and opens it
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_5_link_click_reports_opened() {
    const URL: &str = "https://github.com/four-bytes/turbo-tui";
    let Some(harness) = Harness::start() else {
        return;
    };

    // Raise the Links window first: on an unfocused window the first press only
    // establishes focus instead of activating the label.
    assert!(
        harness.click_window_title("Links"),
        "Links window title not found"
    );
    std::thread::sleep(Duration::from_millis(150));

    let grid = harness.capture();
    let (x, y) = grid.find_text(URL).expect("Links URL must be visible");
    harness.mouse_move(x, y);
    std::thread::sleep(Duration::from_millis(120));
    // Link activation happens on the press. Release after a short pause: when
    // press and release arrive in one event batch the deferred activation is
    // lost, so this deliberately splits them.
    harness.mouse_down(x, y);

    // The demo reports the opener result in the status bar while the press is
    // handled; releasing the button clears the hover hint again, so read the
    // status before the release.
    let expected = format!("opened {URL}");
    let status_seen = harness.wait_for_text(&expected, REACTION_TIMEOUT);
    let status = {
        let grid = harness.capture();
        grid.row_text(grid.height.saturating_sub(1))
    };
    harness.mouse_up(x, y);
    assert!(
        status_seen,
        "status bar did not report {expected:?}; last row = {status:?}"
    );

    let log = harness.open_log();
    let logged = wait_until(REACTION_TIMEOUT, || {
        std::fs::read_to_string(&log).is_ok_and(|contents| contents.contains(URL))
    });
    assert!(
        logged,
        "xdg-open stub did not log the URL to {}",
        log.display()
    );

    println!("scenario 5: status line = {status:?}");
}

// ---------------------------------------------------------------------------
// 6 — menu opens by mouse and F10, theme switching actually recolours
// ---------------------------------------------------------------------------

/// Representative background colours that change with the active theme.
fn theme_signature(grid: &Grid) -> Vec<Color> {
    [(0_u16, 0_u16), (0, 23), (79, 22)]
        .iter()
        .map(|&(x, y)| grid.bg_at(x, y))
        .collect()
}

/// Text drawn at `(x, y)` for `width` cells, trimmed.
fn text_at(grid: &Grid, x: u16, y: u16, width: u16) -> String {
    grid.row_text(y)
        .chars()
        .skip(usize::from(x))
        .take(usize::from(width))
        .collect::<String>()
        .trim()
        .to_owned()
}

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_6_menu_switches_theme_by_mouse_and_keyboard() {
    let Some(harness) = Harness::start() else {
        return;
    };

    let themes = discover_themes(&harness);
    assert!(
        themes.len() >= 3,
        "need at least three themes in the Window menu, got {themes:?}"
    );
    let before = theme_signature(&harness.capture());

    // Mouse: open Window and pick the second theme.
    assert!(
        harness.click_text("Window"),
        "menu bar entry 'Window' not found"
    );
    assert!(
        harness.wait_for_text("Theme: ", REACTION_TIMEOUT),
        "Window dropdown did not open by mouse"
    );
    let mouse_theme = themes[1].clone();
    assert!(
        harness.click_text(&format!("Theme: {mouse_theme}")),
        "menu item 'Theme: {mouse_theme}' not clickable"
    );
    assert!(
        wait_until(REACTION_TIMEOUT, || !harness.contains_text("Theme: ")),
        "dropdown did not close after the mouse click"
    );
    std::thread::sleep(Duration::from_millis(150));
    let after_mouse = theme_signature(&harness.capture());
    assert_ne!(
        before, after_mouse,
        "mouse theme switch to {mouse_theme} did not change the colours"
    );

    // Keyboard: F10 -> Window -> Down into the list -> theme entry -> Enter.
    harness.send_key("F10");
    std::thread::sleep(Duration::from_millis(120));
    harness.send_key("Right");
    std::thread::sleep(Duration::from_millis(80));
    harness.send_key("Right");
    std::thread::sleep(Duration::from_millis(80));
    harness.send_key("Down");
    std::thread::sleep(Duration::from_millis(120));
    let keyboard_index = themes
        .iter()
        .position(|theme| theme == &themes[2])
        .expect("third theme must exist");
    // The opening Down already lands on Cascade, the first entry. From there
    // Close, Close All and the theme rows follow; separators are skipped by the
    // menu selection, so the third theme is 3 + index entries down.
    for _ in 0..(3 + keyboard_index) {
        harness.send_key("Down");
        std::thread::sleep(Duration::from_millis(40));
    }
    harness.send_key("Enter");
    std::thread::sleep(Duration::from_millis(200));
    let after_keyboard = theme_signature(&harness.capture());
    assert_ne!(
        after_mouse, after_keyboard,
        "keyboard theme switch to {} did not change the colours",
        themes[2]
    );

    // F2 must cycle the theme as well.
    harness.send_key("F2");
    std::thread::sleep(Duration::from_millis(200));
    let after_f2 = theme_signature(&harness.capture());
    assert_ne!(
        after_keyboard, after_f2,
        "F2 did not change the theme colours"
    );

    println!(
        "scenario 6: themes={themes:?} mouse={after_mouse:?} keyboard={after_keyboard:?} f2={after_f2:?}"
    );
}

// ---------------------------------------------------------------------------
// 7 — ListBox scrolls by wheel, page keys and its embedded scrollbar
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_7_listbox_scrolls_by_wheel_keys_and_scrollbar() {
    let Some(harness) = Harness::start() else {
        return;
    };

    // Tile: the ListBox Demo window becomes visible, but its interior is only a
    // few rows high. The window must clamp the ListBox to that visible viewport,
    // otherwise wheel steps select rows that are clipped away (#77).
    assert!(
        harness.click_text("Window"),
        "menu bar entry 'Window' not found"
    );
    assert!(
        harness.wait_for_text("Tile", REACTION_TIMEOUT),
        "Window dropdown did not open"
    );
    assert!(harness.click_text("Tile"), "menu item 'Tile' not found");
    std::thread::sleep(Duration::from_millis(300));

    let grid = harness.capture();
    let (bx, by) = grid
        .find_text("Apple")
        .expect("ListBox first item not visible after Tile");
    harness.click(bx + 2, by);
    std::thread::sleep(Duration::from_millis(150));

    assert_eq!(
        text_at(&harness.capture(), bx, by, 10),
        "Apple",
        "ListBox must start at the first item"
    );

    // Wheel: one row per event; four events reach the bottom of the viewport.
    for _ in 0..4 {
        harness.wheel_down(bx + 2, by + 1);
        std::thread::sleep(Duration::from_millis(60));
    }
    let after_wheel = text_at(&harness.capture(), bx, by, 10);
    assert_eq!(
        after_wheel, "Banana",
        "wheel did not scroll the ListBox viewport"
    );

    // Keys: PageDown moves a whole viewport.
    harness.send_key("PageDown");
    std::thread::sleep(Duration::from_millis(120));
    let after_page = text_at(&harness.capture(), bx, by, 10);
    assert_eq!(
        after_page, "Fig",
        "PageDown did not scroll the ListBox viewport"
    );

    // Scrollbar: a track click below the thumb pages down.
    let sb_col = bx + 17;
    harness.click(sb_col, by + 2);
    std::thread::sleep(Duration::from_millis(150));
    let after_track = text_at(&harness.capture(), bx, by, 10);
    assert_eq!(
        after_track, "Lemon",
        "scrollbar track click did not page the ListBox"
    );

    // Scrollbar: the down arrow steps the selection and keeps it visible.
    harness.click(sb_col, by + 3);
    std::thread::sleep(Duration::from_millis(150));
    let after_arrow = text_at(&harness.capture(), bx, by, 10);
    assert_eq!(
        after_arrow, "Mango",
        "scrollbar down arrow did not scroll the ListBox"
    );

    println!(
        "scenario 7: list top after wheel={after_wheel:?} page={after_page:?} \
         track={after_track:?} arrow={after_arrow:?}"
    );
}

// ---------------------------------------------------------------------------
// 8 — resizing the Editor grows its content with the interior (GrowMode)
// ---------------------------------------------------------------------------

const EDITOR_TITLE: &str = "Editor — demo.rs";

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_8_editor_resize_fills_interior() {
    let Some(harness) = Harness::start() else {
        return;
    };

    // Raise and focus the Editor so it uses the focused memo background.
    assert!(
        harness.click_text("//! turbo-tui"),
        "editor anchor not found"
    );
    assert!(
        wait_until(REACTION_TIMEOUT, || harness
            .capture()
            .window_rect(EDITOR_TITLE)
            .is_some()),
        "editor frame did not become visible"
    );
    std::thread::sleep(Duration::from_millis(150));

    let grid = harness.capture();
    let outer = grid
        .window_rect(EDITOR_TITLE)
        .expect("editor frame not found");
    // One border cell on each side; the vertical frame scrollbar sits ON the
    // right border, so the inner rect is pure editor content.
    let inner = outer.inner(grid.width, grid.height);
    let initial_majority = majority_bg(&grid, inner);

    // Grow 8 columns to the right via the bottom-right resize grip.
    harness.drag(
        (outer.right(), outer.bottom()),
        (outer.right() + 8, outer.bottom()),
        4,
    );
    std::thread::sleep(Duration::from_millis(200));
    let (grown, grown_majority) = assert_editor_fills_interior(&harness, "grown");
    assert_eq!(
        grown.width,
        inner.width + 8,
        "grown inner width {} is not 8 cells wider than initial {} (grown rect {grown:?})",
        grown.width,
        inner.width
    );

    // Shrink 20 columns to the left from the new grip.
    let grip_x = grown.right() + 1;
    let grip_y = grown.bottom() + 1;
    harness.drag((grip_x, grip_y), (grip_x.saturating_sub(20), grip_y), 4);
    std::thread::sleep(Duration::from_millis(200));
    let (shrunk, shrunk_majority) = assert_editor_fills_interior(&harness, "shrunk");
    assert_eq!(
        shrunk.width,
        grown.width - 20,
        "shrunk inner width {} is not 20 cells narrower than grown {} (shrunk rect {shrunk:?})",
        shrunk.width,
        grown.width
    );

    // Scroll to the end of the buffer and then maximize: the viewport reaches
    // the blank line at `examples/demo.rs:499` and has rows below the last
    // buffer line. Both used to keep the window background, which is the same
    // empty-line/past-end path as #73.
    harness.click(shrunk.x + shrunk.width / 2, shrunk.y + shrunk.height / 2);
    for _ in 0..40 {
        harness.send_key("PageDown");
    }
    std::thread::sleep(Duration::from_millis(200));

    let grid = harness.capture();
    let before_zoom = grid
        .window_rect(EDITOR_TITLE)
        .expect("editor frame not found before maximizing");
    let maximize_x = (before_zoom.x..=before_zoom.right())
        .rev()
        .find(|&x| {
            grid.cell(x, before_zoom.y)
                .is_some_and(|cell| matches!(cell.symbol.as_str(), "□" | "◻"))
        })
        .unwrap_or_else(|| panic!("maximize gadget not found on {before_zoom:?}"));
    harness.click(maximize_x, before_zoom.y);
    std::thread::sleep(Duration::from_millis(300));
    let (zoomed, zoomed_majority) = assert_editor_fills_interior(&harness, "maximized-at-end");
    assert!(
        zoomed.height > shrunk.height,
        "maximized interior {zoomed:?} is not taller than the shrunk interior {shrunk:?}"
    );

    println!(
        "scenario 8: inner initial={inner:?} ({initial_majority:?}) \
         grown={grown:?} ({grown_majority:?}) shrunk={shrunk:?} ({shrunk_majority:?}) \
         zoomed={zoomed:?} ({zoomed_majority:?})"
    );
}

/// Asserts the Editor content covers `frame`'s whole interior with the focused
/// memo background, then returns the measured `(interior, majority)`.
///
/// A hole is any interior cell whose background differs from the interior's
/// majority background. This is the resize regression: a window-background
/// column appears when the editor does not grow with the interior, and empty
/// lines or rows below the last buffer line keep the window background (#73).
fn assert_editor_fills_interior(harness: &Harness, label: &str) -> (Rect80, Color) {
    let grid = harness.capture();
    let outer = grid
        .window_rect(EDITOR_TITLE)
        .unwrap_or_else(|| panic!("{label}: editor frame not found"));
    let inner = outer.inner(grid.width, grid.height);
    let majority = majority_bg(&grid, inner);
    let holes: Vec<(u16, u16, Color)> = interior_cells(inner)
        .filter(|&(x, y)| grid.bg_at(x, y) != majority)
        .map(|(x, y)| (x, y, grid.bg_at(x, y)))
        .collect();

    assert!(
        holes.is_empty(),
        "{label}: editor does not fill interior {inner:?} in frame {outer:?}: \
         {} cell(s) differ from the majority background {majority:?}, first holes {:?}",
        holes.len(),
        &holes[..holes.len().min(8)]
    );
    let expected = dark_editor_bg();
    assert_eq!(
        majority, expected,
        "{label}: interior {inner:?} majority background {majority:?} is not the \
         Dark theme focused-memo background {expected:?}"
    );

    (inner, majority)
}

// ---------------------------------------------------------------------------
// 9 — the ListBox scrollbar is the shared ScrollBar and shows hover
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_9_listbox_scrollbar_hover_changes_attributes() {
    let Some(harness) = Harness::start() else {
        return;
    };

    // Tile exactly like scenario 7 so the ListBox is visible and usable.
    assert!(
        harness.click_text("Window"),
        "menu bar entry 'Window' not found"
    );
    assert!(
        harness.wait_for_text("Tile", REACTION_TIMEOUT),
        "Window dropdown did not open"
    );
    assert!(harness.click_text("Tile"), "menu item 'Tile' not found");
    std::thread::sleep(Duration::from_millis(300));

    let grid = harness.capture();
    let (bx, by) = grid
        .find_text("Apple")
        .expect("ListBox first item not visible after Tile");
    harness.click(bx + 2, by);
    std::thread::sleep(Duration::from_millis(150));

    // The scrollbar is the last ListBox column; the ListBox is 18 wide.
    let sb_col = bx + 17;

    // Find a track cell: the thumb and arrow hover colours match their normal
    // colours in the Dark theme, so only the track shows a hover change.
    let track_row = (by + 1..=by + 3)
        .find(|&row| {
            grid.cell(sb_col, row)
                .is_some_and(|cell| cell.symbol == "░")
        })
        .unwrap_or(by + 2);
    let track_symbol = grid
        .cell(sb_col, track_row)
        .map_or_else(String::new, |cell| cell.symbol.clone());
    assert_eq!(
        track_symbol, "░",
        "ListBox scrollbar cell ({sb_col},{track_row}) is {track_symbol:?}, expected track '░'"
    );

    // Clear hover over the item area, then read the un-hovered track cell.
    harness.mouse_move(bx + 2, by);
    std::thread::sleep(Duration::from_millis(150));
    let before = harness
        .capture()
        .cell(sb_col, track_row)
        .cloned()
        .expect("track cell before hover");

    // Hover the track cell and read it again.
    harness.mouse_move(sb_col, track_row);
    std::thread::sleep(Duration::from_millis(150));
    let after = harness
        .capture()
        .cell(sb_col, track_row)
        .cloned()
        .expect("track cell after hover");

    assert_ne!(
        before, after,
        "scenario 9: ListBox scrollbar track at ({sb_col},{track_row}) did not change \
         on hover: before={before:?} after={after:?}"
    );
    assert!(
        before.fg != after.fg || before.bg != after.bg,
        "scenario 9: ListBox scrollbar track at ({sb_col},{track_row}) changed only \
         attributes, not fg/bg: before={before:?} after={after:?}"
    );

    println!("scenario 9: track=({sb_col},{track_row}) before={before:?} after={after:?}");
}

// ---------------------------------------------------------------------------
// 10 — Editor drag-select, copy and paste (#72)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_10_editor_drag_select_copy_paste() {
    let Some(harness) = Harness::start() else {
        return;
    };

    // Raise the editor by clicking its exposed left border, then click the
    // now-visible full title to focus it. The initial z-order puts Links over
    // the editor title.
    harness.click(1, 15);
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        harness.click_window_title("Editor — demo.rs"),
        "Editor window title not found"
    );
    std::thread::sleep(Duration::from_millis(150));

    // Drag-select the words "interactive demo" on the first source line.
    let grid = harness.capture();
    let Some((word_x, word_y)) = grid.find_text("interactive demo") else {
        panic!("scenario 10: editor text 'interactive demo' is not on screen");
    };
    let word_end = word_x + 16; // one cell past the last character
    harness.drag((word_x, word_y), (word_end, word_y), 4);
    std::thread::sleep(Duration::from_millis(200));

    // The selection band must be visible over the syntax-highlighted text.
    let selected = harness.capture();
    let selection_bg = dark_selection_bg();
    let selected_cells = (word_x..word_end)
        .filter(|x| {
            selected
                .cell(*x, word_y)
                .is_some_and(|cell| cell.bg == selection_bg)
        })
        .count();
    assert!(
        selected_cells >= 10,
        "scenario 10: selection background {selection_bg:?} missing; only {selected_cells} of 16 cells are highlighted"
    );

    // Copy the selection.
    harness.send_key("C-c");

    // Click one cell past "Application event loop" and paste.
    let grid = harness.capture();
    let Some((line_x, line_y)) = grid.find_text("Application event loop") else {
        panic!("scenario 10: editor text 'Application event loop' is not on screen");
    };
    harness.click(line_x + 22, line_y);
    std::thread::sleep(Duration::from_millis(100));
    harness.send_key("C-v");

    assert!(
        harness.wait_for_text("loopinteractive demo", REACTION_TIMEOUT),
        "scenario 10: pasted selection did not appear in the editor"
    );
}

// ---------------------------------------------------------------------------
// 11 — scrollbar hover is per part: only the hovered arrow changes (#82)
// ---------------------------------------------------------------------------

const HOVER_SETTLE: Duration = Duration::from_millis(150);

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_11_scrollbar_arrow_hover_is_per_part() {
    let Some(harness) = Harness::start() else {
        return;
    };

    // Tile once so the ListBox is fully visible; each theme pass only raises
    // the window it inspects.
    tile_windows(&harness);

    // Workbench has clearly distinct hover pens, and the built-in/JSON Turbo
    // Vision theme is the default look the bug was reported against.
    for theme in ["Workbench", "Turbo Vision"] {
        check_scrollbar_hover_for_theme(&harness, theme);
    }
}

fn tile_windows(harness: &Harness) {
    assert!(
        harness.click_text("Window"),
        "menu bar entry 'Window' not found"
    );
    assert!(
        harness.wait_for_text("Tile", REACTION_TIMEOUT),
        "Window dropdown did not open"
    );
    assert!(harness.click_text("Tile"), "menu item 'Tile' not found");
    std::thread::sleep(Duration::from_millis(300));
}

fn check_scrollbar_hover_for_theme(harness: &Harness, theme: &str) {
    assert!(
        select_theme(harness, theme),
        "could not select the {theme} theme"
    );
    std::thread::sleep(Duration::from_millis(200));

    check_frame_scrollbar_arrows(harness, theme);
    check_listbox_scrollbar_arrows(harness, theme);

    println!("scenario 11 ({theme}): only the hovered arrow changed");
}

fn check_frame_scrollbar_arrows(harness: &Harness, theme: &str) {
    // Frame scrollbars of the Scroll Demo window (active while focused).
    assert!(
        harness.click_window_title("Scroll Demo"),
        "Scroll Demo title not found"
    );
    std::thread::sleep(HOVER_SETTLE);
    let grid = harness.capture();
    let rect = grid
        .window_rect("Scroll Demo")
        .expect("Scroll Demo frame not found");

    let neutral = (rect.x + 2, rect.y + 2);
    let vertical = rect.right();
    assert_only_arrow_changes(
        harness,
        &format!("{theme} Scroll Demo vertical start"),
        (vertical, rect.y + 1),
        neutral,
    );
    assert_only_arrow_changes(
        harness,
        &format!("{theme} Scroll Demo vertical end"),
        (vertical, rect.bottom().saturating_sub(1)),
        neutral,
    );

    let horizontal = rect.bottom();
    assert_only_arrow_changes(
        harness,
        &format!("{theme} Scroll Demo horizontal start"),
        (rect.x + 1, horizontal),
        neutral,
    );
    assert_only_arrow_changes(
        harness,
        &format!("{theme} Scroll Demo horizontal end"),
        (rect.right().saturating_sub(1), horizontal),
        neutral,
    );
}

fn check_listbox_scrollbar_arrows(harness: &Harness, theme: &str) {
    let grid = harness.capture();
    let (bx, by) = grid
        .find_text("Apple")
        .expect("ListBox first item not visible after Tile");
    harness.click(bx + 2, by);
    std::thread::sleep(HOVER_SETTLE);

    // The scrollbar is the last ListBox column; locate its two arrow cells by
    // their glyphs instead of assuming the resized list height.
    let sb_col = bx + 17;
    let grid = harness.capture();
    let start = (by..grid.height)
        .find(|&y| grid.cell(sb_col, y).is_some_and(|cell| cell.symbol == "▲"))
        .map(|y| (sb_col, y))
        .expect("ListBox scrollbar start arrow not found");
    let end = (by..grid.height)
        .rev()
        .find(|&y| grid.cell(sb_col, y).is_some_and(|cell| cell.symbol == "▼"))
        .map(|y| (sb_col, y))
        .expect("ListBox scrollbar end arrow not found");

    let neutral = (bx, by);
    assert_only_arrow_changes(harness, &format!("{theme} ListBox start"), start, neutral);
    assert_only_arrow_changes(harness, &format!("{theme} ListBox end"), end, neutral);
}

/// Hovers `arrow` with the pointer parked on `neutral` before and after, and
/// asserts that the hover changed exactly that one cell.
fn assert_only_arrow_changes(
    harness: &Harness,
    label: &str,
    arrow: (u16, u16),
    neutral: (u16, u16),
) {
    harness.mouse_move(neutral.0, neutral.1);
    std::thread::sleep(HOVER_SETTLE);
    let before = harness.capture();

    harness.mouse_move(arrow.0, arrow.1);
    std::thread::sleep(HOVER_SETTLE);
    let after = harness.capture();

    let changed = changed_cells(&before, &after);
    assert_eq!(
        changed,
        vec![arrow],
        "{label}: hovering {arrow:?} changed {changed:?}, expected only {arrow:?}"
    );

    let before_cell = before.cell(arrow.0, arrow.1).expect("arrow before hover");
    let after_cell = after.cell(arrow.0, arrow.1).expect("arrow after hover");
    assert!(
        before_cell.fg != after_cell.fg || before_cell.bg != after_cell.bg,
        "{label}: {arrow:?} changed only attributes, not fg/bg: \
         before={before_cell:?} after={after_cell:?}"
    );

    // Park the pointer again so the next check starts from an idle bar.
    harness.mouse_move(neutral.0, neutral.1);
    std::thread::sleep(HOVER_SETTLE);
}

fn changed_cells(before: &Grid, after: &Grid) -> Vec<(u16, u16)> {
    let mut changed = Vec::new();
    for y in 0..before.height.min(after.height) {
        for x in 0..before.width.min(after.width) {
            if before.cell(x, y) != after.cell(x, y) {
                changed.push((x, y));
            }
        }
    }
    changed
}

// ---------------------------------------------------------------------------
// 12 — hidden inactive theme: scrollbar follows window focus (#78)
// ---------------------------------------------------------------------------

fn is_scrollbar_glyph(symbol: &str) -> bool {
    matches!(symbol, "▲" | "▼" | "░" | "█")
}

/// Raises the Welcome window.
///
/// The demo puts Welcome's title row at y=4 below the menu bar, and later
/// windows cover its centred title at this pane size, so click the visible left
/// end of that title bar instead.
fn focus_welcome(harness: &Harness) -> bool {
    harness.click(6, 4);
    harness.wait_for_text("Welcome", REACTION_TIMEOUT)
}

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_12_hidden_theme_scrollbars_follow_focus() {
    let Some(harness) = Harness::start() else {
        return;
    };

    // Locate the Scroll Demo frame and its vertical bar in the default
    // (bordered) theme; switching themes does not move windows.
    assert!(
        harness.click_window_title("Scroll Demo"),
        "Scroll Demo title not found"
    );
    std::thread::sleep(Duration::from_millis(150));
    let grid = harness.capture();
    let rect = grid
        .window_rect("Scroll Demo")
        .expect("Scroll Demo frame not found");
    let bar_col = rect.right();
    let rows: Vec<u16> = ((rect.y + 1)..rect.bottom()).collect();
    assert!(!rows.is_empty(), "Scroll Demo frame too small");
    assert!(
        grid.cell(bar_col, rect.y + 1)
            .is_some_and(|cell| cell.symbol == "▲"),
        "focused Scroll Demo must draw its scrollbar before the theme switch"
    );

    // The Windows themes set `scrollbar_inactive: "hidden"`.
    assert!(
        select_theme(&harness, "Windows"),
        "Windows theme (hidden inactive) not selectable"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        harness.click_window_title("Scroll Demo"),
        "Scroll Demo title not found after the theme switch"
    );
    std::thread::sleep(Duration::from_millis(150));

    let focused = harness.capture();
    assert!(
        focused
            .cell(bar_col, rect.y + 1)
            .is_some_and(|cell| cell.symbol == "▲"),
        "hidden theme must still draw the focused scrollbar"
    );

    // Focusing another window blurs Scroll Demo: the bar must vanish.
    assert!(focus_welcome(&harness), "Welcome title not found");
    std::thread::sleep(Duration::from_millis(200));
    let unfocused = harness.capture();
    let leftover: Vec<(u16, u16, String)> = rows
        .iter()
        .filter_map(|&y| {
            let cell = unfocused.cell(bar_col, y)?;
            is_scrollbar_glyph(&cell.symbol).then(|| (bar_col, y, cell.symbol.clone()))
        })
        .collect();
    assert!(
        leftover.is_empty(),
        "Windows theme must hide the unfocused scrollbar, still drawn: {leftover:?}"
    );

    // Refocusing brings it back.
    assert!(
        harness.click_window_title("Scroll Demo"),
        "Scroll Demo title not found on refocus"
    );
    std::thread::sleep(Duration::from_millis(200));
    let again = harness.capture();
    assert!(
        again
            .cell(bar_col, rect.y + 1)
            .is_some_and(|cell| cell.symbol == "▲"),
        "focus must bring the hidden scrollbar back"
    );

    println!("scenario 12: hidden inactive scrollbar disappeared on blur and returned on focus");
}

// ---------------------------------------------------------------------------
// 13 — range 0: no thumb, only disabled arrows/track (#78)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_13_range_zero_window_shows_no_thumb() {
    let Some(harness) = Harness::start() else {
        return;
    };

    // Welcome uses `Window::editor()` (both scrollbars) but its content fits
    // the interior, so both scroll ranges are zero.
    assert!(focus_welcome(&harness), "Welcome title not found");
    std::thread::sleep(Duration::from_millis(150));
    let grid = harness.capture();
    let rect = grid
        .window_rect("Welcome")
        .expect("Welcome frame not found");

    let mut thumbs = Vec::new();
    for y in rect.y..=rect.bottom() {
        for x in rect.x..=rect.right() {
            if grid.cell(x, y).is_some_and(|cell| cell.symbol == "█") {
                thumbs.push((x, y));
            }
        }
    }
    assert!(
        thumbs.is_empty(),
        "range-0 window must not draw a thumb: {thumbs:?}"
    );
    assert!(
        grid.cell(rect.right(), rect.y + 1)
            .is_some_and(|cell| cell.symbol == "▲"),
        "range-0 scrollbar should still draw its (disabled) arrows"
    );

    println!("scenario 13: range-0 Welcome draws no thumb");
}

// ---------------------------------------------------------------------------
// 9b — cursor shape follows the editor insert/overwrite toggle (#80)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_9_cursor_shape_editor_and_insert() {
    let Some(harness) = Harness::start() else {
        return;
    };

    if harness.cursor_shape().is_none() {
        println!("scenario 9: skipped — tmux < 3.6 has no cursor_shape variable");
        return;
    }

    assert!(
        harness.click_text("//! turbo-tui"),
        "editor anchor not found"
    );
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        harness.cursor_shape().as_deref(),
        Some("bar|1"),
        "editor insert mode must show a blinking bar"
    );

    harness.send_key("Insert");
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        harness.cursor_shape().as_deref(),
        Some("block|1"),
        "overwrite mode must show a blinking block"
    );

    harness.send_key("Insert");
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        harness.cursor_shape().as_deref(),
        Some("bar|1"),
        "a second Insert must return to insert mode"
    );

    println!("scenario 9: editor cursor shape toggles bar/block on Insert");
}

// ---------------------------------------------------------------------------
// 12 — System monitor data widgets update live (#44)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_12_system_monitor_updates_live() {
    let Some(harness) = Harness::start_with_monitor() else {
        return;
    };

    assert!(
        harness.wait_for_text("System monitor", REACTION_TIMEOUT),
        "System monitor window did not render"
    );
    assert!(
        harness.wait_for_text("CPU", REACTION_TIMEOUT),
        "CPU gauge label did not render"
    );
    assert!(
        harness.wait_for_text("%", REACTION_TIMEOUT),
        "gauge/chart percentage output did not render"
    );

    let before_grid = harness.capture();
    let before = before_grid
        .window_rect("System monitor")
        .expect("System monitor frame not found");
    let before_rows: Vec<String> = (before.y..before.bottom())
        .map(|y| before_grid.row_text(y))
        .collect();

    let changed = wait_until(Duration::from_secs(8), || {
        let grid = harness.capture();
        (before.y..before.bottom())
            .map(|y| grid.row_text(y))
            .ne(before_rows.iter().cloned())
    });
    assert!(
        changed,
        "System monitor content did not change within 8s of /proc sampling"
    );

    println!("scenario 12: System monitor updated live from /proc");
}

// ---------------------------------------------------------------------------
// 13 — resizing the System monitor widens the CPU chart (#44)
// ---------------------------------------------------------------------------

/// Returns `(widest_count, last_x)` for the interior row of `outer` that holds
/// the most horizontal rule cells (`─` axis or `·` threshold line).
fn widest_rule_span(grid: &Grid, outer: Rect80) -> (usize, usize) {
    widest_rule_span_in_rows(grid, outer, outer.y + 1, outer.bottom())
}

/// Returns `(widest_count, last_x)` for the interior row of `outer`, restricted
/// to the half-open row range `y_start..y_end`, that holds the most horizontal
/// rule cells (`─` axis or `·` threshold line).
fn widest_rule_span_in_rows(
    grid: &Grid,
    outer: Rect80,
    y_start: u16,
    y_end: u16,
) -> (usize, usize) {
    let mut best = (0_usize, 0_usize);
    let start = y_start.max(outer.y + 1);
    let end = y_end.min(outer.bottom());
    for y in start..end {
        let mut count = 0_usize;
        let mut last_x = 0_usize;
        for x in (outer.x + 1)..outer.right() {
            if grid
                .cell(x, y)
                .is_some_and(|cell| matches!(cell.symbol.as_str(), "─" | "·"))
            {
                count += 1;
                last_x = usize::from(x);
            }
        }
        if count > best.0 {
            best = (count, last_x);
        }
    }
    best
}

/// True when any cell below `header_row` inside `region` shows a vertical block
/// bar glyph (full `█` or an eighth block), proving the sparkline band is drawn.
fn sparkline_has_block_bars(grid: &Grid, region: Rect80, header_row: u16) -> bool {
    (header_row + 1..region.bottom()).any(|y| {
        (region.x + 1..region.right()).any(|x| {
            grid.cell(x, y).is_some_and(|cell| {
                matches!(
                    cell.symbol.as_str(),
                    "█" | "▁" | "▂" | "▃" | "▄" | "▅" | "▆" | "▇"
                )
            })
        })
    })
}

/// Block-bar glyphs a sparkline band may draw.
fn is_bar_glyph(symbol: &str) -> bool {
    matches!(symbol, "█" | "▁" | "▂" | "▃" | "▄" | "▅" | "▆" | "▇")
}

/// Columns inside the plotted data range (`first..=last` bar column) that show
/// no bar glyph in any band row below `header_row`.
///
/// The x range is bucketed per column and sparse buckets hold the previous
/// value, so widening the widget must never open a blank column inside the
/// measured range.
fn blank_bar_columns(grid: &Grid, region: Rect80, header_row: u16) -> Vec<u16> {
    let drawn: Vec<u16> = (region.x + 1..region.right())
        .filter(|&x| {
            (header_row + 1..region.bottom()).any(|y| {
                grid.cell(x, y)
                    .is_some_and(|cell| is_bar_glyph(&cell.symbol))
            })
        })
        .collect();
    let (Some(first), Some(last)) = (drawn.first(), drawn.last()) else {
        return Vec::new();
    };
    (*first..=*last).filter(|x| !drawn.contains(x)).collect()
}

/// Row inside `region` that carries both x-axis time labels (`0 s` and `60 s`)
/// but is not the chart title.
fn time_label_row(grid: &Grid, region: Rect80) -> Option<u16> {
    (region.y..region.bottom()).find(|&y| {
        let row = grid.row_text(y);
        row.contains("0 s") && row.contains("60 s") && !row.contains("history")
    })
}

/// Captures repeatedly until the MEM sparkline shows block bars.
///
/// The demo dispatches its first `/proc` sample shortly after startup, so the
/// sparkline title is visible before the series has data.
fn wait_for_sparkline_bars(harness: &Harness) -> bool {
    wait_until(Duration::from_secs(4), || {
        let grid = harness.capture();
        let Some(window) = grid.window_rect("System monitor") else {
            return false;
        };
        let Some(header) = grid.find_text("MEM history (60 s)") else {
            return false;
        };
        sparkline_has_block_bars(&grid, window, header.1)
    })
}

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_13_system_monitor_resize_widens_chart() {
    let Some(harness) = Harness::start_with_monitor() else {
        return;
    };

    assert!(
        harness.wait_for_text("System monitor", REACTION_TIMEOUT),
        "System monitor window did not render"
    );
    assert!(
        harness.wait_for_text("CPU history (60 s)", REACTION_TIMEOUT),
        "CPU chart title did not render"
    );
    assert!(
        harness.wait_for_text("MEM history (60 s)", REACTION_TIMEOUT),
        "MEM sparkline title did not render"
    );

    assert!(
        wait_for_sparkline_bars(&harness),
        "the MEM sparkline must render vertical block bars below its header"
    );

    let grid = harness.capture();
    let before = grid
        .window_rect("System monitor")
        .expect("System monitor frame not found");
    let (before_count, before_last_x) = widest_rule_span(&grid, before);
    assert!(
        before_count >= 20,
        "chart is not drawn with horizontal axes/threshold rules before the resize: \
         ({before_count}, {before_last_x})"
    );

    // The x range is a time axis: widening the window must add columns (finer
    // buckets), not stretch the samples across a wider span.
    assert_time_axis_has_no_bar_gaps(&grid, before, "before the resize");

    // Grow 12 columns to the right via the bottom-right resize grip, exactly
    // like scenario 8.
    harness.drag(
        (before.right(), before.bottom()),
        (before.right() + 12, before.bottom()),
        4,
    );
    std::thread::sleep(Duration::from_millis(250));

    let grid = harness.capture();
    let after = grid
        .window_rect("System monitor")
        .expect("System monitor frame not found after resize");
    assert!(
        after.width >= before.width + 10,
        "window did not widen: before {before:?}, after {after:?}"
    );

    let (after_count, after_last_x) = widest_rule_span(&grid, after);
    assert!(
        after_count >= before_count + 8 && after_last_x >= before_last_x + 8,
        "resizing must widen the chart: before ({before_count}, {before_last_x}), \
         after ({after_count}, {after_last_x})"
    );

    // Widening increases the resolution: same x range, more columns, and no
    // blank column inside the plotted range.
    assert_time_axis_has_no_bar_gaps(&grid, after, "after the resize");

    println!(
        "scenario 13: chart rules widened from ({before_count}, {before_last_x}) to \
         ({after_count}, {after_last_x}); window {before:?} -> {after:?}"
    );
}

/// Asserts the monitor keeps its 0 s..60 s time axis and draws every bar
/// column inside the plotted range, with no gap.
fn assert_time_axis_has_no_bar_gaps(grid: &Grid, window: Rect80, when: &str) {
    assert!(
        time_label_row(grid, window).is_some(),
        "the 0 s..60 s time axis labels are missing {when}"
    );
    let (_, header_row) = grid
        .find_text("MEM history (60 s)")
        .unwrap_or_else(|| panic!("MEM sparkline header missing {when}"));
    let blanks = blank_bar_columns(grid, window, header_row);
    assert!(
        blanks.is_empty(),
        "blank bar columns inside the plotted range {when}: {blanks:?}"
    );
}

// ---------------------------------------------------------------------------
// 13b — a fixed-height sparkline pinned to the bottom grows downwards (#44)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_13b_system_monitor_sparkline_grows_to_bottom() {
    let Some(harness) = Harness::start_with_monitor() else {
        return;
    };
    assert!(
        harness.wait_for_text("MEM history (60 s)", REACTION_TIMEOUT),
        "MEM sparkline title did not render"
    );
    assert!(
        wait_for_sparkline_bars(&harness),
        "the MEM sparkline must render vertical block bars below its header"
    );

    // A fixed-height view anchored to the bottom must grow on both Y axes. With
    // only LO_Y the sparkline would collapse to height 0 and vanish from the
    // capture. The window starts at its 16-row minimum size and the drag is
    // clamped by the desktop bottom, so four extra rows are all the room.
    let grid = harness.capture();
    let before = grid
        .window_rect("System monitor")
        .expect("System monitor frame not found");
    let before_spark = grid
        .find_text("MEM history (60 s)")
        .expect("sparkline header before resize");

    harness.drag(
        (before.right(), before.bottom()),
        (before.right(), before.bottom() + 6),
        4,
    );
    std::thread::sleep(Duration::from_millis(250));

    let grid = harness.capture();
    let taller = grid
        .window_rect("System monitor")
        .expect("System monitor frame not found after vertical resize");
    assert!(
        taller.height >= before.height + 4,
        "window did not grow taller: before {before:?}, after {taller:?}"
    );

    let after_spark = grid
        .find_text("MEM history (60 s)")
        .expect("sparkline header vanished after a vertical resize");
    assert!(
        after_spark.1 > before_spark.1,
        "sparkline header did not move down with the bottom edge: \
         before {before_spark:?}, after {after_spark:?}"
    );

    let (above_count, above_last_x) =
        widest_rule_span_in_rows(&grid, taller, taller.y + 1, after_spark.1);
    assert!(
        above_count >= 20,
        "chart was overdrawn by the sparkline after a vertical resize: widest rule row \
         above the sparkline has only {above_count} cells ({above_last_x})"
    );
    assert!(
        after_spark.1 + 4 <= taller.bottom(),
        "the four sparkline rows are not pinned to the bottom: header row {}, window bottom {}",
        after_spark.1,
        taller.bottom()
    );

    println!(
        "scenario 13b: window height {} -> {}; sparkline row {} -> {}",
        before.height, taller.height, before_spark.1, after_spark.1
    );
}

// ---------------------------------------------------------------------------
// 14 — Modern theme: chart and editor use the theme interior background (#44)
// ---------------------------------------------------------------------------

/// Background colour of the Modern theme's window interior, as tmux reports it.
fn modern_interior_bg() -> Color {
    let path = std::path::Path::new("themes/modern.json");
    let data = turbo_tui::theme_json::ThemeData::load_from_file(path)
        .expect("themes/modern.json must load");
    match data
        .to_theme()
        .window_interior
        .bg
        .expect("Modern interior background")
    {
        turbo_tui::core::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
        other => panic!("Modern interior background should be RGB, got {other:?}"),
    }
}

#[test]
#[ignore = "opt-in: TURBO_TUI_E2E=1 cargo test --test e2e -- --ignored"]
fn scenario_14_modern_theme_fills_chart_and_editor_backgrounds() {
    let Some(harness) = Harness::start_with_monitor() else {
        return;
    };

    assert!(
        harness.wait_for_text("System monitor", REACTION_TIMEOUT),
        "System monitor window did not render"
    );
    assert!(
        harness.wait_for_text("CPU history (60 s)", REACTION_TIMEOUT),
        "CPU chart title did not render"
    );
    assert!(
        select_theme(&harness, "Modern"),
        "Modern theme could not be selected from the Window menu"
    );
    std::thread::sleep(Duration::from_millis(300));

    let expected = modern_interior_bg();
    assert_ne!(
        expected,
        Color::Ansi(4),
        "Modern must not use the Turbo Vision blue"
    );

    // Chart + gauges + sparkline: every interior cell of the monitor must carry
    // the theme window interior background (all chart pens derive it).
    let grid = harness.capture();
    let outer = grid
        .window_rect("System monitor")
        .expect("System monitor frame not found");
    let interior = outer.inner(grid.width, grid.height);
    let holes: Vec<(u16, u16, Color)> = interior_cells(interior)
        .filter(|(x, y)| grid.bg_at(*x, *y) != expected)
        .map(|(x, y)| (x, y, grid.bg_at(x, y)))
        .collect();
    assert!(
        holes.is_empty(),
        "{} monitor interior cells do not use the Modern window background {expected:?}, e.g. {:?}",
        holes.len(),
        &holes[..holes.len().min(8)]
    );

    // Raise the editor by clicking its visible left strip (the monitor window is
    // in front and only covers x >= 16), then check the same background.
    harness.mouse_down(2, 6);
    harness.mouse_up(2, 6);
    std::thread::sleep(Duration::from_millis(300));

    let grid = harness.capture();
    let outer = grid
        .window_rect("Editor — demo.rs")
        .expect("editor frame not found after raising it");
    let mut interior = outer.inner(grid.width, grid.height);
    // The vertical scrollbar sits on the right border; its track styling can
    // bleed one cell into the interior (see check_editor_background).
    let has_vertical_scrollbar = (outer.y..=outer.bottom()).any(|y| {
        grid.cell(outer.right(), y)
            .is_some_and(|cell| matches!(cell.symbol.as_str(), "▲" | "▼" | "█" | "░"))
    });
    if has_vertical_scrollbar && interior.width > 1 {
        interior.width -= 1;
    }
    let holes: Vec<(u16, u16, Color)> = interior_cells(interior)
        .filter(|(x, y)| grid.bg_at(*x, *y) != expected)
        .map(|(x, y)| (x, y, grid.bg_at(x, y)))
        .collect();
    assert!(
        holes.is_empty(),
        "{} editor interior cells do not use the Modern window background {expected:?}, e.g. {:?}",
        holes.len(),
        &holes[..holes.len().min(8)]
    );

    println!("scenario 14: Modern chart and editor backgrounds = {expected:?}");
}
