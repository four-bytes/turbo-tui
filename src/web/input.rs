//! Maps normalized client input onto turbo-tui events.
//!
//! Pointer positions arrive as session coordinates (`cell + offset`). The
//! containing cell is used directly for the cell-based event vocabulary; the
//! sub-cell offset is carried in the protocol for future sub-cell consumers.
//! Keys map to the existing crossterm [`KeyEvent`] shape; a paste becomes
//! character key events because `EventKind` has no paste variant (ADR
//! addendum, #42).

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};

use crate::core::Position;
use crate::view::Event;
use crate::web::protocol::{BaseMetric, ClientInputEvent, KeyCodeWire, Pointer, PointerButton};

fn button(button: PointerButton) -> MouseButton {
    match button {
        PointerButton::Left => MouseButton::Left,
        PointerButton::Right => MouseButton::Right,
        PointerButton::Middle => MouseButton::Middle,
    }
}

fn modifiers(names: &[String]) -> KeyModifiers {
    let mut result = KeyModifiers::NONE;
    for name in names {
        match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => result |= KeyModifiers::CONTROL,
            "shift" => result |= KeyModifiers::SHIFT,
            "alt" => result |= KeyModifiers::ALT,
            "super" | "meta" | "cmd" => result |= KeyModifiers::SUPER,
            _ => {}
        }
    }
    result
}

fn mouse(pointer: Pointer, kind: MouseEventKind, metric: BaseMetric, mods: &[String]) -> Event {
    // The browser reports the cell the pointer is inside plus the sub-cell
    // offset. Snapping the offset to the nearest cell moved clicks in the
    // right/bottom half of a cell one cell further, so hit targets drifted
    // from what is drawn. The reported cell is the hit cell.
    let _ = metric;
    let cell = Position::new(pointer.cell.x, pointer.cell.y);
    Event::mouse(MouseEvent {
        kind,
        column: cell.x,
        row: cell.y,
        modifiers: modifiers(mods),
    })
}

fn key_code(code: KeyCodeWire) -> KeyCode {
    match code {
        KeyCodeWire::Char { ch } => KeyCode::Char(ch),
        KeyCodeWire::Enter => KeyCode::Enter,
        KeyCodeWire::Tab => KeyCode::Tab,
        KeyCodeWire::Backspace => KeyCode::Backspace,
        KeyCodeWire::Esc => KeyCode::Esc,
        KeyCodeWire::Delete => KeyCode::Delete,
        KeyCodeWire::Insert => KeyCode::Insert,
        KeyCodeWire::Home => KeyCode::Home,
        KeyCodeWire::End => KeyCode::End,
        KeyCodeWire::PageUp => KeyCode::PageUp,
        KeyCodeWire::PageDown => KeyCode::PageDown,
        KeyCodeWire::Up => KeyCode::Up,
        KeyCodeWire::Down => KeyCode::Down,
        KeyCodeWire::Left => KeyCode::Left,
        KeyCodeWire::Right => KeyCode::Right,
        KeyCodeWire::Function { n } => KeyCode::F(n),
    }
}

