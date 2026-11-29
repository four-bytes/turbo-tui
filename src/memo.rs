//! `Memo` — multi-line text editor widget.
//!
//! A multi-line text editing widget supporting text insertion, deletion,
//! cursor movement, scrolling, and terminal cursor placement. Designed
//! to be embedded in a `Window` with scrollbar support via
//! [`content_size_hint()`], [`scroll_to()`], and [`scroll_position()`].
//!
//! # Example
//!
//! ```ignore
//! use four_turbo_tui::{Memo, Rect};
//!
//! let mut memo = Memo::new(Rect::new(1, 1, 38, 10))
//!     .with_text("Hello\nWorld");
//! ```

use crate::canvas::Canvas;
use crate::clipboard;
use crate::core::{Position, Rect};
use crate::cursor::CursorShape;
use crate::theme;
use crate::view::{
    Event, EventKind, GrowMode, View, ViewBase, ViewId, OF_SELECTABLE, SF_DRAGGING, SF_FOCUSED,
};
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use std::any::Any;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

/// Maximum interval between two clicks that still counts as a double/triple
/// click.
const MULTI_CLICK_INTERVAL: Duration = Duration::from_millis(500);

/// Last click, used to distinguish single, double and triple clicks.
#[derive(Debug, Clone, Copy)]
struct ClickRecord {
    at: Instant,
    line: usize,
    byte: usize,
    count: u8,
}

/// Multi-line text editor widget.
///
/// Provides full text editing capabilities:
/// - Text insertion at cursor (all printable characters + Enter for newlines)
/// - Cursor movement (Up/Down/Left/Right, Home/End, PageUp/PageDown)
/// - Deletion (Backspace, Delete)
/// - Mouse click to place cursor
/// - Auto-scrolling to keep cursor visible
/// - Content size reporting for parent window scrollbars
/// - Scroll position management for external scrollbar sync
/// - Terminal cursor placement when focused
///
/// # Visual Style
///
/// ```text
/// ┌───────────────────────────────────────────┐
/// │ Line 1 text ▎                              │
/// │ Line 2 text                                │
/// │ Line 3 text                                │
/// │ ...                                        │
/// └───────────────────────────────────────────┘
/// ```
pub struct Memo {
    /// Embedded base providing `ViewId`, bounds, state, options.
    base: ViewBase,
    /// Lines of text.
    text: Vec<String>,
    /// Cursor position as (line, column byte offset).
    cursor: (usize, usize),
    /// Fixed end of the selection. The cursor is the active end. `None` means
    /// there is no selection.
    anchor: Option<(usize, usize)>,
    /// Whether a mouse drag currently extends the selection.
    selecting: bool,
    /// Whether typed characters replace the character under the caret.
    overwrite: bool,
    /// Last click for double/triple click detection.
    last_click: Option<ClickRecord>,
    /// Scroll offset as (vertical lines, horizontal columns).
    scroll: (usize, usize),
}

impl Memo {
    /// Create a new empty memo with the given bounds.
    ///
    /// The memo starts with a single empty line, cursor at (0,0),
    /// no scroll offset, and is selectable (can receive focus).
    ///
    /// # Arguments
    ///
    /// * `bounds` — Position and size of the edit area.
    #[must_use]
    pub fn new(bounds: Rect) -> Self {
        let mut base = ViewBase::with_options(bounds, OF_SELECTABLE);
        base.set_grow_mode(GrowMode::GROW_HI_X | GrowMode::GROW_HI_Y);
        Self {
            base,
            text: vec![String::new()],
            cursor: (0, 0),
            anchor: None,
            selecting: false,
            overwrite: false,
            last_click: None,
            scroll: (0, 0),
        }
    }

    /// Set the grow mode used when the owning container is resized.
    ///
    /// Defaults to [`GrowMode::GROW_HI_X`]`|`[`GrowMode::GROW_HI_Y`] so the
    /// memo fills its window interior.
    #[must_use]
    pub fn with_grow_mode(mut self, mode: GrowMode) -> Self {
        self.base.set_grow_mode(mode);
        self
    }

    /// Set the initial text content, splitting on newlines.
    ///
    /// At least one line is always present (even for empty text).
    #[must_use]
    pub fn with_text(mut self, text: &str) -> Self {
        if text.is_empty() {
            self.text = vec![String::new()];
        } else {
            self.text = text.lines().map(ToString::to_string).collect();
            if self.text.is_empty() {
                self.text = vec![String::new()];
            }
        }
        self.cursor = (0, 0);
        self.anchor = None;
        self.selecting = false;
        self.last_click = None;
        self.scroll = (0, 0);
        self.clamp_cursor();
        self
    }

    /// Get the current text as a single string with newline separators.
    #[must_use]
    pub fn text(&self) -> String {
        self.text.join("\n")
    }

    /// Get a reference to the lines vector.
    #[must_use]
    pub fn lines(&self) -> &[String] {
        &self.text
    }

    /// Get the current cursor position `(line, column)`.
    #[must_use]
    pub fn cursor(&self) -> (usize, usize) {
        self.cursor
    }

    /// Returns whether the memo is in overwrite mode.
    #[must_use]
    pub fn overwrite(&self) -> bool {
        self.overwrite
    }

    /// Enables or disables overwrite mode.
    pub fn set_overwrite(&mut self, overwrite: bool) {
        self.overwrite = overwrite;
    }

    /// Toggles between insert and overwrite mode.
    pub fn toggle_overwrite(&mut self) {
        self.overwrite = !self.overwrite;
    }

    /// Get the current scroll offset `(vertical, horizontal)`.
    #[must_use]
    pub fn scroll(&self) -> (usize, usize) {
        self.scroll
    }

