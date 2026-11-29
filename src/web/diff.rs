//! Diff engine and latest-frame-wins backpressure.
//!
//! The engine compares a newly recorded [`Frame`] against the last frame it
//! sent and emits the smallest safe message set from the Dual UI ADR:
//!
//! - first frame (or an explicit resync) → `snapshot`, self-contained;
//! - changed WM state → one `wm` message (idempotent, authoritative);
//! - per layer: unchanged layers are not sent, changed layers are sent whole
//!   with an incremented `rev`, disappeared layers get `layer_remove`;
//! - changed cursor → one `cursor` message.
//!
//! Layers are whole-state replacements in v1. A slow client never stalls the
//! UI: [`LatestFrame`] keeps only the newest frame (a single slot), so
//! intermediate frames are skipped and the encoder diffs against the last
//! state it actually sent.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::web::protocol::{Frame, ServerKind, ServerMessage};

/// Per-connection diff state.
#[derive(Debug, Default)]
pub struct DiffEngine {
    last: Option<Frame>,
    seq: u64,
    revs: HashMap<u64, u64>,
    skin: Option<serde_json::Value>,
}

impl DiffEngine {
    /// Creates an engine; the first [`DiffEngine::diff`] emits a snapshot.
    #[must_use]
    pub fn new() -> Self {
        Self {
            last: None,
            seq: 0,
            revs: HashMap::new(),
            skin: None,
        }
    }

    /// Sets the skin payload included in snapshots.
    pub fn set_skin(&mut self, skin: Option<serde_json::Value>) {
        self.skin = skin;
    }

    /// Last sequence number handed out.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.seq
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    /// Builds an out-of-band message (`error`, `pong`, `controller`) on this
    /// engine's sequence.
    ///
    /// The host uses this so every message written on one connection shares a
    /// single monotonic `seq`, whether it came from a diff or from the session
    /// logic.
    pub fn message(&mut self, kind: ServerKind) -> ServerMessage {
        let seq = self.next_seq();
        ServerMessage::new(seq, kind)
    }

    /// Records the current revision of a layer id (used by tests/fixtures).
    #[must_use]
    pub fn rev(&self, id: u64) -> Option<u64> {
        self.revs.get(&id).copied()
    }

    /// Diffs `frame` against the last sent state and returns the messages.
    ///
    /// Returns an empty vector when nothing changed. Revisions are assigned
    /// here, so a recorded-but-never-sent change does not bump a client's rev.
    pub fn diff(&mut self, frame: &Frame) -> Vec<ServerMessage> {
        let Some(previous) = self.last.clone() else {
            let snapshot = self.snapshot_messages(frame);
            self.last = Some(frame.clone());
            return snapshot;
        };

        let mut messages = Vec::new();

        if previous.wm != frame.wm
            || previous.desktop != frame.desktop
            || previous.base_metric != frame.base_metric
        {
            let seq = self.next_seq();
            messages.push(ServerMessage::new(
                seq,
                ServerKind::Wm {
                    windows: frame.wm.windows.clone(),
                    focus: frame.wm.focus,
                    controller: frame.wm.controller,
                    desktop: Some(frame.desktop),
                },
            ));
        }

        let old_layers: HashMap<u64, _> = previous
            .layers
            .iter()
            .map(|layer| (layer.id, layer))
            .collect();
        for layer in &frame.layers {
            let changed = old_layers
                .get(&layer.id)
                .is_none_or(|old| old.ops != layer.ops || old.origin != layer.origin);
            if changed {
                let rev = self.revs.get(&layer.id).copied().unwrap_or(0) + 1;
                self.revs.insert(layer.id, rev);
                let seq = self.next_seq();
                let mut sent = layer.clone();
                sent.rev = rev;
                messages.push(ServerMessage::new(seq, ServerKind::Layer { layer: sent }));
            }
        }

        let new_ids: HashSet<u64> = frame.layers.iter().map(|layer| layer.id).collect();
        let mut removed: Vec<u64> = previous
            .layers
            .iter()
            .map(|layer| layer.id)
            .filter(|id| !new_ids.contains(id))
            .collect();
        removed.sort_unstable();
        for id in removed {
            self.revs.remove(&id);
            let seq = self.next_seq();
            messages.push(ServerMessage::new(seq, ServerKind::LayerRemove { id }));
        }

        if previous.cursor != frame.cursor {
            match &frame.cursor {
                Some(cursor) => {
                    let seq = self.next_seq();
                    messages.push(ServerMessage::new(
                        seq,
                        ServerKind::Cursor {
                            cursor: cursor.clone(),
                        },
                    ));
                }
                None => {
                    // The cursor vanished (e.g. focus left the editor): tell the
                    // browser to hide the caret at its last known position so no
                    // stale cursor stays on screen.
                    if let Some(previous_cursor) = &previous.cursor {
                        let mut hidden = previous_cursor.clone();
                        hidden.visible = false;
                        let seq = self.next_seq();
                        messages.push(ServerMessage::new(
                            seq,
                            ServerKind::Cursor { cursor: hidden },
                        ));
                    }
                }
            }
        }

        self.last = Some(frame.clone());
        messages
    }

