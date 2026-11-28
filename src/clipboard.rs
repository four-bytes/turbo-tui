//! Clipboard support for text widgets.
//!
//! A text widget can always copy into a thread-local clipboard. Where the
//! terminal supports it, the same text is also written to the system clipboard
//! with an OSC 52 sequence (`ESC ] 52 ; c ; <base64> BEL`). The sequence is
//! queued here and drained by [`Terminal::flush`](crate::terminal::Terminal::flush)
//! (and by [`TestTerminal::draw`](crate::terminal::TestTerminal::draw)), so the
//! widget never needs access to the terminal writer itself. The turbo-tui event
//! loop is single-threaded, so widgets copy and `Terminal::flush` drains the
//! queue on the same thread.
//!
//! Paste reads the thread-local clipboard. OSC 52 is write-only, so an external
//! clipboard cannot be read back without terminal-specific replies.
//!
//! # Support detection
//!
//! OSC 52 emission is decided from the environment only (no terminal query is
//! issued):
//!
//! - `TURBO_TUI_CLIPBOARD=on|off|auto` overrides detection.
//! - `TERM=dumb` and Apple Terminal disable emission.
//! - GNU screen disables emission unless `TMUX` is set (tmux forwards OSC 52
//!   when its `set-clipboard` option permits it).
//! - Every other terminal is assumed to support OSC 52.
//!
//! The internal clipboard is unaffected by detection and always works.

use std::cell::RefCell;

/// How OSC 52 emission is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClipboardMode {
    /// Detect from the environment.
    #[default]
    Auto,
    /// Force OSC 52 emission on.
    On,
    /// Force OSC 52 emission off.
    Off,
}

impl ClipboardMode {
    /// Reads `TURBO_TUI_CLIPBOARD` (`on`, `off`, `auto`).
    ///
    /// An unset or invalid value maps to [`ClipboardMode::Auto`].
    #[must_use]
    pub fn from_env() -> Self {
        match std::env::var("TURBO_TUI_CLIPBOARD") {
            Ok(value) => match value.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "1" => Self::On,
                "off" | "false" | "0" => Self::Off,
                _ => Self::Auto,
            },
            Err(_) => Self::Auto,
        }
    }
}

/// The resolved OSC 52 capability decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardSupport {
    /// Whether OSC 52 sequences may be emitted.
    pub enabled: bool,
    /// Human-readable explanation of the decision.
    pub reason: String,
}

/// Detects OSC 52 support from the process environment.
#[must_use]
pub fn detect() -> ClipboardSupport {
    detect_with(ClipboardMode::from_env(), &|key| std::env::var(key).ok())
}

fn detect_with(mode: ClipboardMode, env: &impl Fn(&str) -> Option<String>) -> ClipboardSupport {
    match mode {
        ClipboardMode::On => support(true, "forced by TURBO_TUI_CLIPBOARD"),
        ClipboardMode::Off => support(false, "disabled by TURBO_TUI_CLIPBOARD"),
        ClipboardMode::Auto => detect_auto(env),
    }
}

fn detect_auto(env: &impl Fn(&str) -> Option<String>) -> ClipboardSupport {
    if env("TMUX").is_some() {
        return support(true, "tmux forwards OSC 52");
    }
    let term = env("TERM").unwrap_or_default().to_ascii_lowercase();
    if term == "dumb" {
        return support(false, "TERM=dumb");
    }
    if term.starts_with("screen") {
        return support(false, "GNU screen: no OSC 52 forwarding");
    }
    if env("TERM_PROGRAM").is_some_and(|value| value == "Apple_Terminal") {
        return support(false, "Apple Terminal: no OSC 52 support");
    }
    support(true, "assumed to support OSC 52")
}

fn support(enabled: bool, reason: &str) -> ClipboardSupport {
    ClipboardSupport {
        enabled,
        reason: reason.to_owned(),
    }
}