    /// Get the total number of lines.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.text.len()
    }

    /// Get the maximum line width (in bytes) across all lines.
    #[must_use]
    pub fn max_line_width(&self) -> usize {
        self.text.iter().map(String::len).max().unwrap_or(0)
    }

    // ── Grapheme- and width-aware position helpers ─────────────────────

    /// Snaps a byte offset down to the start of its grapheme cluster.
    fn floor_grapheme(s: &str, pos: usize) -> usize {
        if pos >= s.len() {
            return s.len();
        }
        let mut p = pos;
        while p > 0 && !s.is_char_boundary(p) {
            p -= 1;
        }
        for (start, grapheme) in s.grapheme_indices(true) {
            let end = start + grapheme.len();
            if p >= start && p < end {
                return start;
            }
        }
        p
    }

    /// Byte offset of the grapheme before `pos`.
    fn prev_grapheme(s: &str, pos: usize) -> usize {
        let pos = Self::floor_grapheme(s, pos);
        s[..pos]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(start, _)| start)
    }

    /// Byte offset just after the grapheme at `pos`.
    fn next_grapheme(s: &str, pos: usize) -> usize {
        let pos = Self::floor_grapheme(s, pos);
        s[pos..]
            .graphemes(true)
            .next()
            .map_or(s.len(), |grapheme| pos + grapheme.len())
    }

    /// Display width of a string in terminal cells.
    fn display_width(s: &str) -> usize {
        s.graphemes(true)
            .map(unicode_width::UnicodeWidthStr::width)
            .sum()
    }

    /// Display column of a byte offset, counted in terminal cells.
    #[must_use]
    pub fn display_column(&self, line: usize, byte: usize) -> usize {
        let Some(text) = self.text.get(line) else {
            return 0;
        };
        let byte = Self::floor_grapheme(text, byte.min(text.len()));
        Self::display_width(&text[..byte])
    }

    /// Byte offset of a display column. Columns inside a wide grapheme snap to
    /// that grapheme's start.
    #[must_use]
    pub fn byte_at_display_column(&self, line: usize, column: usize) -> usize {
        let Some(text) = self.text.get(line) else {
            return 0;
        };
        let mut width = 0;
        for (start, grapheme) in text.grapheme_indices(true) {
            if width >= column {
                return start;
            }
            width += unicode_width::UnicodeWidthStr::width(grapheme);
            if width > column {
                return start;
            }
        }
        text.len()
    }

    /// The visible slice of a line at the current horizontal scroll offset.
    #[must_use]
    pub fn visible_text(&self, line: usize) -> &str {
        let Some(text) = self.text.get(line) else {
            return "";
        };
        let offset = Self::floor_grapheme(text, self.scroll.1.min(text.len()));
        &text[offset..]
    }

    // ── Selection API ──────────────────────────────────────────────────

    /// The selection as ordered `(start, end)` positions, or `None` when empty.
    #[must_use]
    pub fn selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor = self.anchor?;
        match anchor.cmp(&self.cursor) {
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Less => Some((anchor, self.cursor)),
            std::cmp::Ordering::Greater => Some((self.cursor, anchor)),
        }
    }
    /// Whether a non-empty selection exists.
    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    /// Per-line `(line, start_byte, end_byte)` ranges of the selection.
    #[must_use]
    pub fn selection_ranges(&self) -> Vec<(usize, usize, usize)> {
        let Some((start, end)) = self.selection() else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        for line in start.0..=end.0 {
            let line_len = self.text.get(line).map_or(0, String::len);
            let from = if line == start.0 { start.1 } else { 0 };
            let to = if line == end.0 { end.1 } else { line_len };
            if to > from {
                ranges.push((line, from, to));
            }
        }
        ranges
    }

    /// Lines whose trailing line break is part of the selection.
    #[must_use]
    pub fn selection_line_breaks(&self) -> Vec<usize> {
        let Some((start, end)) = self.selection() else {
            return Vec::new();
        };
        (start.0..end.0).collect()
    }

    /// The selected text, with `\n` between lines, or `None` when empty.
    #[must_use]
    pub fn selection_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        let start_line = self.text.get(start.0)?;
        let end_line = self.text.get(end.0)?;
        let from = Self::floor_grapheme(start_line, start.1.min(start_line.len()));
        let to = Self::floor_grapheme(end_line, end.1.min(end_line.len()));
        if start.0 == end.0 {
            return Some(start_line[from..to].to_owned());
        }
        let mut out = String::new();
        out.push_str(&start_line[from..]);
        for line in start.0 + 1..end.0 {
            out.push('\n');
            if let Some(text) = self.text.get(line) {
                out.push_str(text);
            }
        }
        out.push('\n');
        out.push_str(&end_line[..to]);
        Some(out)
    }

    /// Selects the whole buffer.
    pub fn select_all(&mut self) {
        self.anchor = Some((0, 0));
        let last = self.text.len().saturating_sub(1);
        self.cursor = (last, self.text.get(last).map_or(0, String::len));
        self.base.mark_dirty();
    }

    /// Selects the word (or single grapheme) under `(line, byte)`.
    pub fn select_word_at(&mut self, line: usize, byte: usize) {
        let Some(text) = self.text.get(line) else {
            return;
        };
        let byte = Self::floor_grapheme(text, byte.min(text.len()));
        let mut containing: Option<(usize, usize)> = None;
        let mut last: Option<(usize, usize)> = None;
        for (start, grapheme) in text.grapheme_indices(true) {
            let end = start + grapheme.len();
            last = Some((start, end));
            if byte >= start && byte < end {
                containing = Some((start, end));
                break;
            }
        }
        let Some((mut start, mut end)) = containing.or(last) else {
            self.anchor = Some((line, 0));
            self.cursor = (line, 0);
            return;
        };
        let is_word = |slice: &str| {
            slice
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        };
        if is_word(&text[start..end]) {
            while start > 0 {
                let previous = Self::prev_grapheme(text, start);
                if is_word(&text[previous..start]) {
                    start = previous;
                } else {
                    break;
                }
            }
            while end < text.len() {
                let next = Self::next_grapheme(text, end);
                if is_word(&text[end..next]) {
                    end = next;
                } else {
                    break;
                }
            }
        }
        self.anchor = Some((line, start));
        self.cursor = (line, end);
    }

    /// Selects a whole line.
    pub fn select_line_at(&mut self, line: usize) {
        let Some(text) = self.text.get(line) else {
            return;
        };
        self.anchor = Some((line, 0));
        self.cursor = (line, text.len());
    }

    /// Copies the selection into the internal/OSC 52 clipboard.
    pub fn copy_selection(&mut self) -> bool {
        let Some(text) = self.selection_text() else {
            return false;
        };
        clipboard::copy(text);
        true
    }

    /// Copies and deletes the selection.
    pub fn cut_selection(&mut self) -> bool {
        let Some(text) = self.selection_text() else {
            return false;
        };
        clipboard::copy(text);
        self.delete_selection()
    }

    /// Replaces the selection (or inserts at the caret) with the clipboard.
    pub fn paste_clipboard(&mut self) -> bool {
        let Some(text) = clipboard::paste() else {
            return false;
        };
        self.delete_selection();
        self.insert_text(&text);
        self.scroll_to_cursor();
        true
    }

    /// Deletes the selected range and leaves the caret at its start.
    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection() else {
            return false;
        };
        let Some(start_line) = self.text.get(start.0) else {
            return false;
        };
        let Some(end_line) = self.text.get(end.0) else {
            return false;
        };
        let from = Self::floor_grapheme(start_line, start.1.min(start_line.len()));
        let to = Self::floor_grapheme(end_line, end.1.min(end_line.len()));
        if start.0 == end.0 {
            self.text[start.0].replace_range(from..to, "");
        } else {
            let before = start_line[..from].to_owned();
            let after = end_line[to..].to_owned();
            self.text
                .splice(start.0..=end.0, [format!("{before}{after}")]);
        }
        self.cursor = (start.0, from);
        self.anchor = None;
        self.base.mark_dirty();
        true
    }

    /// Inserts text (which may contain newlines) at the caret.
    fn insert_text(&mut self, text: &str) {
        let (line, col) = self.cursor;
        if line >= self.text.len() {
            return;
        }
        let col = Self::floor_grapheme(&self.text[line], col.min(self.text[line].len()));
        let before = self.text[line][..col].to_owned();
        let after = self.text[line][col..].to_owned();
        let mut segments: Vec<String> = text.split('\n').map(ToString::to_string).collect();
        let last = segments.len().saturating_sub(1);
        segments[0] = format!("{before}{}", segments[0]);
        segments[last] = format!("{}{after}", segments[last]);
        let caret_col = segments[last].len().saturating_sub(after.len());
        self.text.splice(line..=line, segments);
        let final_line = line + last;
        let line_text = &self.text[final_line];
        let snapped =
            if Self::floor_grapheme(line_text, caret_col.min(line_text.len())) == caret_col {
                caret_col
            } else {
                Self::next_grapheme(line_text, caret_col.min(line_text.len()))
            };
        self.cursor = (final_line, snapped);
        self.anchor = None;
        self.base.mark_dirty();
    }

    /// Starts a selection at the caret unless one is already anchored.
    fn begin_extend(&mut self) {
        if self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
    }

    fn clear_selection(&mut self) {
        self.anchor = None;
    }

    /// Insert a character at the cursor position.
    fn insert_char(&mut self, c: char) {
        let (line, col) = self.cursor;
        if line < self.text.len() {
            let col = Self::floor_grapheme(&self.text[line], col.min(self.text[line].len()));
            if c == '\n' {
                // Split line at cursor
                let rest = self.text[line][col..].to_string();
                self.text[line].truncate(col);
                self.text.insert(line + 1, rest);
                self.cursor = (line + 1, 0);
            } else if self.overwrite && self.anchor.is_none() && col < self.text[line].len() {
                // Replace the grapheme under the caret instead of inserting.
                let next = Self::next_grapheme(&self.text[line], col);
                self.text[line].replace_range(col..next, &c.to_string());
                self.cursor.1 += c.len_utf8();
            } else {
                self.text[line].insert(col, c);
                self.cursor.1 += c.len_utf8();
            }
            self.anchor = None;
            self.base.mark_dirty();
        }
    }

    /// Delete the grapheme before the cursor (Backspace).
    fn delete_before_cursor(&mut self) {
        let (line, col) = self.cursor;
        if col > 0 && line < self.text.len() {
            // Delete within the same line
            let prev = Self::prev_grapheme(&self.text[line], col);
            self.text[line].replace_range(prev..col, "");
            self.cursor.1 = prev;
        } else if col == 0 && line > 0 {
            // Join with previous line
            let prev_len = self.text[line - 1].len();
            let rest = self.text.remove(line);
            self.text[line - 1].push_str(&rest);
            self.cursor = (line - 1, prev_len);
        }
        self.anchor = None;
        self.base.mark_dirty();
    }

    /// Delete the grapheme at the cursor position (Delete).
    fn delete_at_cursor(&mut self) {
        let (line, col) = self.cursor;
        if line >= self.text.len() {
            return;
        }
        let col = Self::floor_grapheme(&self.text[line], col.min(self.text[line].len()));
        if col < self.text[line].len() {
            // Delete within line
            let next = Self::next_grapheme(&self.text[line], col);
            self.text[line].replace_range(col..next, "");
        } else if line + 1 < self.text.len() {
            // Join with next line
            let rest = self.text.remove(line + 1);
            self.text[line].push_str(&rest);
        }
        self.anchor = None;
        self.base.mark_dirty();
    }

    /// Move cursor up one line.
    fn cursor_up(&mut self) {
        if self.cursor.0 > 0 {
            self.cursor.0 -= 1;
            self.clamp_cursor_col();
        }
    }

    /// Move cursor down one line.
    fn cursor_down(&mut self) {
        if self.cursor.0 + 1 < self.text.len() {
            self.cursor.0 += 1;
            self.clamp_cursor_col();
        }
    }

    /// Move cursor left one character.
    fn cursor_left(&mut self) {
        if self.cursor.1 > 0 {
            let prev = Self::prev_grapheme(&self.text[self.cursor.0], self.cursor.1);
            self.cursor.1 = prev;
        } else if self.cursor.0 > 0 {
            // Move to end of previous line
            self.cursor.0 -= 1;
            self.cursor.1 = self.text[self.cursor.0].len();
        }
    }

    /// Move cursor right one character.
    fn cursor_right(&mut self) {
        let (line, col) = self.cursor;
        if line < self.text.len() && col < self.text[line].len() {
            let next = Self::next_grapheme(&self.text[line], col);
            self.cursor.1 = next;
        } else if line + 1 < self.text.len() {
            // Move to start of next line
            self.cursor.0 += 1;
            self.cursor.1 = 0;
        }
    }

    /// Move cursor to the beginning of the current line.
    fn cursor_home(&mut self) {
        self.cursor.1 = 0;
    }

    /// Move cursor to the end of the current line.
    fn cursor_end(&mut self) {
        if self.cursor.0 < self.text.len() {
            self.cursor.1 = self.text[self.cursor.0].len();
        }
    }

    /// Scroll up by one page (minus one line to preserve context).
    fn page_up(&mut self) {
        let visible = self.visible_lines();
        let rows = visible.saturating_sub(1);
        for _ in 0..rows {
            if self.cursor.0 == 0 {
                break;
            }
            self.cursor.0 = self.cursor.0.saturating_sub(1);
        }
        self.clamp_cursor_col();
        self.scroll_to_cursor();
    }

    /// Scroll down by one page (minus one line to preserve context).
    fn page_down(&mut self) {
        let visible = self.visible_lines();
        let rows = visible.saturating_sub(1);
        let max_line = self.text.len().saturating_sub(1);
        for _ in 0..rows {
            if self.cursor.0 >= max_line {
                break;
            }
            self.cursor.0 += 1;
        }
        self.clamp_cursor_col();
        self.scroll_to_cursor();
    }

    /// Number of visible text lines in the bounds.
    fn visible_lines(&self) -> usize {
        usize::from(self.base.bounds().height).max(1)
    }

    /// Visible columns in the bounds.
    fn visible_cols(&self) -> usize {
        usize::from(self.base.bounds().width).max(1)
    }

    /// Clamp cursor column to the current line length.
    fn clamp_cursor_col(&mut self) {
        if self.cursor.0 < self.text.len() {
            let text = &self.text[self.cursor.0];
            self.cursor.1 = Self::floor_grapheme(text, self.cursor.1.min(text.len()));
        } else {
            self.cursor.1 = 0;
        }
    }

    /// Clamp cursor line to valid range.
    fn clamp_cursor(&mut self) {
        let max_line = self.text.len().saturating_sub(1);
        if self.cursor.0 > max_line {
            self.cursor.0 = max_line;
        }
        self.clamp_cursor_col();
    }

    /// Scroll to keep cursor visible.
    fn scroll_to_cursor(&mut self) {
        let (line, col) = self.cursor;
        let visible = self.visible_lines();
        let cols = self.visible_cols();

        // Vertical scroll
        if line < self.scroll.0 {
            self.scroll.0 = line;
        } else if line >= self.scroll.0 + visible {
            self.scroll.0 = line.saturating_sub(visible).saturating_add(1);
        }

        // Horizontal scroll, measured in display cells so wide graphemes keep
        // the caret and the viewport aligned. `scroll.1` stays a byte offset.
        let cursor_col = self.display_column(line, col);
        let viewport_start = self.display_column(line, self.scroll.1);
        if cursor_col < viewport_start {
            self.scroll.1 = self.byte_at_display_column(line, cursor_col);
        } else if cursor_col >= viewport_start.saturating_add(cols) {
            let target = cursor_col.saturating_sub(cols).saturating_add(1);
            self.scroll.1 = self.byte_at_display_column(line, target);
        }
    }

    /// Check if a mouse position is inside the memo bounds.
    fn is_inside(&self, col: u16, row: u16) -> bool {
        let b = self.base.bounds();
        col >= b.x && col < b.x + b.width && row >= b.y && row < b.y + b.height
    }
}