/// Maps one client input event to zero or more turbo-tui events.
///
/// A wheel delta of `n` ticks produces `n` scroll events, ordered. A paste is
/// expanded into character key presses (with `SHIFT` for uppercase letters and
/// `Enter`/`Tab` for newlines/tabs).
#[must_use]
pub fn map_event(event: &ClientInputEvent, metric: BaseMetric) -> Vec<Event> {
    match event {
        ClientInputEvent::PointerDown {
            pointer,
            button: b,
            modifiers: mods,
            ..
        } => {
            vec![mouse(
                *pointer,
                MouseEventKind::Down(button(*b)),
                metric,
                mods,
            )]
        }
        ClientInputEvent::PointerMove {
            pointer,
            buttons,
            modifiers: mods,
            ..
        } => {
            let kind = buttons
                .first()
                .map_or(MouseEventKind::Moved, |b| MouseEventKind::Drag(button(*b)));
            vec![mouse(*pointer, kind, metric, mods)]
        }
        ClientInputEvent::PointerUp {
            pointer,
            button: b,
            modifiers: mods,
            ..
        } => {
            vec![mouse(
                *pointer,
                MouseEventKind::Up(button(*b)),
                metric,
                mods,
            )]
        }
        ClientInputEvent::Wheel {
            pointer,
            delta,
            modifiers: mods,
        } => {
            let mut kinds = Vec::new();
            for _ in 0..delta.y.unsigned_abs() {
                kinds.push(if delta.y > 0 {
                    MouseEventKind::ScrollUp
                } else {
                    MouseEventKind::ScrollDown
                });
            }
            for _ in 0..delta.x.unsigned_abs() {
                kinds.push(if delta.x > 0 {
                    MouseEventKind::ScrollRight
                } else {
                    MouseEventKind::ScrollLeft
                });
            }
            kinds
                .into_iter()
                .map(|kind| mouse(*pointer, kind, metric, mods))
                .collect()
        }
        ClientInputEvent::Key {
            code,
            text,
            modifiers: mods,
        } => {
            let mut mods = modifiers(mods);
            if let (KeyCodeWire::Char { ch }, Some(_)) = (code, text) {
                // A printable character that needs Shift is reported with the
                // modifier, matching crossterm's terminal behaviour.
                if ch.is_uppercase() {
                    mods |= KeyModifiers::SHIFT;
                }
            }
            vec![Event::key(KeyEvent {
                code: key_code(*code),
                modifiers: mods,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            })]
        }
        ClientInputEvent::Paste { text } => text
            .chars()
            .map(|ch| {
                let (code, mods) = match ch {
                    '\n' | '\r' => (KeyCode::Enter, KeyModifiers::NONE),
                    '\t' => (KeyCode::Tab, KeyModifiers::NONE),
                    other if other.is_uppercase() => (KeyCode::Char(other), KeyModifiers::SHIFT),
                    other => (KeyCode::Char(other), KeyModifiers::NONE),
                };
                Event::key(KeyEvent {
                    code,
                    modifiers: mods,
                    kind: KeyEventKind::Press,
                    state: KeyEventState::NONE,
                })
            })
            .collect(),
    }
}

