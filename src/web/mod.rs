//! Dual UI support (feature `web`, off by default).
//!
//! The server side of the browser frontend: a [`RecordingCanvas`] that turns
//! semantic draw calls into per-layer display lists, the versioned JSON
//! protocol from `docs/ADR-dual-ui.md`, a per-layer diff engine with
//! latest-frame-wins backpressure, and the client-event mapping.
//!
//! Nothing here is part of the default build: `web` is the only feature that
//! enables the serialization dependencies.
//!
//! ```ignore
//! # #[cfg(feature = "web")] {
//! use turbo_tui::web::{diff::DiffEngine, protocol::BaseMetric};
//! let frame = app.record_frame(BaseMetric::default());
//! let messages = DiffEngine::new().diff(&frame);
//! # }
//! ```

pub mod diff;
pub mod input;
pub mod protocol;
pub mod recording;

pub use diff::{DiffEngine, LatestFrame};
pub use protocol::{
    BaseMetric, ClientMessage, Frame, Layer, Op, ProtocolError, ServerMessage, WmState,
    PROTOCOL_VERSION,
};
pub use recording::RecordingCanvas;