impl View for Memo {
    fn id(&self) -> ViewId {
        self.base.id()
    }

    fn bounds(&self) -> Rect {
        self.base.bounds()
    }

    fn set_bounds(&mut self, bounds: Rect) {
        self.base.set_bounds(bounds);
        self.clamp_cursor();
    }

    fn draw(&self, canvas: &mut dyn Canvas, clip: Rect) {
        let bounds = self.base.bounds();
        let draw_area = bounds.intersection(clip);
        if draw_area.width == 0 || draw_area.height == 0 {
            return;
        }

        let (style, selection_style) = theme::with_current(|t| {
            if self.state() & SF_FOCUSED != 0 {
                (t.memo_focused, t.memo_selection)
            } else {
                (t.memo_normal, t.memo_selection)
            }
        });

        let visible_lines = usize::from(bounds.height);

        // Own the whole visible area before drawing text (#73).
        canvas.fill(draw_area, ' ', style);

        // Draw the visible slice of each line. `visible_text` clamps the
        // horizontal offset to a grapheme boundary, so a scrollbar offset can
        // never slice a wide character in half.
        let max_visible = self.text.len().saturating_sub(self.scroll.0);
        for i in 0..visible_lines.min(max_visible) {
            let line_idx = self.scroll.0 + i;
            let row = bounds.y + u16::try_from(i).unwrap_or(0);
            if row < clip.y || row >= clip.y + clip.height {
                continue;
            }
            let visible = self.visible_text(line_idx);
            if !visible.is_empty() {
                canvas.draw_text(bounds.x, row, visible, style, clip);
            }
        }

        // Selection is a patch over the drawn cells: only the background is
        // replaced, so syntax foreground colours and bold survive underneath.
        for (line, start, end) in self.selection_ranges() {
            if line < self.scroll.0 || line >= self.scroll.0 + visible_lines {
                continue;
            }
            let row = bounds.y + u16::try_from(line - self.scroll.0).unwrap_or(0);
            if row < clip.y || row >= clip.y + clip.height {
                continue;
            }
            let scroll_col = self.display_column(line, self.scroll.1);
            let start_col = self.display_column(line, start).saturating_sub(scroll_col);
            let end_col = self.display_column(line, end).saturating_sub(scroll_col);
            if end_col <= start_col {
                continue;
            }
            let x = bounds
                .x
                .saturating_add(u16::try_from(start_col).unwrap_or(0));
            let width = u16::try_from(end_col - start_col).unwrap_or(u16::MAX);
            let rect = Rect::new(x, row, width, 1).intersection(draw_area);
            if !rect.is_empty() {
                canvas.set_style(rect, selection_style);
            }
        }

        // Highlight one cell just past the text for each selected line break.
        for line in self.selection_line_breaks() {
            if line < self.scroll.0 || line >= self.scroll.0 + visible_lines {
                continue;
            }
            let row = bounds.y + u16::try_from(line - self.scroll.0).unwrap_or(0);
            if row < clip.y || row >= clip.y + clip.height {
                continue;
            }
            let line_len = self.text.get(line).map_or(0, String::len);
            let scroll_col = self.display_column(line, self.scroll.1);
            let end_total = self.display_column(line, line_len);
            if end_total < scroll_col {
                continue;
            }
            let end_col = end_total - scroll_col;
            let x = bounds.x.saturating_add(u16::try_from(end_col).unwrap_or(0));
            let rect = Rect::new(x, row, 1, 1).intersection(draw_area);
            if !rect.is_empty() {
                canvas.set_style(rect, selection_style);
            }
        }
    }