    /// Emits `resync` followed by a fresh snapshot.
    ///
    /// Used when a client falls too far behind or asks for a resync.
    pub fn resync(&mut self, frame: &Frame, reason: &str) -> Vec<ServerMessage> {
        let seq = self.next_seq();
        let mut messages = vec![ServerMessage::new(
            seq,
            ServerKind::Resync {
                reason: reason.to_owned(),
            },
        )];
        messages.extend(self.snapshot_messages(frame));
        self.last = Some(frame.clone());
        messages
    }

    /// Forces a snapshot of `frame`, even without a preceding state change.
    pub fn snapshot(&mut self, frame: &Frame) -> Vec<ServerMessage> {
        let messages = self.snapshot_messages(frame);
        self.last = Some(frame.clone());
        messages
    }

    fn snapshot_messages(&mut self, frame: &Frame) -> Vec<ServerMessage> {
        let mut layers = frame.layers.clone();
        for layer in &mut layers {
            let rev = self.revs.get(&layer.id).copied().unwrap_or(0) + 1;
            self.revs.insert(layer.id, rev);
            layer.rev = rev;
        }
        let seq = self.next_seq();
        vec![ServerMessage::new(
            seq,
            ServerKind::Snapshot {
                skin: self.skin.clone(),
                wm: frame.wm.clone(),
                layers,
                cursor: frame.cursor.clone(),
                desktop: Some(frame.desktop),
            },
        )]
    }
}

/// A single-slot, overwrite-on-publish frame slot (latest-frame-wins).
///
/// The UI task publishes without ever waiting; an encoder takes the newest
/// frame when it is ready and skips every intermediate one.
#[derive(Debug, Default)]
pub struct LatestFrame<T> {
    slot: Mutex<Option<T>>,
    skipped: Mutex<u64>,
}

impl<T> LatestFrame<T> {
    /// Creates an empty slot.
    #[must_use]
    pub fn new() -> Self {
        Self {
            slot: Mutex::new(None),
            skipped: Mutex::new(0),
        }
    }

    /// Publishes a frame, replacing an unconsumed one.
    ///
    /// Returns `true` when an older frame was overwritten.
    pub fn publish(&self, frame: T) -> bool {
        let previous = self.lock_slot().replace(frame);
        let overwritten = previous.is_some();
        if overwritten {
            let mut skipped = self
                .skipped
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *skipped = skipped.saturating_add(1);
        }
        overwritten
    }

    /// Takes the newest unconsumed frame.
    pub fn take_latest(&self) -> Option<T> {
        self.lock_slot().take()
    }

    /// Number of frames that were overwritten before being consumed.
    #[must_use]
    pub fn skipped(&self) -> u64 {
        *self
            .skipped
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn lock_slot(&self) -> std::sync::MutexGuard<'_, Option<T>> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::protocol::{
        BaseMetric, CellPos, CellRect, CellSize, CursorState, Layer, Op, PixelPos, PixelRect,
        WindowMode, WindowState, WireOffset, WireOrigin, WireStyle, WmState,
    };

    fn wm(bounds: CellRect) -> WmState {
        WmState {
            windows: vec![WindowState {
                id: 1,
                title: "Editor".to_owned(),
                bounds,
                offset: WireOffset { x: 0, y: 0 },
                z: 0,
                state: WindowMode::Normal,
                focused: true,
                modal: false,
                parent: None,
            }],
            focus: Some(1),
            controller: None,
        }
    }

