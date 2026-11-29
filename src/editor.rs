//! `Editor` — text editor combining `Memo` with file I/O, syntax highlighting,
//! and search/replace.
//!
//! The `Editor` wraps a [`Memo`] and adds:
//! - File loading and saving
//! - Syntax highlighting integration
//! - Search and replace functionality (basic)
//! - File path tracking
//!
//! # Example
//!
//! ```ignore
//! use four_turbo_tui::{Editor, Rect};
//!
//! let mut editor = Editor::new(Rect::new(1, 1, 38, 20))
//!     .with_file("src/lib.rs")
//!     .unwrap_or_else(|_| Editor::new(Rect::new(1, 1, 38, 20)));
//! ```

use std::path::{Path, PathBuf};

use crate::canvas::Canvas;
use crate::core::{Position, Rect};
use std::any::Any;

use crate::memo::Memo;
use crate::syntax::{PlainTextHighlighter, SyntaxHighlighter};
use crate::theme;
use crate::view::{Event, EventKind, GrowMode, View, ViewBase, ViewId, OF_SELECTABLE, SF_FOCUSED};
use crossterm::event::{KeyCode, KeyModifiers};
use unicode_width::UnicodeWidthStr;

/// Text editor combining `Memo` with file I/O and syntax highlighting.
///
/// The `Editor` delegates rendering and event handling to its internal
/// [`Memo`], but overrides `draw()` to apply syntax highlighting on top
/// of the memo content.
///
/// # Features
///
/// - **File I/O:** Load files with `with_file()` or `load()`, save with `save()`.
/// - **Syntax highlighting:** Set a highlighter via `set_highlighter()` (defaults
///   to `PlainTextHighlighter`). The `RustHighlighter` is built-in.
/// - **Search:** `search(query)` returns all match positions as `(line, col)`.
/// - **Replace:** `replace(query, replacement)` replaces all occurrences and
///   returns the count.
pub struct Editor {
    /// Embedded base providing `ViewId`, bounds, state, options.
    base: ViewBase,
    /// Internal memo widget for text editing.
    memo: Memo,
    /// Optional file path for load/save.
    path: Option<PathBuf>,
    /// Syntax highlighter.
    highlighter: Box<dyn SyntaxHighlighter>,
}