    fn handle_event(&mut self, event: &mut Event) {
        if event.is_cleared() {
            return;
        }
        let handled = match event.kind.clone() {
            EventKind::Key(key) => self.handle_key(key),
            EventKind::Mouse(mouse) => self.handle_mouse(mouse),
            _ => false,
        };
        if handled {
            event.clear();
        }
    }

    fn can_focus(&self) -> bool {
        true
    }

    fn cursor_position(&self) -> Option<Position> {
        if self.state() & SF_FOCUSED == 0 {
            return None;
        }
        let bounds = self.base.bounds();
        let rel_line = self.cursor.0.saturating_sub(self.scroll.0);
        let rel_col = self
            .display_column(self.cursor.0, self.cursor.1)
            .saturating_sub(self.display_column(self.cursor.0, self.scroll.1));
        #[allow(clippy::cast_possible_truncation)]
        let x = bounds.x.saturating_add(rel_col as u16);
        #[allow(clippy::cast_possible_truncation)]
        let y = bounds.y.saturating_add(rel_line as u16);
        // Clamp to visible area
        let x = x.min(bounds.x + bounds.width.saturating_sub(1));
        let y = y.min(bounds.y + bounds.height.saturating_sub(1));
        Some(Position::new(x, y))
    }

    fn cursor_shape(&self) -> Option<CursorShape> {
        Some(if self.overwrite {
            CursorShape::Block
        } else {
            CursorShape::Bar
        })
    }

    fn content_size_hint(&self) -> Option<(u16, u16)> {
        #[allow(clippy::cast_possible_truncation)]
        Some((
            self.max_line_width().max(1) as u16,
            self.text.len().max(1) as u16,
        ))
    }

    #[allow(clippy::cast_sign_loss)]
    fn scroll_to(&mut self, x: i32, y: i32) -> bool {
        // Window-scrollbars call this; we store the offset.
        // x = horizontal scroll, y = vertical scroll.
        self.scroll.1 = x.max(0) as usize;
        self.scroll.0 = y.max(0) as usize;
        self.base.mark_dirty();
        true
    }

