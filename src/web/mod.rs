//! Dual UI support (feature `web`, off by default).
//!
//! The server side of the browser frontend: a [`RecordingCanvas`] that turns
//! semantic draw calls into per-layer display lists, the versioned JSON
//! protocol from `docs/ADR-dual-ui.md`, a per-layer diff engine with
//! latest-frame-wins backpressure, the client-event mapping, and the local
//! axum/WebSocket [`host`] (Stage L: loopback only, bearer token, origin check,
//! controller lease, size/rate limits).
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
pub mod host;
pub mod input;
pub mod protocol;
pub mod recording;
pub mod reference;

pub use diff::{DiffEngine, LatestFrame};
pub use host::{
    current_skin, generate_token, origin_allowed, tokens_equal, WebBridge, WebConfig, WebHost,
    WebHostError, WebInfo,
};
pub use protocol::{
    BaseMetric, ClientMessage, Frame, Layer, Op, ProtocolError, ServerMessage, WmState,
    PROTOCOL_VERSION,
};
pub use recording::RecordingCanvas;
pub use reference::render_frame;