/// Maps a batch of client events, preserving order.
#[must_use]
pub fn map_events(events: &[ClientInputEvent], metric: BaseMetric) -> Vec<Event> {
    events
        .iter()
        .flat_map(|event| map_event(event, metric))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::EventKind;
    use crate::web::protocol::{CellPos, WheelDelta, WireOffset};

    fn metric() -> BaseMetric {
        BaseMetric::default()
    }

    fn pointer(x: u16, y: u16) -> Pointer {
        Pointer {
            cell: CellPos { x, y },
            offset: WireOffset { x: 0, y: 0 },
        }
    }

    fn mouse_of(event: &Event) -> &MouseEvent {
        match &event.kind {
            EventKind::Mouse(mouse) => mouse,
            other => panic!("expected mouse, got {other:?}"),
        }
    }

    fn key_of(event: &Event) -> &KeyEvent {
        match &event.kind {
            EventKind::Key(key) => key,
            other => panic!("expected key, got {other:?}"),
        }
    }

    #[test]
    fn test_pointer_down_maps_to_mouse_down() {
        let events = map_event(
            &ClientInputEvent::PointerDown {
                interaction: "c-1".to_owned(),
                pointer: pointer(12, 5),
                button: PointerButton::Left,
                modifiers: vec!["shift".to_owned()],
            },
            metric(),
        );
        assert_eq!(events.len(), 1);
        let mouse = mouse_of(&events[0]);
        assert_eq!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
        assert_eq!((mouse.column, mouse.row), (12, 5));
        assert!(mouse.modifiers.contains(KeyModifiers::SHIFT));
    }

    #[test]
    fn test_pointer_move_with_button_is_drag() {
        let events = map_event(
            &ClientInputEvent::PointerMove {
                interaction: "c-1".to_owned(),
                pointer: pointer(3, 4),
                buttons: vec![PointerButton::Left],
                modifiers: Vec::new(),
            },
            metric(),
        );
        assert_eq!(
            mouse_of(&events[0]).kind,
            MouseEventKind::Drag(MouseButton::Left)
        );
    }

    #[test]
    fn test_pointer_uses_reported_cell() {
        let events = map_event(
            &ClientInputEvent::PointerUp {
                interaction: "c-1".to_owned(),
                pointer: Pointer {
                    cell: CellPos { x: 3, y: 4 },
                    offset: WireOffset { x: 7, y: 9 },
                },
                button: PointerButton::Left,
                modifiers: Vec::new(),
            },
            metric(),
        );
        let mouse = mouse_of(&events[0]);
        // The reported cell is the hit cell; the offset does not move it.
        assert_eq!((mouse.column, mouse.row), (3, 4));
    }

    #[test]
    fn test_wheel_expands_to_ticks() {
        let events = map_event(
            &ClientInputEvent::Wheel {
                pointer: pointer(1, 1),
                delta: WheelDelta { x: 0, y: -2 },
                modifiers: Vec::new(),
            },
            metric(),
        );
        assert_eq!(events.len(), 2);
        assert_eq!(mouse_of(&events[0]).kind, MouseEventKind::ScrollDown);
        assert_eq!(mouse_of(&events[1]).kind, MouseEventKind::ScrollDown);
    }

    #[test]
    fn test_key_maps_to_crossterm_key() {
        let events = map_event(
            &ClientInputEvent::Key {
                code: KeyCodeWire::Char { ch: 'A' },
                text: Some("A".to_owned()),
                modifiers: Vec::new(),
            },
            metric(),
        );
        let key = key_of(&events[0]);
        assert_eq!(key.code, KeyCode::Char('A'));
        assert!(key.modifiers.contains(KeyModifiers::SHIFT));
    }

    #[test]
    fn test_function_and_named_keys() {
        let events = map_event(
            &ClientInputEvent::Key {
                code: KeyCodeWire::Function { n: 10 },
                text: None,
                modifiers: vec!["alt".to_owned()],
            },
            metric(),
        );
        let key = key_of(&events[0]);
        assert_eq!(key.code, KeyCode::F(10));
        assert!(key.modifiers.contains(KeyModifiers::ALT));
    }

    #[test]
    fn test_paste_becomes_key_events() {
        let events = map_event(
            &ClientInputEvent::Paste {
                text: "aB\n\t".to_owned(),
            },
            metric(),
        );
        let codes: Vec<KeyCode> = events.iter().map(|e| key_of(e).code).collect();
        assert_eq!(
            codes,
            vec![
                KeyCode::Char('a'),
                KeyCode::Char('B'),
                KeyCode::Enter,
                KeyCode::Tab
            ]
        );
        assert!(key_of(&events[1]).modifiers.contains(KeyModifiers::SHIFT));
    }

    #[test]
    fn test_map_events_preserves_order() {
        let events = map_events(
            &[
                ClientInputEvent::Key {
                    code: KeyCodeWire::Char { ch: 'x' },
                    text: None,
                    modifiers: Vec::new(),
                },
                ClientInputEvent::PointerDown {
                    interaction: "c-1".to_owned(),
                    pointer: pointer(0, 0),
                    button: PointerButton::Right,
                    modifiers: Vec::new(),
                },
            ],
            metric(),
        );
        assert_eq!(events.len(), 2);
        assert_eq!(key_of(&events[0]).code, KeyCode::Char('x'));
        assert_eq!(
            mouse_of(&events[1]).kind,
            MouseEventKind::Down(MouseButton::Right)
        );
    }
}