impl Editor {
    /// Create a new empty editor with the given bounds.
    ///
    /// The editor is selectable (can receive focus). No file is loaded.
    /// The default highlighter is `PlainTextHighlighter`.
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
            memo: Memo::new(bounds),
            path: None,
            highlighter: Box::new(PlainTextHighlighter),
        }
    }
    /// Create an editor that loads the given file.
    ///
    /// # Errors
    ///
    /// Returns `io::Error` if the file cannot be read.
    pub fn with_file(mut self, path: &str) -> std::io::Result<Self> {
        self.load_file(path)?;
        Ok(self)
    }

    /// Load a file from the given path.
    ///
    /// Replaces the current memo text with the file contents.
    /// Updates the file path.
    ///
    /// # Errors
    ///
    /// Returns `io::Error` if the file cannot be read.
    pub fn load(&mut self, path: &str) -> std::io::Result<()> {
        self.load_file(path)
    }

    /// Internal file loading implementation.
    fn load_file(&mut self, path: &str) -> std::io::Result<()> {
        let content = std::fs::read_to_string(path)?;
        self.path = Some(PathBuf::from(path));
        self.memo = Memo::new(self.base.bounds()).with_text(&content);
        Ok(())
    }

    /// Save the current content to the file path, if set.
    ///
    /// Returns `Ok(true)` if saved, `Err` if the file cannot be written,
    /// or `Ok(false)` if no file path is set.
    ///
    /// # Errors
    ///
    /// Returns `io::Error` if the file cannot be written.
    pub fn save(&self) -> std::io::Result<()> {
        if let Some(path) = &self.path {
            let content = self.memo.text();
            std::fs::write(path, &content)?;
        }
        Ok(())
    }

    /// Save the current content to a specific file path.
    ///
    /// Updates the internal file path and writes the content.
    ///
    /// # Errors
    ///
    /// Returns `io::Error` if the file cannot be written.
    pub fn save_as(&mut self, path: &str) -> std::io::Result<()> {
        let content = self.memo.text();
        std::fs::write(path, &content)?;
        self.path = Some(PathBuf::from(path));
        Ok(())
    }

    /// Get the current file path, if any.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Get the current text content.
    #[must_use]
    pub fn text(&self) -> String {
        self.memo.text()
    }

    /// Get a reference to the internal memo.
    #[must_use]
    pub fn memo(&self) -> &Memo {
        &self.memo
    }

    /// Get a mutable reference to the internal memo.
    pub fn memo_mut(&mut self) -> &mut Memo {
        &mut self.memo
    }

    /// Set the syntax highlighter.
    ///
    /// The highlighter is used during `draw()` to apply colors to tokens.
    /// Default is `PlainTextHighlighter`.
    ///
    /// # Example
    ///
    /// ```ignore
    /// use four_turbo_tui::syntax::RustHighlighter;
    ///
    /// editor.set_highlighter(Box::new(RustHighlighter));
    /// ```
    pub fn set_highlighter(&mut self, highlighter: Box<dyn SyntaxHighlighter>) {
        self.highlighter = highlighter;
    }

    /// Search for all occurrences of `query` in the text.
    ///
    /// Returns a vector of `(line_index, column_offset)` pairs.
    /// The column offset is a byte index into the line.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let matches = editor.search("TODO");
    /// for (line, col) in &matches {
    ///     println!("Found at line {line}, column {col}");
    /// }
    /// ```
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<(usize, usize)> {
        let mut matches = Vec::new();
        for (line_idx, line) in self.memo.lines().iter().enumerate() {
            for (col_idx, _) in line.match_indices(query) {
                matches.push((line_idx, col_idx));
            }
        }
        matches
    }

    /// Replace all occurrences of `query` with `replacement`.
    ///
    /// Returns the number of replacements made.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let count = editor.replace("old", "new");
    /// println!("Replaced {count} occurrences");
    /// ```
    pub fn replace(&mut self, query: &str, replacement: &str) -> usize {
        let mut count = 0;
        // Use a simple approach: rebuild lines with replacement
        let new_lines: Vec<String> = self
            .memo
            .lines()
            .iter()
            .map(|line| {
                if line.contains(query) {
                    let replaced = line.replace(query, replacement);
                    count += line.matches(query).count();
                    replaced
                } else {
                    line.clone()
                }
            })
            .collect();
        // Replace the memo's text via with_text
        let text = new_lines.join("\n");
        self.memo = Memo::new(self.base.bounds()).with_text(&text);
        count
    }

    /// Draw syntax-highlighted text.
    fn draw_highlighted(&self, canvas: &mut dyn Canvas, clip: Rect) {
        let bounds = self.base.bounds();
        let draw_area = bounds.intersection(clip);
        if draw_area.width == 0 || draw_area.height == 0 {
            return;
        }

        let focused = self.state() & SF_FOCUSED != 0;
        let base_style = theme::with_current(|t| {
            if focused {
                t.memo_focused
            } else {
                t.memo_normal
            }
        });

        let visible_lines = usize::from(bounds.height);
        let scroll = self.memo.scroll();

        // Own the whole visible area before drawing any text. Every interior
        // cell must carry the editor background — empty lines, the tail after
        // a short line and the rows below the last buffer line included.
        // Painting only the cells that hold text (or filling them with a
        // height-sized span) leaves the window background visible after a
        // resize or scroll (#73).
        canvas.fill(draw_area, ' ', base_style);

        // Draw highlighted lines
        let max_visible = self.memo.line_count().saturating_sub(scroll.0);
        for i in 0..visible_lines.min(max_visible) {
            let line_idx = scroll.0 + i;
            let row = bounds.y + u16::try_from(i).unwrap_or(0);

            if row < clip.y || row >= clip.y + clip.height {
                continue;
            }

            if line_idx < self.memo.line_count() {
                // Get the visible portion, clamped to a grapheme boundary.
                let visible_part = self.memo.visible_text(line_idx);
                if visible_part.is_empty() {
                    // Already covered by the interior fill above.
                    continue;
                }

                // Apply syntax highlighting
                let tokens = self.highlighter.highlight(visible_part);
                let mut x = bounds.x;
                for (style, token) in &tokens {
                    // Merge highlight style with base style background.
                    // patch() replaces fg/modifiers from the highlight style
                    // but keeps bg from base_style (since syntax tokens don't set bg).
                    let merged_style = base_style.patch(*style);
                    canvas.draw_text(x, row, token, merged_style, clip);
                    x = x.saturating_add(
                        u16::try_from(UnicodeWidthStr::width(*token)).unwrap_or(u16::MAX),
                    );
                }
            }
        }

        // Selection is patched over the highlighted cells: only the background
        // changes, so syntax foreground colours and bold survive underneath.
        let selection_style = theme::with_current(|t| t.memo_selection);
        for (line, start, end) in self.memo.selection_ranges() {
            if line < scroll.0 || line >= scroll.0 + visible_lines {
                continue;
            }
            let row = bounds.y + u16::try_from(line - scroll.0).unwrap_or(0);
            if row < clip.y || row >= clip.y + clip.height {
                continue;
            }
            let scroll_col = self.memo.display_column(line, scroll.1);
            let start_col = self
                .memo
                .display_column(line, start)
                .saturating_sub(scroll_col);
            let end_col = self
                .memo
                .display_column(line, end)
                .saturating_sub(scroll_col);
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
        for line in self.memo.selection_line_breaks() {
            if line < scroll.0 || line >= scroll.0 + visible_lines {
                continue;
            }
            let row = bounds.y + u16::try_from(line - scroll.0).unwrap_or(0);
            if row < clip.y || row >= clip.y + clip.height {
                continue;
            }
            let line_len = self.memo.lines().get(line).map_or(0, String::len);
            let scroll_col = self.memo.display_column(line, scroll.1);
            let end_total = self.memo.display_column(line, line_len);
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

    /// Check if the cursor is visible (no overlays active).
    /// We delegate cursor to memo.
    fn memo_cursor_position(&self) -> Option<Position> {
        if self.state() & SF_FOCUSED == 0 {
            return None;
        }
        self.memo.cursor_position()
    }
}

impl View for Editor {
    fn id(&self) -> ViewId {
        self.base.id()
    }

    fn bounds(&self) -> Rect {
        self.base.bounds()
    }

    fn set_bounds(&mut self, bounds: Rect) {
        self.base.set_bounds(bounds);
        self.memo.set_bounds(bounds);
    }

    fn draw(&self, canvas: &mut dyn Canvas, clip: Rect) {
        self.draw_highlighted(canvas, clip);
    }

    fn handle_event(&mut self, event: &mut Event) {
        if event.is_cleared() {
            return;
        }

        // Handle Ctrl+S for save
        if let EventKind::Key(key) = &event.kind {
            if key.code == KeyCode::Char('s') && key.modifiers.contains(KeyModifiers::CONTROL) {
                if let Err(e) = self.save() {
                    // Silently ignore save errors for now; in a real app,
                    // this would show a dialog or status message
                    let _ = e;
                }
                event.clear();
                return;
            }
        }

        // Delegate all other events to memo
        self.memo.handle_event(event);
    }

    fn can_focus(&self) -> bool {
        true
    }

    fn cursor_position(&self) -> Option<Position> {
        self.memo_cursor_position()
    }

    fn cursor_shape(&self) -> Option<crate::cursor::CursorShape> {
        self.memo.cursor_shape()
    }

    fn content_size_hint(&self) -> Option<(u16, u16)> {
        self.memo.content_size_hint()
    }

    fn scroll_to(&mut self, x: i32, y: i32) -> bool {
        self.memo.scroll_to(x, y)
    }

    fn scroll_position(&self) -> (i32, i32) {
        self.memo.scroll_position()
    }

    fn is_self_scrolling(&self) -> bool {
        true
    }

    fn state(&self) -> u16 {
        self.base.state()
    }

    fn set_state(&mut self, state: u16) {
        self.base.set_state(state);
        self.memo.set_state(state);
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

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Buffer, Color, Style};
    use crate::view::SF_VISIBLE;
    use crossterm::event::{KeyEvent, KeyEventKind, KeyEventState};

    #[test]
    fn test_editor_new() {
        let editor = Editor::new(Rect::new(10, 5, 30, 10));

        assert_eq!(editor.bounds(), Rect::new(10, 5, 30, 10));
        assert_eq!(editor.text(), "");
        assert!(editor.path().is_none());
        assert!(editor.can_focus());
        assert_ne!(editor.options() & OF_SELECTABLE, 0);
    }

    #[test]
    fn test_editor_text_content() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        editor.memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello\nWorld");

        assert_eq!(editor.text(), "Hello\nWorld");
    }

    #[test]
    fn test_editor_search() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        editor.memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello World\nHello Again");

        let matches = editor.search("Hello");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0], (0, 0));
        assert_eq!(matches[1], (1, 0));
    }

    #[test]
    fn test_editor_search_no_matches() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        editor.memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello World");

        let matches = editor.search("xyz");
        assert!(matches.is_empty());
    }

    #[test]
    fn test_editor_replace() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        editor.memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello World\nHello Again");

        let count = editor.replace("Hello", "Hi");
        assert_eq!(count, 2);
        assert_eq!(editor.text(), "Hi World\nHi Again");
    }

    #[test]
    fn test_editor_replace_no_matches() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        editor.memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Hello World");

        let count = editor.replace("xyz", "abc");
        assert_eq!(count, 0);
        assert_eq!(editor.text(), "Hello World");
    }

    #[test]
    fn test_editor_set_highlighter() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        editor.set_highlighter(Box::new(crate::syntax::RustHighlighter));
        // Should not panic
    }

    #[test]
    fn test_editor_state() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));

        assert_ne!(editor.state() & SF_VISIBLE, 0);
        assert_eq!(editor.state() & SF_FOCUSED, 0);

        editor.set_state(editor.state() | SF_FOCUSED);
        assert_ne!(editor.state() & SF_FOCUSED, 0);
    }

    #[test]
    fn test_editor_bounds() {
        let mut editor = Editor::new(Rect::new(5, 3, 30, 10));
        assert_eq!(editor.bounds(), Rect::new(5, 3, 30, 10));

        editor.set_bounds(Rect::new(10, 10, 40, 20));
        assert_eq!(editor.bounds(), Rect::new(10, 10, 40, 20));
    }

    #[test]
    fn test_editor_cursor_position_none_when_not_focused() {
        let editor = Editor::new(Rect::new(10, 5, 30, 10));
        assert_eq!(editor.cursor_position(), None);
    }

    #[test]
    fn test_editor_cursor_shape_follows_memo() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        assert_eq!(editor.cursor_shape(), Some(crate::cursor::CursorShape::Bar));

        editor.memo.set_overwrite(true);
        assert_eq!(
            editor.cursor_shape(),
            Some(crate::cursor::CursorShape::Block)
        );
    }

    #[test]
    fn test_editor_content_size_hint() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        editor.memo = Memo::new(Rect::new(0, 0, 30, 10)).with_text("Line 1\nLine 2\nLine 3");

        let (w, h) = editor.content_size_hint().unwrap();
        assert_eq!(h, 3);
        assert_eq!(w, 6); // "Line 1" is 6 chars
    }

    #[test]
    fn test_editor_scroll_to() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));
        let result = editor.scroll_to(5, 3);
        assert!(result);
    }

    #[test]
    fn test_editor_save_without_path() {
        let editor = Editor::new(Rect::new(0, 0, 30, 10));
        // Should not error, just do nothing
        assert!(editor.save().is_ok());
    }

    #[test]
    fn test_editor_ctrl_s_saves() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));

        let key = KeyEvent {
            code: KeyCode::Char('s'),
            modifiers: KeyModifiers::CONTROL,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        };
        let mut event = Event::key(key);
        editor.handle_event(&mut event);

        assert!(event.is_cleared());
    }

    #[test]
    fn test_editor_delegates_to_memo() {
        let mut editor = Editor::new(Rect::new(0, 0, 30, 10));

        // Type a character — should be delegated to memo
        let key = KeyEvent {
            code: KeyCode::Char('a'),
            modifiers: KeyModifiers::empty(),
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        };
        let mut event = Event::key(key);
        editor.handle_event(&mut event);

        assert!(event.is_cleared());
        assert_eq!(editor.text(), "a");
    }

    #[test]
    fn test_editor_draw() {
        let mut editor = Editor::new(Rect::new(0, 0, 20, 5));
        editor.memo = Memo::new(Rect::new(0, 0, 20, 5)).with_text("Test Content");
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 10));
        editor.draw(
            &mut crate::canvas::CellCanvas::new(&mut buf),
            Rect::new(0, 0, 30, 10),
        );
        // Should not panic
    }

    #[test]
    fn test_editor_draw_fills_empty_and_below_last_line_cells() {
        // A landscape interior (width > height) with a blank line and fewer
        // buffer lines than rows is the #73 resize regression: the editor must
        // still paint every one of those cells with its own background.
        let bounds = Rect::new(0, 0, 30, 10);
        let mut editor = Editor::new(bounds);
        editor.memo = Memo::new(bounds).with_text("One\n\nThree");
        editor.set_state(editor.state() | SF_FOCUSED);

        let mut buf = Buffer::empty(bounds);
        // Anything the editor leaves untouched keeps this foreign background.
        buf.set_style(bounds, Style::default().bg(Color::Rgb(1, 2, 3)));
        editor.draw(&mut crate::canvas::CellCanvas::new(&mut buf), bounds);

        let expected = theme::with_current(|t| t.memo_focused.bg.unwrap_or(Color::Reset));
        for y in 0..bounds.height {
            for x in 0..bounds.width {
                assert_eq!(
                    buf[(x, y)].bg,
                    expected,
                    "cell ({x},{y}) must carry the editor background, not a stale one"
                );
            }
        }
    }

    #[test]
    fn test_set_style_patches_selection_over_syntax_colors() {
        // The selection pen is a patch: the keyword keeps its syntax
        // foreground and the memo's bold, while only the background changes.
        let bounds = Rect::new(0, 0, 20, 3);
        let mut editor = Editor::new(bounds);
        editor.memo = Memo::new(bounds).with_text("fn main()");
        editor.set_highlighter(Box::new(crate::syntax::RustHighlighter));
        editor.set_state(editor.state() | SF_FOCUSED);
        editor.memo_mut().select_word_at(0, 0);

        let mut buf = Buffer::empty(bounds);
        editor.draw(&mut crate::canvas::CellCanvas::new(&mut buf), bounds);

        let selected = &buf[(0, 0)];
        assert_eq!(selected.symbol(), "f");
        assert_eq!(selected.fg, Color::Blue, "syntax keyword colour survived");
        assert_eq!(selected.bg, Color::Cyan, "selection background applied");
        assert!(
            selected.modifier.contains(crate::core::Modifier::BOLD),
            "memo focused bold survived the selection patch"
        );

        let outside = &buf[(3, 0)];
        assert_eq!(
            outside.bg,
            Color::Blue,
            "unselected cells keep the editor background"
        );
    }

    #[test]
    fn test_editor_draw_selection_newline_band() {
        let bounds = Rect::new(0, 0, 10, 2);
        let mut editor = Editor::new(bounds);
        editor.memo = Memo::new(bounds).with_text("ab\ncd");
        editor.set_state(editor.state() | SF_FOCUSED);
        editor.memo_mut().select_all();

        let mut buf = Buffer::empty(bounds);
        editor.draw(&mut crate::canvas::CellCanvas::new(&mut buf), bounds);

        assert_eq!(buf[(2, 0)].bg, Color::Cyan);
    }
}