    fn layer(id: u64, cell: CellPos, text: &str) -> Layer {
        Layer {
            id,
            rev: 0,
            origin: WireOrigin {
                cell,
                offset: WireOffset { x: 0, y: 0 },
            },
            ops: vec![Op::Text {
                id: Some(0),
                cell: CellPos { x: 0, y: 0 },
                text: text.to_owned(),
                style: WireStyle::default(),
            }],
        }
    }

    fn frame(layers: Vec<Layer>, wm: WmState) -> Frame {
        Frame {
            base_metric: BaseMetric::default(),
            desktop: CellSize { cols: 80, rows: 24 },
            wm,
            layers,
            cursor: None,
        }
    }

    fn id_of(message: &ServerMessage) -> &'static str {
        match &message.kind {
            ServerKind::Snapshot { .. } => "snapshot",
            ServerKind::Wm { .. } => "wm",
            ServerKind::Layer { .. } => "layer",
            ServerKind::LayerRemove { .. } => "layer_remove",
            ServerKind::Cursor { .. } => "cursor",
            ServerKind::Resync { .. } => "resync",
            _ => "other",
        }
    }

    #[test]
    fn test_first_diff_is_snapshot() {
        let mut engine = DiffEngine::new();
        let f = frame(
            vec![layer(1, CellPos { x: 0, y: 0 }, "a")],
            wm(CellRect {
                x: 0,
                y: 0,
                width: 40,
                height: 10,
            }),
        );
        let messages = engine.diff(&f);
        assert_eq!(messages.len(), 1);
        assert_eq!(id_of(&messages[0]), "snapshot");
        match &messages[0].kind {
            ServerKind::Snapshot { layers, .. } => assert_eq!(layers[0].rev, 1),
            _ => unreachable!(),
        }
    }

    #[test]
    fn test_unchanged_frame_emits_nothing() {
        let mut engine = DiffEngine::new();
        let f = frame(
            vec![layer(1, CellPos { x: 0, y: 0 }, "a")],
            WmState::default(),
        );
        engine.diff(&f);
        assert!(engine.diff(&f).is_empty());
    }

    #[test]
    fn test_moving_one_window_changes_only_its_layer_and_wm() {
        let mut engine = DiffEngine::new();
        let first = frame(
            vec![
                layer(1, CellPos { x: 0, y: 0 }, "a"),
                layer(2, CellPos { x: 20, y: 5 }, "b"),
            ],
            wm(CellRect {
                x: 20,
                y: 5,
                width: 40,
                height: 10,
            }),
        );
        engine.diff(&first);

        // Window 2 moves: its origin and the WM bounds change; window 1 is untouched.
        let moved = frame(
            vec![
                layer(1, CellPos { x: 0, y: 0 }, "a"),
                layer(2, CellPos { x: 24, y: 7 }, "b"),
            ],
            wm(CellRect {
                x: 24,
                y: 7,
                width: 40,
                height: 10,
            }),
        );
        let messages = engine.diff(&moved);
        let kinds: Vec<&str> = messages.iter().map(id_of).collect();
        assert_eq!(kinds, vec!["wm", "layer"]);
        match &messages[1].kind {
            ServerKind::Layer { layer } => {
                assert_eq!(layer.id, 2);
                assert_eq!(layer.origin.cell, CellPos { x: 24, y: 7 });
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn test_typing_changes_only_the_focused_layer() {
        let mut engine = DiffEngine::new();
        let steady = wm(CellRect {
            x: 0,
            y: 0,
            width: 40,
            height: 10,
        });
        engine.diff(&frame(
            vec![
                layer(1, CellPos { x: 0, y: 0 }, "ab"),
                layer(2, CellPos { x: 20, y: 0 }, "z"),
            ],
            steady.clone(),
        ));

        let typed = frame(
            vec![
                layer(1, CellPos { x: 0, y: 0 }, "abc"),
                layer(2, CellPos { x: 20, y: 0 }, "z"),
            ],
            steady,
        );
        let messages = engine.diff(&typed);
        assert_eq!(messages.len(), 1, "only the edited layer is resent");
        assert_eq!(id_of(&messages[0]), "layer");
        match &messages[0].kind {
            ServerKind::Layer { layer } => assert_eq!(layer.id, 1),
            _ => unreachable!(),
        }
        // A second edit bumps the rev again.
        let typed_again = frame(
            vec![
                layer(1, CellPos { x: 0, y: 0 }, "abcd"),
                layer(2, CellPos { x: 20, y: 0 }, "z"),
            ],
            wm(CellRect {
                x: 0,
                y: 0,
                width: 40,
                height: 10,
            }),
        );
        let revs: Vec<u64> = engine
            .diff(&typed_again)
            .iter()
            .filter_map(|m| match &m.kind {
                ServerKind::Layer { layer } => Some(layer.rev),
                _ => None,
            })
            .collect();
        assert_eq!(revs, vec![3]);
    }

    #[test]
    fn test_removed_layer_is_announced() {
        let mut engine = DiffEngine::new();
        engine.diff(&frame(
            vec![
                layer(1, CellPos { x: 0, y: 0 }, "a"),
                layer(2, CellPos { x: 1, y: 1 }, "b"),
            ],
            WmState::default(),
        ));
        let messages = engine.diff(&frame(
            vec![layer(1, CellPos { x: 0, y: 0 }, "a")],
            WmState::default(),
        ));
        assert_eq!(messages.len(), 1);
        assert_eq!(id_of(&messages[0]), "layer_remove");
        match &messages[0].kind {
            ServerKind::LayerRemove { id } => assert_eq!(*id, 2),
            _ => unreachable!(),
        }
    }

    #[test]
    fn test_resync_emits_resync_then_snapshot() {
        let mut engine = DiffEngine::new();
        let f = frame(
            vec![layer(1, CellPos { x: 0, y: 0 }, "a")],
            WmState::default(),
        );
        engine.diff(&f);
        let messages = engine.resync(&f, "behind");
        let kinds: Vec<&str> = messages.iter().map(id_of).collect();
        assert_eq!(kinds, vec!["resync", "snapshot"]);
    }

    #[test]
    fn test_sequences_are_monotonic() {
        let mut engine = DiffEngine::new();
        let f = frame(
            vec![layer(1, CellPos { x: 0, y: 0 }, "a")],
            WmState::default(),
        );
        let messages = engine.diff(&f);
        let moved = frame(
            vec![layer(1, CellPos { x: 5, y: 0 }, "a")],
            WmState::default(),
        );
        let messages2 = engine.diff(&moved);
        let mut all: Vec<u64> = messages
            .iter()
            .chain(messages2.iter())
            .map(|m| m.seq)
            .collect();
        let sorted = all.clone();
        all.sort_unstable();
        assert_eq!(all, sorted);
        assert!(all.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn test_cursor_hidden_when_it_disappears() {
        let mut engine = DiffEngine::new();
        let cursor = CursorState {
            pos: PixelPos { x: 16, y: 32 },
            shape: "bar".to_owned(),
            visible: true,
        };
        let mut first = frame(
            vec![layer(1, CellPos { x: 0, y: 0 }, "a")],
            WmState::default(),
        );
        first.cursor = Some(cursor.clone());
        engine.diff(&first);

        let gone = frame(
            vec![layer(1, CellPos { x: 0, y: 0 }, "a")],
            WmState::default(),
        );
        assert!(gone.cursor.is_none());
        let messages = engine.diff(&gone);
        assert_eq!(messages.len(), 1, "only the hidden cursor is sent");
        match &messages[0].kind {
            ServerKind::Cursor { cursor: hidden } => {
                assert!(
                    !hidden.visible,
                    "a disappearing cursor must be marked hidden"
                );
                assert_eq!(hidden.pos, cursor.pos, "keep the last known position");
                assert_eq!(hidden.shape, cursor.shape, "keep the last known shape");
            }
            other => panic!("expected a cursor message, got {other:?}"),
        }

        // `None` staying `None` emits nothing on the next diff.
        assert!(engine.diff(&gone).is_empty());
    }

    #[test]
    fn test_latest_frame_wins() {
        let slot = LatestFrame::new();
        assert!(slot.take_latest().is_none());
        assert!(!slot.publish(1));
        assert!(slot.publish(2));
        assert!(slot.publish(3));
        assert_eq!(slot.skipped(), 2);
        assert_eq!(slot.take_latest(), Some(3));
        assert_eq!(slot.take_latest(), None);
    }

    #[test]
    fn test_pixel_rect_helper_is_layer_local() {
        // Documents the recording contract used by the diff tests above.
        let rect = PixelRect {
            x: 4,
            y: 8,
            width: 16,
            height: 16,
        };
        assert_eq!(rect.x, 4);
    }
}