    fn scroll_position(&self) -> (i32, i32) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        (self.scroll.1 as i32, self.scroll.0 as i32)
    }

    fn is_self_scrolling(&self) -> bool {
        true
    }

    fn state(&self) -> u16 {
        self.base.state()
    }

    fn set_state(&mut self, state: u16) {
        self.base.set_state(state);
    }

    fn options(&self) -> u16 {
        self.base.options()
    }

    fn grow_mode(&self) -> GrowMode {
        self.base.grow_mode()
    }

    fn set_grow_mode(&mut self, mode: GrowMode) {
        self.base.set_grow_mode(mode);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Memo {
    /// Handles a key press. Returns whether the memo consumed it.
    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> bool {
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        match key.code {
            KeyCode::Char('a' | 'A') if ctrl => {
                self.select_all();
                self.scroll_to_cursor();
            }
            KeyCode::Char('c' | 'C') | KeyCode::Insert if ctrl => {
                self.copy_selection();
            }
            KeyCode::Char('x' | 'X') if ctrl => {
                self.cut_selection();
                self.scroll_to_cursor();
            }
            KeyCode::Char('v' | 'V') if ctrl => {
                self.paste_clipboard();
            }
            KeyCode::Insert if shift => {
                self.paste_clipboard();
            }
            KeyCode::Insert if !ctrl && !shift => {
                self.toggle_overwrite();
                self.base.mark_dirty();
            }
            KeyCode::Delete if shift => {
                self.cut_selection();
                self.scroll_to_cursor();
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                self.delete_selection();
                self.insert_char(c);
                self.scroll_to_cursor();
            }
            KeyCode::Enter => {
                self.delete_selection();
                self.insert_char('\n');
                self.scroll_to_cursor();
            }
            KeyCode::Backspace => {
                if !self.delete_selection() {
                    self.delete_before_cursor();
                }
                self.scroll_to_cursor();
            }
            KeyCode::Delete => {
                if !self.delete_selection() {
                    self.delete_at_cursor();
                }
                self.scroll_to_cursor();
            }
            KeyCode::Up => {
                self.prepare_move(shift);
                self.cursor_up();
                self.scroll_to_cursor();
            }
            KeyCode::Down => {
                self.prepare_move(shift);
                self.cursor_down();
                self.scroll_to_cursor();
            }
            KeyCode::Left => self.move_horizontal(shift, true),
            KeyCode::Right => self.move_horizontal(shift, false),
            KeyCode::Home => {
                self.prepare_move(shift);
                self.cursor_home();
                self.scroll_to_cursor();
            }
            KeyCode::End => {
                self.prepare_move(shift);
                self.cursor_end();
                self.scroll_to_cursor();
            }
            KeyCode::PageUp => {
                self.prepare_move(shift);
                self.page_up();
            }
            KeyCode::PageDown => {
                self.prepare_move(shift);
                self.page_down();
            }
            _ => return false,
        }
        true
    }

    /// Moves the caret horizontally, collapsing an active selection first
    /// unless the move extends it.
    fn move_horizontal(&mut self, shift: bool, left: bool) {
        if shift {
            self.begin_extend();
            if left {
                self.cursor_left();
            } else {
                self.cursor_right();
            }
        } else if let Some((start, end)) = self.selection() {
            self.cursor = if left { start } else { end };
            self.anchor = None;
            self.base.mark_dirty();
        } else if left {
            self.cursor_left();
        } else {
            self.cursor_right();
        }
        self.scroll_to_cursor();
    }

    /// Clears or keeps the anchor depending on whether the move extends.
    fn prepare_move(&mut self, extend: bool) {
        if extend {
            self.begin_extend();
        } else {
            self.clear_selection();
        }
    }

    /// Handles a mouse event. Returns whether the memo consumed it.
    fn handle_mouse(&mut self, mouse: MouseEvent) -> bool {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if !self.is_inside(mouse.column, mouse.row) {
                    return false;
                }
                self.handle_mouse_down(mouse);
                true
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if !(self.selecting || self.state() & SF_DRAGGING != 0) {
                    return false;
                }
                self.handle_mouse_drag(mouse);
                true
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if !self.selecting {
                    return false;
                }
                self.selecting = false;
                let state = self.state() & !SF_DRAGGING;
                self.base.set_state(state);
                if !self.has_selection() {
                    self.anchor = None;
                }
                true
            }
            _ => false,
        }
    }

    fn handle_mouse_down(&mut self, mouse: MouseEvent) {
        let Some((line, byte)) = self.position_from_mouse(mouse.column, mouse.row, false) else {
            return;
        };
        let shift = mouse.modifiers.contains(KeyModifiers::SHIFT);
        let now = Instant::now();
        let count = match self.last_click {
            Some(record)
                if now.duration_since(record.at) <= MULTI_CLICK_INTERVAL
                    && record.line == line
                    && record.byte == byte =>
            {
                (record.count + 1).min(3)
            }
            _ => 1,
        };
        self.last_click = Some(ClickRecord {
            at: now,
            line,
            byte,
            count,
        });

        if shift {
            self.begin_extend();
            self.cursor = (line, byte);
        } else {
            match count {
                2 => self.select_word_at(line, byte),
                3 => self.select_line_at(line),
                _ => {
                    self.cursor = (line, byte);
                    self.anchor = Some((line, byte));
                }
            }
        }

        self.selecting = true;
        let state = self.state() | SF_DRAGGING;
        self.base.set_state(state);
        self.base.mark_dirty();
    }

    fn handle_mouse_drag(&mut self, mouse: MouseEvent) {
        let Some((line, byte)) = self.position_from_mouse(mouse.column, mouse.row, true) else {
            return;
        };
        if self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        self.cursor = (line, byte);
        self.scroll_to_cursor();
        self.base.mark_dirty();
    }

    /// Maps a screen cell to a `(line, byte)` text position.
    ///
    /// `allow_outside` enables edge auto-scroll: a drag above or below the
    /// widget scrolls one line per event and keeps the selection at the edge.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap
    )]
    fn position_from_mouse(
        &mut self,
        column: u16,
        row: u16,
        allow_outside: bool,
    ) -> Option<(usize, usize)> {
        let bounds = self.base.bounds();
        if bounds.width == 0 || bounds.height == 0 {
            return None;
        }
        let inside = column >= bounds.x
            && column < bounds.x + bounds.width
            && row >= bounds.y
            && row < bounds.y + bounds.height;
        if !inside && !allow_outside {
            return None;
        }

        let visible = self.visible_lines();
        let rel_row = i32::from(row) - i32::from(bounds.y);
        let mut line = self.scroll.0 as i32 + rel_row;
        if rel_row < 0 {
            self.scroll.0 = self.scroll.0.saturating_sub(1);
            line = self.scroll.0 as i32;
        } else if rel_row >= visible as i32 {
            let max_scroll = self.text.len().saturating_sub(visible);
            if self.scroll.0 < max_scroll {
                self.scroll.0 += 1;
            }
            line = self.scroll.0.saturating_add(visible.saturating_sub(1)) as i32;
        }

        let last_line = self.text.len().saturating_sub(1);
        let line = line.clamp(0, last_line as i32) as usize;
        let rel_col = i32::from(column) - i32::from(bounds.x);
        let base_col = self.display_column(line, self.scroll.1);
        let target = (base_col as i32 + rel_col).max(0) as usize;
        let byte = self.byte_at_display_column(line, target);
        Some((line, byte))
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Buffer;
    use crate::view::SF_VISIBLE;
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent};

    #[test]
    fn test_memo_new() {
        let memo = Memo::new(Rect::new(10, 5, 30, 10));

        assert_eq!(memo.bounds(), Rect::new(10, 5, 30, 10));
        assert_eq!(memo.text(), "");
        assert_eq!(memo.cursor(), (0, 0));
        assert_eq!(memo.scroll(), (0, 0));
        assert!(memo.can_focus());
        assert_ne!(memo.options() & OF_SELECTABLE, 0);
    }

    #[test]
    fn test_memo_with_text() {
        let memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello\nWorld");

        assert_eq!(memo.text(), "Hello\nWorld");
        assert_eq!(memo.line_count(), 2);
        assert_eq!(memo.lines()[0], "Hello");
        assert_eq!(memo.lines()[1], "World");
    }

    #[test]
    fn test_memo_with_text_empty() {
        let memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("");
        assert_eq!(memo.text(), "");
        assert_eq!(memo.line_count(), 1); // Always at least one line
    }

    #[test]
    fn test_memo_insert_char() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Heo");
        memo.cursor = (0, 2);

        memo.insert_char('l');
        assert_eq!(memo.text(), "Helo");
        assert_eq!(memo.cursor, (0, 3));
    }

    #[test]
    fn test_memo_insert_newline() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("HelloWorld");
        memo.cursor = (0, 5);

        memo.insert_char('\n');
        assert_eq!(memo.text(), "Hello\nWorld");
        assert_eq!(memo.cursor, (1, 0));
        assert_eq!(memo.line_count(), 2);
    }

    #[test]
    fn test_memo_backspace() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello");
        memo.cursor = (0, 5);

        memo.delete_before_cursor();
        assert_eq!(memo.text(), "Hell");
        assert_eq!(memo.cursor, (0, 4));
    }

    #[test]
    fn test_memo_backspace_joins_lines() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello\nWorld");
        memo.cursor = (1, 0);

        memo.delete_before_cursor();
        assert_eq!(memo.text(), "HelloWorld");
        assert_eq!(memo.cursor, (0, 5));
        assert_eq!(memo.line_count(), 1);
    }

    #[test]
    fn test_memo_delete() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello");
        memo.cursor = (0, 0);

        memo.delete_at_cursor();
        assert_eq!(memo.text(), "ello");
        assert_eq!(memo.cursor, (0, 0));
    }

    #[test]
    fn test_memo_delete_joins_lines() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello\nWorld");
        memo.cursor = (0, 5);

        memo.delete_at_cursor();
        assert_eq!(memo.text(), "HelloWorld");
        assert_eq!(memo.cursor, (0, 5));
        assert_eq!(memo.line_count(), 1);
    }

    #[test]
    fn test_memo_cursor_up_down() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Line 1\nLine 2\nLine 3");
        memo.cursor = (1, 3);

        memo.cursor_up();
        assert_eq!(memo.cursor, (0, 3));

        memo.cursor_down();
        assert_eq!(memo.cursor, (1, 3));

        memo.cursor_down();
        assert_eq!(memo.cursor, (2, 3));

        memo.cursor_down(); // At end, stays
        assert_eq!(memo.cursor, (2, 3));
    }

    #[test]
    fn test_memo_cursor_left_right() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello");
        memo.cursor = (0, 2);

        memo.cursor_left();
        assert_eq!(memo.cursor, (0, 1));

        memo.cursor_right();
        assert_eq!(memo.cursor, (0, 2));
    }

    #[test]
    fn test_memo_cursor_left_wraps_to_prev_line() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello\nWorld");
        memo.cursor = (1, 0);

        memo.cursor_left();
        assert_eq!(memo.cursor, (0, 5)); // End of "Hello"
    }

    #[test]
    fn test_memo_cursor_right_wraps_to_next_line() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello\nWorld");
        memo.cursor = (0, 5);

        memo.cursor_right();
        assert_eq!(memo.cursor, (1, 0)); // Start of "World"
    }

    #[test]
    fn test_memo_home_end() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello World");
        memo.cursor = (0, 5);

        memo.cursor_home();
        assert_eq!(memo.cursor, (0, 0));

        memo.cursor_end();
        assert_eq!(memo.cursor, (0, 11));
    }

    #[test]
    fn test_memo_page_up_down() {
        // Use a small visible area to test page keys
        let mut memo =
            Memo::new(Rect::new(0, 0, 30, 3)).with_text("Line1\nLine2\nLine3\nLine4\nLine5");
        memo.cursor = (4, 0);
        memo.scroll_to_cursor();

        memo.page_up();
        // Should move up by visible_lines - 1 = 2
        assert_eq!(memo.cursor.0, 2);

        memo.page_down();
        assert_eq!(memo.cursor.0, 4);
    }

    #[test]
    fn test_memo_cursor_clamped_to_line_length() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hi\nLonger Line");
        memo.cursor = (0, 5); // Beyond line length

        memo.clamp_cursor_col();
        assert_eq!(memo.cursor.1, 2); // "Hi".len() = 2
    }

    #[test]
    fn test_memo_scroll_to_cursor() {
        let mut memo =
            Memo::new(Rect::new(0, 0, 10, 3)).with_text("Line1\nLine2\nLine3\nLine4\nLine5");

        // Move cursor past visible area
        memo.cursor = (4, 0);
        memo.scroll_to_cursor();

        // Scroll should adjust so cursor is visible
        assert!(memo.cursor.0 >= memo.scroll.0);
        assert!(memo.cursor.0 < memo.scroll.0 + 3);
    }

    #[test]
    fn test_memo_content_size_hint() {
        let memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello\nWorld\nFoo");

        let (w, h) = memo.content_size_hint().unwrap();
        assert_eq!(h, 3); // 3 lines
        assert_eq!(w, 5); // max line width is 5 ("Hello" / "World")
    }

    #[test]
    fn test_memo_scroll_position() {
        let mut memo =
            Memo::new(Rect::new(0, 0, 10, 3)).with_text("Line1\nLine2\nLine3\nLine4\nLine5");
        memo.scroll = (2, 3);

        let (x, y) = memo.scroll_position();
        assert_eq!(x, 3);
        assert_eq!(y, 2);
    }

    #[test]
    fn test_memo_scroll_to() {
        let mut memo =
            Memo::new(Rect::new(0, 0, 10, 3)).with_text("Line1\nLine2\nLine3\nLine4\nLine5");

        let result = memo.scroll_to(2, 1);
        assert!(result);
        assert_eq!(memo.scroll.1, 2);
        assert_eq!(memo.scroll.0, 1);
    }

    #[test]
    fn test_memo_key_event_insert() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10));

        let key = crossterm::event::KeyEvent::new(KeyCode::Char('a'), KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(memo.text(), "a");
    }

    #[test]
    fn test_memo_key_event_enter() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello");

        memo.cursor = (0, 5);

        let key = crossterm::event::KeyEvent::new(KeyCode::Enter, KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(memo.text(), "Hello\n");
        assert_eq!(memo.cursor, (1, 0));
    }

    #[test]
    fn test_memo_key_event_backspace() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hi");
        memo.cursor = (0, 2);

        let key = crossterm::event::KeyEvent::new(KeyCode::Backspace, KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "H");
        assert_eq!(memo.cursor, (0, 1));
    }

    #[test]
    fn test_memo_key_event_delete() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hi");
        memo.cursor = (0, 0);

        let key = crossterm::event::KeyEvent::new(KeyCode::Delete, KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "i");
        assert_eq!(memo.cursor, (0, 0));
    }

    #[test]
    fn test_memo_key_event_navigation() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello\nWorld");
        memo.cursor = (1, 3);

        // Up
        let key = crossterm::event::KeyEvent::new(KeyCode::Up, KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);
        assert!(event.is_cleared());
        assert_eq!(memo.cursor, (0, 3));

        // Down
        let key = crossterm::event::KeyEvent::new(KeyCode::Down, KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);
        assert_eq!(memo.cursor, (1, 3));

        // Left
        let key = crossterm::event::KeyEvent::new(KeyCode::Left, KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);
        assert_eq!(memo.cursor, (1, 2));

        // Right
        let key = crossterm::event::KeyEvent::new(KeyCode::Right, KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);
        assert_eq!(memo.cursor, (1, 3));
    }

    #[test]
    fn test_memo_mouse_click_places_cursor() {
        let mut memo = Memo::new(Rect::new(10, 5, 30, 10)).with_text("Hello\nWorld");

        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 13, // 10 + 3
            row: 6,     // 5 + 1 (second line)
            modifiers: KeyModifiers::empty(),
        };
        let mut event = Event::mouse(mouse);
        memo.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(memo.cursor, (1, 3)); // Line 1, col 3
    }

    #[test]
    fn test_memo_cleared_event_not_processed() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10));

        let mut event = Event::default();
        event.clear();

        memo.handle_event(&mut event);
        // Should not panic
    }

    #[test]
    fn test_memo_state() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10));

        assert_ne!(memo.state() & SF_VISIBLE, 0);
        assert_eq!(memo.state() & SF_FOCUSED, 0);

        memo.set_state(memo.state() | SF_FOCUSED);
        assert_ne!(memo.state() & SF_FOCUSED, 0);
    }

    #[test]
    fn test_memo_cursor_position_none_when_not_focused() {
        let memo = Memo::new(Rect::new(10, 5, 30, 10)).with_text("Hello");
        assert_eq!(memo.cursor_position(), None);
    }

    #[test]
    fn test_memo_cursor_position_when_focused() {
        let mut memo = Memo::new(Rect::new(10, 5, 30, 10)).with_text("Hello");
        memo.set_state(memo.state() | SF_FOCUSED);
        memo.cursor = (0, 3);

        let pos = memo.cursor_position();
        assert_eq!(pos, Some(Position::new(13, 5))); // 10 + 3
    }

    #[test]
    fn test_memo_insert_toggles_overwrite() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10));
        assert!(!memo.overwrite());

        let mut event = key_event(KeyCode::Insert, KeyModifiers::NONE);
        memo.handle_event(&mut event);
        assert!(memo.overwrite());
        assert!(event.is_cleared());

        let mut event = key_event(KeyCode::Insert, KeyModifiers::NONE);
        memo.handle_event(&mut event);
        assert!(!memo.overwrite());
    }

    #[test]
    fn test_memo_overwrite_replaces_char_under_cursor() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("abc");
        memo.set_overwrite(true);
        memo.cursor = (0, 0);

        let mut event = key_event(KeyCode::Char('X'), KeyModifiers::NONE);
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "Xbc");
        assert_eq!(memo.cursor(), (0, 1));
    }

    #[test]
    fn test_memo_overwrite_replaces_wide_grapheme() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("a界c");
        memo.set_overwrite(true);
        memo.cursor = (0, 1);

        memo.insert_char('X');

        assert_eq!(memo.text(), "aXc");
        assert_eq!(memo.cursor(), (0, 2));
    }

    #[test]
    fn test_memo_overwrite_replaces_combining_grapheme() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("e\u{301}x");
        memo.set_overwrite(true);
        memo.cursor = (0, 0);

        memo.insert_char('a');

        assert_eq!(memo.text(), "ax");
        assert_eq!(memo.cursor(), (0, 1));
    }

    #[test]
    fn test_memo_overwrite_at_end_appends() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("abc");
        memo.set_overwrite(true);
        memo.cursor = (0, 3);

        let mut event = key_event(KeyCode::Char('X'), KeyModifiers::NONE);
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "abcX");
        assert_eq!(memo.cursor(), (0, 4));
    }

    #[test]
    fn test_memo_overwrite_newline_still_splits() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("abc");
        memo.set_overwrite(true);
        memo.cursor = (0, 1);

        let mut event = key_event(KeyCode::Enter, KeyModifiers::NONE);
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "a\nbc");
        assert_eq!(memo.cursor(), (1, 0));
    }

    #[test]
    fn test_memo_cursor_shape_insert_and_overwrite() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10));
        assert_eq!(memo.cursor_shape(), Some(CursorShape::Bar));

        memo.set_overwrite(true);
        assert_eq!(memo.cursor_shape(), Some(CursorShape::Block));
    }

    #[test]
    fn test_memo_draw() {
        let memo = Memo::new(Rect::new(0, 0, 20, 5)).with_text("Test Content");
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 10));
        memo.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 30, 10),
        );

        let content = buf.content();
        let has_test = content
            .iter()
            .any(|cell| cell.symbol().contains('T') || cell.symbol().contains('C'));
        assert!(has_test, "Memo should draw its content");
    }

    #[test]
    fn test_memo_draw_empty() {
        let memo = Memo::new(Rect::new(0, 0, 20, 5));
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 5));
        memo.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 20, 5),
        );
        // Should not panic
    }

    #[test]
    fn test_memo_bounds() {
        let mut memo = Memo::new(Rect::new(5, 3, 20, 8));
        assert_eq!(memo.bounds(), Rect::new(5, 3, 20, 8));

        memo.set_bounds(Rect::new(10, 10, 30, 12));
        assert_eq!(memo.bounds(), Rect::new(10, 10, 30, 12));
    }

    #[test]
    fn test_memo_ignores_non_text_input() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10));

        let key = crossterm::event::KeyEvent::new(KeyCode::F(1), KeyModifiers::empty());
        let mut event = Event::key(key);
        memo.handle_event(&mut event);

        assert!(!event.is_cleared());
        assert_eq!(memo.text(), "");
    }

    #[test]
    fn test_memo_multi_line_insert() {
        let mut memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("abcdef");
        memo.cursor = (0, 3);

        memo.insert_char('\n');
        assert_eq!(memo.text(), "abc\ndef");
        assert_eq!(memo.line_count(), 2);
        assert_eq!(memo.cursor, (1, 0));

        memo.insert_char('X');
        assert_eq!(memo.text(), "abc\nXdef");
        assert_eq!(memo.cursor, (1, 1));
    }

    #[test]
    fn test_memo_max_line_width() {
        let memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("a\nbb\nccc");
        assert_eq!(memo.max_line_width(), 3);
    }

    // ------------------------------------------------------------------
    // Selection: pure logic
    // ------------------------------------------------------------------

    fn key_event(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::key(crossterm::event::KeyEvent::new(code, modifiers))
    }

    fn mouse_event(kind: MouseEventKind, column: u16, row: u16) -> Event {
        Event::mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::empty(),
        })
    }

    fn shift_mouse_event(kind: MouseEventKind, column: u16, row: u16) -> Event {
        Event::mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::SHIFT,
        })
    }

    #[test]
    fn test_memo_selection_normalizes_backwards_drag() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello World");
        memo.anchor = Some((0, 6));
        memo.cursor = (0, 1);

        assert_eq!(memo.selection(), Some(((0, 1), (0, 6))));
        assert_eq!(memo.selection_text().as_deref(), Some("ello "));
    }

    #[test]
    fn test_memo_selection_text_multi_line() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("alpha\nbeta\ngamma");
        memo.anchor = Some((0, 2));
        memo.cursor = (2, 3);

        assert_eq!(memo.selection_text().as_deref(), Some("pha\nbeta\ngam"));
        assert_eq!(
            memo.selection_ranges(),
            vec![(0, 2, 5), (1, 0, 4), (2, 0, 3)]
        );
    }

    #[test]
    fn test_memo_select_word_only_word_chars() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("foo bar_baz qux");
        memo.select_word_at(0, 5);

        assert_eq!(memo.selection_text().as_deref(), Some("bar_baz"));
    }

    #[test]
    fn test_memo_select_word_does_not_split_grapheme() {
        let text = "a\u{1F44D}\u{1F3FD}b";
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text(text);
        memo.select_word_at(0, 1);

        assert_eq!(memo.selection_text().as_deref(), Some("\u{1F44D}\u{1F3FD}"));
        assert_eq!(memo.selection(), Some(((0, 1), (0, 9))));
    }

    #[test]
    fn test_memo_select_line() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("alpha\nbeta");
        memo.select_line_at(1);

        assert_eq!(memo.selection_text().as_deref(), Some("beta"));
        assert_eq!(memo.selection(), Some(((1, 0), (1, 4))));
    }

    #[test]
    fn test_memo_select_all() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("alpha\nbeta\ngamma");
        memo.select_all();

        assert_eq!(memo.selection_text().as_deref(), Some("alpha\nbeta\ngamma"));
        assert_eq!(memo.cursor(), (2, 5));
    }

    #[test]
    fn test_memo_typing_replaces_selection() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello World");
        memo.anchor = Some((0, 0));
        memo.cursor = (0, 5);

        let mut event = key_event(KeyCode::Char('X'), KeyModifiers::empty());
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "X World");
        assert_eq!(memo.cursor(), (0, 1));
        assert!(!memo.has_selection());
    }

    #[test]
    fn test_memo_backspace_deletes_selection() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello World");
        memo.anchor = Some((0, 0));
        memo.cursor = (0, 6);

        let mut event = key_event(KeyCode::Backspace, KeyModifiers::empty());
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "World");
    }

    #[test]
    fn test_memo_delete_multiline_selection() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("alpha\nbeta\ngamma");
        memo.anchor = Some((0, 2));
        memo.cursor = (2, 3);

        let mut event = key_event(KeyCode::Delete, KeyModifiers::empty());
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "alma");
        assert_eq!(memo.cursor(), (0, 2));
    }

    #[test]
    fn test_memo_shift_arrows_extend_then_plain_clears() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello");
        memo.cursor = (0, 0);

        let mut event = key_event(KeyCode::Right, KeyModifiers::SHIFT);
        memo.handle_event(&mut event);
        assert_eq!(memo.selection_text().as_deref(), Some("H"));

        let mut event = key_event(KeyCode::Right, KeyModifiers::SHIFT);
        memo.handle_event(&mut event);
        assert_eq!(memo.selection_text().as_deref(), Some("He"));

        let mut event = key_event(KeyCode::Right, KeyModifiers::empty());
        memo.handle_event(&mut event);
        assert!(!memo.has_selection());
        assert_eq!(memo.cursor(), (0, 2));

        let mut event = key_event(KeyCode::Right, KeyModifiers::empty());
        memo.handle_event(&mut event);
        assert_eq!(memo.cursor(), (0, 3));
    }

    #[test]
    fn test_memo_shift_home_and_end() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello");
        memo.cursor = (0, 5);

        let mut event = key_event(KeyCode::Home, KeyModifiers::SHIFT);
        memo.handle_event(&mut event);
        assert_eq!(memo.selection_text().as_deref(), Some("Hello"));

        let mut event = key_event(KeyCode::End, KeyModifiers::SHIFT);
        memo.handle_event(&mut event);
        assert!(!memo.has_selection());
        assert_eq!(memo.cursor(), (0, 5));
    }

    #[test]
    fn test_memo_shift_page_down_extends() {
        let mut memo = Memo::new(Rect::new(0, 0, 20, 4)).with_text("l0\nl1\nl2\nl3\nl4\nl5");
        memo.cursor = (0, 0);

        let mut event = key_event(KeyCode::PageDown, KeyModifiers::SHIFT);
        memo.handle_event(&mut event);

        assert_eq!(memo.cursor().0, 3);
        assert!(memo.has_selection());
        assert_eq!(memo.selection().unwrap().0, (0, 0));
    }

    #[test]
    fn test_memo_ctrl_a_selects_all() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello");
        memo.cursor = (0, 2);

        let mut event = key_event(KeyCode::Char('a'), KeyModifiers::CONTROL);
        memo.handle_event(&mut event);

        assert_eq!(memo.selection_text().as_deref(), Some("Hello"));
    }

    #[test]
    fn test_memo_cursor_moves_by_grapheme() {
        let text = "a\u{1F44D}\u{1F3FD}b";
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text(text);
        memo.cursor = (0, text.len());

        memo.cursor_left();
        assert_eq!(memo.cursor(), (0, 9)); // before 'b'
        memo.cursor_left();
        assert_eq!(memo.cursor(), (0, 1)); // before the emoji grapheme
        memo.cursor_right();
        assert_eq!(memo.cursor(), (0, 9)); // skips the whole grapheme
    }

    // ------------------------------------------------------------------
    // Clipboard
    // ------------------------------------------------------------------

    #[test]
    fn test_memo_copy_then_paste() {
        clipboard::clear();
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello World");
        memo.anchor = Some((0, 0));
        memo.cursor = (0, 5);

        let mut event = key_event(KeyCode::Char('c'), KeyModifiers::CONTROL);
        memo.handle_event(&mut event);
        assert_eq!(clipboard::paste().as_deref(), Some("Hello"));

        memo.anchor = None;
        memo.cursor = (0, 11);
        let mut event = key_event(KeyCode::Char('v'), KeyModifiers::CONTROL);
        memo.handle_event(&mut event);
        assert_eq!(memo.text(), "Hello WorldHello");
        clipboard::clear();
    }

    #[test]
    fn test_memo_cut_removes_and_copies() {
        clipboard::clear();
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello World");
        memo.anchor = Some((0, 0));
        memo.cursor = (0, 5);

        let mut event = key_event(KeyCode::Char('x'), KeyModifiers::CONTROL);
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), " World");
        assert_eq!(clipboard::paste().as_deref(), Some("Hello"));
        clipboard::clear();
    }

    #[test]
    fn test_memo_paste_multiline_splits_lines() {
        clipboard::clear();
        clipboard::copy("a\nb");
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("XY");
        memo.cursor = (0, 1);

        let mut event = key_event(KeyCode::Insert, KeyModifiers::SHIFT);
        memo.handle_event(&mut event);

        assert_eq!(memo.text(), "Xa\nbY");
        assert_eq!(memo.cursor(), (1, 1));
        clipboard::clear();
    }

    #[test]
    fn test_memo_turbo_keys_copy_cut_paste() {
        clipboard::clear();
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello");
        memo.anchor = Some((0, 0));
        memo.cursor = (0, 2);

        let mut event = key_event(KeyCode::Insert, KeyModifiers::CONTROL);
        memo.handle_event(&mut event);
        assert_eq!(clipboard::paste().as_deref(), Some("He"));

        let mut event = key_event(KeyCode::Delete, KeyModifiers::SHIFT);
        memo.handle_event(&mut event);
        assert_eq!(memo.text(), "llo");

        memo.cursor = (0, 3);
        let mut event = key_event(KeyCode::Insert, KeyModifiers::SHIFT);
        memo.handle_event(&mut event);
        assert_eq!(memo.text(), "lloHe");
        clipboard::clear();
    }

    // ------------------------------------------------------------------
    // Mouse sequences
    // ------------------------------------------------------------------

    #[test]
    fn test_memo_mouse_drag_selects() {
        let mut memo = Memo::new(Rect::new(0, 0, 20, 4)).with_text("abcdef\nghijkl\nmnopqr");

        let mut down = mouse_event(MouseEventKind::Down(MouseButton::Left), 2, 0);
        memo.handle_event(&mut down);
        let mut drag = mouse_event(MouseEventKind::Drag(MouseButton::Left), 3, 1);
        memo.handle_event(&mut drag);

        assert_eq!(memo.selection_text().as_deref(), Some("cdef\nghi"));

        let mut up = mouse_event(MouseEventKind::Up(MouseButton::Left), 3, 1);
        memo.handle_event(&mut up);
        assert!(memo.has_selection());
    }

    #[test]
    fn test_memo_double_click_selects_word() {
        let mut memo = Memo::new(Rect::new(0, 0, 20, 4)).with_text("foo bar baz");

        for _ in 0..2 {
            let mut down = mouse_event(MouseEventKind::Down(MouseButton::Left), 4, 0);
            memo.handle_event(&mut down);
        }

        assert_eq!(memo.selection_text().as_deref(), Some("bar"));
    }

    #[test]
    fn test_memo_triple_click_selects_line() {
        let mut memo = Memo::new(Rect::new(0, 0, 20, 4)).with_text("foo bar\nbaz");

        for _ in 0..3 {
            let mut down = mouse_event(MouseEventKind::Down(MouseButton::Left), 1, 0);
            memo.handle_event(&mut down);
        }

        assert_eq!(memo.selection_text().as_deref(), Some("foo bar"));
    }

    #[test]
    fn test_memo_shift_click_extends() {
        let mut memo = Memo::new(Rect::new(0, 0, 20, 4)).with_text("Hello World");

        let mut down = mouse_event(MouseEventKind::Down(MouseButton::Left), 1, 0);
        memo.handle_event(&mut down);
        let mut shift = shift_mouse_event(MouseEventKind::Down(MouseButton::Left), 5, 0);
        memo.handle_event(&mut shift);

        assert_eq!(memo.selection_text().as_deref(), Some("ello"));
    }

    #[test]
    fn test_memo_drag_above_top_auto_scrolls() {
        let mut memo = Memo::new(Rect::new(0, 5, 10, 3)).with_text("l0\nl1\nl2\nl3\nl4");
        memo.scroll.0 = 2;

        let mut down = mouse_event(MouseEventKind::Down(MouseButton::Left), 0, 5);
        memo.handle_event(&mut down);
        let mut drag = mouse_event(MouseEventKind::Drag(MouseButton::Left), 0, 4);
        memo.handle_event(&mut drag);

        assert_eq!(memo.scroll().0, 1);
        assert_eq!(memo.cursor().0, 1);
    }

    #[test]
    fn test_memo_drag_below_bottom_auto_scrolls() {
        let mut memo = Memo::new(Rect::new(0, 5, 10, 3)).with_text("l0\nl1\nl2\nl3\nl4");
        memo.scroll.0 = 1;

        let mut down = mouse_event(MouseEventKind::Down(MouseButton::Left), 0, 5);
        memo.handle_event(&mut down);
        let mut drag = mouse_event(MouseEventKind::Drag(MouseButton::Left), 0, 8);
        memo.handle_event(&mut drag);

        assert_eq!(memo.scroll().0, 2);
        assert_eq!(memo.cursor().0, 4);
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    #[test]
    fn test_memo_draw_selection_band_patches_background() {
        let mut memo = Memo::new(Rect::new(0, 0, 20, 2)).with_text("Hello");
        memo.set_state(memo.state() | SF_FOCUSED);
        memo.anchor = Some((0, 1));
        memo.cursor = (0, 4);

        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 2));
        memo.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 20, 2),
        );

        assert_eq!(buf[(0, 0)].bg, crate::core::Color::Blue);
        assert_eq!(buf[(1, 0)].bg, crate::core::Color::Cyan);
        assert_eq!(buf[(3, 0)].bg, crate::core::Color::Cyan);
        assert_eq!(buf[(4, 0)].bg, crate::core::Color::Blue);
        assert!(buf[(1, 0)].modifier.contains(crate::core::Modifier::BOLD));
    }

    #[test]
    fn test_memo_cursor_position_counts_display_cells() {
        let text = "a\u{1F44D}\u{1F3FD}b";
        let mut memo = Memo::new(Rect::new(0, 0, 20, 2)).with_text(text);
        memo.set_state(memo.state() | SF_FOCUSED);
        memo.cursor = (0, 9); // before 'b'

        assert_eq!(memo.cursor_position(), Some(Position::new(3, 0)));
    }

    #[test]
    fn test_memo_plain_arrows_collapse_selection() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("Hello");
        memo.anchor = Some((0, 4));
        memo.cursor = (0, 1);

        let mut event = key_event(KeyCode::Left, KeyModifiers::empty());
        memo.handle_event(&mut event);
        assert_eq!(memo.cursor(), (0, 1));
        assert!(!memo.has_selection());

        memo.anchor = Some((0, 1));
        memo.cursor = (0, 4);
        let mut event = key_event(KeyCode::Right, KeyModifiers::empty());
        memo.handle_event(&mut event);
        assert_eq!(memo.cursor(), (0, 4));
        assert!(!memo.has_selection());
    }

    #[test]
    fn test_memo_selection_line_breaks() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("ab\ncd");
        memo.anchor = Some((0, 2));
        memo.cursor = (1, 0);
        assert_eq!(memo.selection_line_breaks(), vec![0]);

        memo.anchor = Some((0, 0));
        memo.cursor = (0, 2);
        assert!(memo.selection_line_breaks().is_empty());
    }

    #[test]
    fn test_memo_draw_selection_newline_band() {
        let mut memo = Memo::new(Rect::new(0, 0, 10, 2)).with_text("ab\ncd");
        memo.set_state(memo.state() | SF_FOCUSED);
        memo.anchor = Some((0, 2));
        memo.cursor = (1, 0);

        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 2));
        memo.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 10, 2),
        );

        assert_eq!(buf[(2, 0)].bg, crate::core::Color::Cyan);
        assert_eq!(buf[(0, 0)].bg, crate::core::Color::Blue);
    }

    #[test]
    fn test_memo_select_word_includes_combining_marks() {
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("cafe\u{301} x");
        memo.select_word_at(0, 0);
        assert_eq!(memo.selection_text().as_deref(), Some("cafe\u{301}"));
    }

    #[test]
    fn test_memo_paste_snaps_caret_to_grapheme_boundary() {
        clipboard::clear();
        clipboard::copy("\u{1F469}\u{200D}");
        let mut memo = Memo::new(Rect::new(0, 0, 40, 10)).with_text("\u{1F469}");
        memo.cursor = (0, 0);

        memo.paste_clipboard();
        assert_eq!(memo.text(), "\u{1F469}\u{200D}\u{1F469}");
        assert_eq!(memo.cursor(), (0, 11));

        let mut event = key_event(KeyCode::Backspace, KeyModifiers::empty());
        memo.handle_event(&mut event);
        assert_eq!(memo.text(), "");

        clipboard::clear();
    }

    #[test]
    fn test_memo_ctrl_a_scrolls_to_cursor() {
        let mut memo = Memo::new(Rect::new(0, 0, 10, 3)).with_text("l0\nl1\nl2\nl3\nl4\nl5");
        memo.cursor = (0, 0);
        memo.scroll = (0, 0);

        let mut event = key_event(KeyCode::Char('a'), KeyModifiers::CONTROL);
        memo.handle_event(&mut event);

        assert_eq!(memo.cursor(), (5, 2));
        assert!(memo.scroll().0 > 0);
        assert!(memo.scroll().0 + 3 > 5);
    }

    #[test]
    fn test_memo_cut_scrolls_caret_into_view() {
        clipboard::clear();
        let mut memo = Memo::new(Rect::new(0, 0, 10, 3)).with_text("l0\nl1\nl2\nl3\nl4\nl5");
        memo.anchor = Some((5, 0));
        memo.cursor = (5, 2);
        memo.scroll = (0, 0);

        let mut event = key_event(KeyCode::Char('x'), KeyModifiers::CONTROL);
        memo.handle_event(&mut event);

        assert_eq!(memo.cursor(), (5, 0));
        assert!(memo.scroll().0 > 0);
        clipboard::clear();
    }
}