#[derive(Default)]
struct State {
    text: String,
    pending: Vec<Vec<u8>>,
    /// `None` until the environment is consulted or a caller forces a value.
    enabled: Option<bool>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn enabled_now(state: &mut State) -> bool {
    *state.enabled.get_or_insert_with(|| detect().enabled)
}

/// Enables or disables OSC 52 emission for the current thread.
///
/// This overrides environment detection. Widgets always keep the internal
/// clipboard, so paste keeps working when emission is off.
pub fn set_osc52_enabled(enabled: bool) {
    STATE.with(|state| state.borrow_mut().enabled = Some(enabled));
}

/// Returns whether OSC 52 emission is currently enabled.
#[must_use]
pub fn osc52_enabled() -> bool {
    STATE.with(|state| enabled_now(&mut state.borrow_mut()))
}

/// Restores environment-based detection for OSC 52 emission.
pub fn reset_osc52_setting() {
    STATE.with(|state| state.borrow_mut().enabled = None);
}

/// Stores `text` in the internal clipboard and queues an OSC 52 write when
/// emission is enabled.
///
/// Returns `true` when an OSC 52 sequence was queued.
pub fn copy(text: impl Into<String>) -> bool {
    let text = text.into();
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.text.clone_from(&text);
        let enabled = enabled_now(&mut state);
        if enabled {
            state.pending.push(osc52_sequence(&text));
        }
        enabled
    })
}

/// Returns the thread-local clipboard text, if any.
#[must_use]
pub fn paste() -> Option<String> {
    STATE.with(|state| {
        let state = state.borrow();
        if state.text.is_empty() {
            None
        } else {
            Some(state.text.clone())
        }
    })
}

/// Removes and returns every queued OSC 52 sequence.
///
/// [`Terminal::flush`](crate::terminal::Terminal::flush) calls this once per
/// frame. Callers that write their own output may drain it themselves.
#[must_use]
pub fn take_pending_osc52() -> Vec<Vec<u8>> {
    STATE.with(|state| state.borrow_mut().pending.drain(..).collect())
}

/// Clears the internal clipboard, queued writes and any forced OSC 52 setting.
///
/// Primarily useful in tests that share a thread.
pub fn clear() {
    STATE.with(|state| *state.borrow_mut() = State::default());
}

/// Builds the OSC 52 sequence for `text` (clipboard selection `c`).
#[must_use]
pub fn osc52_sequence(text: &str) -> Vec<u8> {
    format!("\x1b]52;c;{}\x07", base64_encode(text.as_bytes())).into_bytes()
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(char::from(TABLE[usize::from(b0 >> 2)]));
        out.push(char::from(
            TABLE[usize::from(((b0 & 0b11) << 4) | (b1 >> 4))],
        ));
        if chunk.len() > 1 {
            out.push(char::from(
                TABLE[usize::from(((b1 & 0b1111) << 2) | (b2 >> 6))],
            ));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(TABLE[usize::from(b2 & 0b11_1111)]));
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_base64_encode_padding() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
    }

    #[test]
    fn test_osc52_sequence_encoding() {
        let sequence = osc52_sequence("hi");
        assert_eq!(sequence, b"\x1b]52;c;aGk=\x07");
    }

    #[test]
    fn test_copy_stores_internal_clipboard() {
        clear();
        copy("selected text");
        assert_eq!(paste().as_deref(), Some("selected text"));
        clear();
    }

    #[test]
    fn test_internal_clipboard_works_when_osc52_disabled() {
        clear();
        set_osc52_enabled(false);
        assert!(!copy("internal only"));
        assert!(take_pending_osc52().is_empty());
        assert_eq!(paste().as_deref(), Some("internal only"));
        clear();
    }

    #[test]
    fn test_pending_osc52_is_drained() {
        clear();
        set_osc52_enabled(true);
        assert!(copy("drain me"));
        let pending = take_pending_osc52();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0], osc52_sequence("drain me"));
        assert!(take_pending_osc52().is_empty());
        clear();
    }

    #[test]
    fn test_detect_forced_modes() {
        let on = detect_with(ClipboardMode::On, &|_| None);
        assert!(on.enabled);
        let off = detect_with(ClipboardMode::Off, &|_| None);
        assert!(!off.enabled);
    }

    #[test]
    fn test_detect_auto_guards() {
        let dumb = detect_with(ClipboardMode::Auto, &|key| {
            (key == "TERM").then(|| "dumb".to_owned())
        });
        assert!(!dumb.enabled);

        let screen = detect_with(ClipboardMode::Auto, &|key| {
            (key == "TERM").then(|| "screen-256color".to_owned())
        });
        assert!(!screen.enabled);

        let tmux = detect_with(ClipboardMode::Auto, &|key| match key {
            "TERM" => Some("screen-256color".to_owned()),
            "TMUX" => Some("/tmp/tmux,1,0".to_owned()),
            _ => None,
        });
        assert!(tmux.enabled);
    }
}
