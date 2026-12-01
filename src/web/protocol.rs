//! Dual UI wire protocol, version 1.
//!
//! Shapes follow `docs/ADR-dual-ui.md`; open points this module settles are
//! recorded in that ADR under "Addendum (#42)". JSON v1, feature `web`.
//!
//! Additive fields introduced by the host (#43), all optional on the wire so
//! older clients keep parsing and older servers keep validating:
//!
//! - `welcome.client`: the connection's own client id (`Option<u64>`), so a
//!   client can tell which controller id is itself.
//! - `snapshot.desktop` and `wm.desktop`: the desktop size in cells
//!   (`Option<CellSize>`), so a client learns the surface size from deltas too.
//!
//! All three use `#[serde(default, skip_serializing_if = "Option::is_none")]`.

use serde::{Deserialize, Serialize};

use crate::canvas::{
    Direction, FrameGadgets, FrameKind, FrameScrollbars, FrameSpec, Gadget, GadgetState,
    Orientation, ScrollHover, ScrollSpec,
};
use crate::core::{Color, Modifier, PixelOffset, Position, Rect, Style};
use crate::data::{
    ChartKind, ChartSpec, GaugeSpec, GaugeStyle, Point, Series, Severity, SparkStyle, Threshold,
};

/// Message-shape version. Incompatible changes bump this and are refused.
pub const PROTOCOL_VERSION: u8 = 1;
/// Payload/skin schema version announced in `welcome`.
pub const SCHEMA_VERSION: u32 = 1;
/// WebSocket subprotocol name.
pub const SUBPROTOCOL: &str = "turbo-tui.v1";
/// Server capabilities announced in `welcome`.
pub const CAPABILITIES: [&str; 2] = ["json", "ops.v1"];

// ── Geometry ────────────────────────────────────────────────────────────────

/// A whole-cell position (layout space).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellPos {
    /// Column.
    pub x: u16,
    /// Row.
    pub y: u16,
}

impl From<Position> for CellPos {
    fn from(p: Position) -> Self {
        Self { x: p.x, y: p.y }
    }
}

impl From<CellPos> for Position {
    fn from(p: CellPos) -> Self {
        Self::new(p.x, p.y)
    }
}

/// A whole-cell rectangle (layout space, WM state).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellRect {
    /// Left column.
    pub x: u16,
    /// Top row.
    pub y: u16,
    /// Width in cells.
    pub width: u16,
    /// Height in cells.
    pub height: u16,
}

impl From<Rect> for CellRect {
    fn from(r: Rect) -> Self {
        Self {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        }
    }
}

impl From<CellRect> for Rect {
    fn from(r: CellRect) -> Self {
        Self::new(r.x, r.y, r.width, r.height)
    }
}

/// A rectangle in layer-local base pixels (surface space).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelRect {
    /// Left edge.
    pub x: u16,
    /// Top edge.
    pub y: u16,
    /// Width.
    pub width: u16,
    /// Height.
    pub height: u16,
}

/// A reference pixel position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelPos {
    /// X in base pixels.
    pub x: u16,
    /// Y in base pixels.
    pub y: u16,
}

/// The session's reference cell size in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseMetric {
    /// Cell width in reference pixels.
    pub width: u16,
    /// Cell height in reference pixels.
    pub height: u16,
}

impl Default for BaseMetric {
    fn default() -> Self {
        // ADR default for a cell-only session.
        Self {
            width: 8,
            height: 16,
        }
    }
}

/// A sub-cell offset in reference pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireOffset {
    /// Horizontal remainder.
    pub x: u16,
    /// Vertical remainder.
    pub y: u16,
}

impl From<PixelOffset> for WireOffset {
    fn from(o: PixelOffset) -> Self {
        Self { x: o.x, y: o.y }
    }
}

impl From<WireOffset> for PixelOffset {
    fn from(o: WireOffset) -> Self {
        Self::new(o.x, o.y)
    }
}

/// A layer origin: cell position plus sub-cell offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireOrigin {
    /// Whole-cell part.
    pub cell: CellPos,
    /// Sub-cell part in reference pixels.
    pub offset: WireOffset,
}

/// Desktop size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellSize {
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
}

// ── Styles ──────────────────────────────────────────────────────────────────

/// A named ANSI colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NamedColor {
    /// ANSI black.
    Black,
    /// ANSI red.
    Red,
    /// ANSI green.
    Green,
    /// ANSI yellow.
    Yellow,
    /// ANSI blue.
    Blue,
    /// ANSI magenta.
    Magenta,
    /// ANSI cyan.
    Cyan,
    /// ANSI gray.
    Gray,
    /// Bright black.
    DarkGray,
    /// Bright red.
    LightRed,
    /// Bright green.
    LightGreen,
    /// Bright yellow.
    LightYellow,
    /// Bright blue.
    LightBlue,
    /// Bright magenta.
    LightMagenta,
    /// Bright cyan.
    LightCyan,
    /// Bright white.
    White,
}

/// A resolved wire colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireColor {
    /// Client default.
    Reset,
    /// A named ANSI colour.
    Named {
        /// Palette slot.
        name: NamedColor,
    },
    /// A 24-bit colour.
    Rgb {
        /// Red.
        r: u8,
        /// Green.
        g: u8,
        /// Blue.
        b: u8,
    },
    /// An 8-bit palette index.
    Indexed {
        /// Index.
        index: u8,
    },
}

impl From<Color> for WireColor {
    fn from(c: Color) -> Self {
        let named = |name| Self::Named { name };
        match c {
            Color::Reset => Self::Reset,
            Color::Black => named(NamedColor::Black),
            Color::Red => named(NamedColor::Red),
            Color::Green => named(NamedColor::Green),
            Color::Yellow => named(NamedColor::Yellow),
            Color::Blue => named(NamedColor::Blue),
            Color::Magenta => named(NamedColor::Magenta),
            Color::Cyan => named(NamedColor::Cyan),
            Color::Gray => named(NamedColor::Gray),
            Color::DarkGray => named(NamedColor::DarkGray),
            Color::LightRed => named(NamedColor::LightRed),
            Color::LightGreen => named(NamedColor::LightGreen),
            Color::LightYellow => named(NamedColor::LightYellow),
            Color::LightBlue => named(NamedColor::LightBlue),
            Color::LightMagenta => named(NamedColor::LightMagenta),
            Color::LightCyan => named(NamedColor::LightCyan),
            Color::White => named(NamedColor::White),
            Color::Rgb(r, g, b) => Self::Rgb { r, g, b },
            Color::Indexed(index) => Self::Indexed { index },
        }
    }
}

impl From<WireColor> for Color {
    fn from(c: WireColor) -> Self {
        match c {
            WireColor::Reset => Self::Reset,
            WireColor::Named { name } => match name {
                NamedColor::Black => Self::Black,
                NamedColor::Red => Self::Red,
                NamedColor::Green => Self::Green,
                NamedColor::Yellow => Self::Yellow,
                NamedColor::Blue => Self::Blue,
                NamedColor::Magenta => Self::Magenta,
                NamedColor::Cyan => Self::Cyan,
                NamedColor::Gray => Self::Gray,
                NamedColor::DarkGray => Self::DarkGray,
                NamedColor::LightRed => Self::LightRed,
                NamedColor::LightGreen => Self::LightGreen,
                NamedColor::LightYellow => Self::LightYellow,
                NamedColor::LightBlue => Self::LightBlue,
                NamedColor::LightMagenta => Self::LightMagenta,
                NamedColor::LightCyan => Self::LightCyan,
                NamedColor::White => Self::White,
            },
            WireColor::Rgb { r, g, b } => Self::Rgb(r, g, b),
            WireColor::Indexed { index } => Self::Indexed(index),
        }
    }
}

/// Modifier bits with their stable wire names.
const MODIFIERS: [(Modifier, &str); 9] = [
    (Modifier::BOLD, "bold"),
    (Modifier::DIM, "dim"),
    (Modifier::ITALIC, "italic"),
    (Modifier::UNDERLINED, "underlined"),
    (Modifier::SLOW_BLINK, "slow_blink"),
    (Modifier::RAPID_BLINK, "rapid_blink"),
    (Modifier::REVERSED, "reversed"),
    (Modifier::HIDDEN, "hidden"),
    (Modifier::CROSSED_OUT, "crossed_out"),
];

/// A resolved text style.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireStyle {
    /// Foreground colour.
    pub fg: Option<WireColor>,
    /// Background colour.
    pub bg: Option<WireColor>,
    /// Modifier names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<String>,
}

impl From<Style> for WireStyle {
    fn from(s: Style) -> Self {
        Self {
            fg: s.fg.map(WireColor::from),
            bg: s.bg.map(WireColor::from),
            attrs: MODIFIERS
                .iter()
                .filter(|(flag, _)| s.add_modifier.contains(*flag))
                .map(|(_, name)| (*name).to_owned())
                .collect(),
        }
    }
}

impl From<WireStyle> for Style {
    fn from(s: WireStyle) -> Self {
        let mut modifier = Modifier::empty();
        for (flag, name) in MODIFIERS {
            if s.attrs.iter().any(|attr| attr == name) {
                modifier.insert(flag);
            }
        }
        Self {
            fg: s.fg.map(Color::from),
            bg: s.bg.map(Color::from),
            underline_color: None,
            add_modifier: modifier,
            sub_modifier: Modifier::empty(),
        }
    }
}

// ── Frame primitives ────────────────────────────────────────────────────────

/// Frame kind on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameKindWire {
    /// Normal window.
    Window,
    /// Dialog.
    Dialog,
    /// Single line.
    Single,
}

impl From<crate::canvas::FrameKind> for FrameKindWire {
    fn from(k: crate::canvas::FrameKind) -> Self {
        match k {
            crate::canvas::FrameKind::Window => Self::Window,
            crate::canvas::FrameKind::Dialog => Self::Dialog,
            crate::canvas::FrameKind::Single => Self::Single,
        }
    }
}

/// Gadget state on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GadgetStateWire {
    /// Normal.
    Normal,
    /// Hover.
    Hover,
    /// Pressed.
    Pressed,
}

impl From<GadgetState> for GadgetStateWire {
    fn from(s: GadgetState) -> Self {
        match s {
            GadgetState::Normal => Self::Normal,
            GadgetState::Hover => Self::Hover,
            GadgetState::Pressed => Self::Pressed,
        }
    }
}

/// Gadget kind on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GadgetWire {
    /// Close.
    Close,
    /// Zoom.
    Zoom,
    /// Minimize.
    Depth,
    /// Resize grip.
    Size,
    /// Arrow.
    Arrow,
}

impl From<Gadget> for GadgetWire {
    fn from(g: Gadget) -> Self {
        match g {
            Gadget::Close => Self::Close,
            Gadget::Zoom => Self::Zoom,
            Gadget::Depth => Self::Depth,
            Gadget::Size => Self::Size,
            Gadget::Arrow(_) => Self::Arrow,
        }
    }
}

/// The semantic frame description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)] // mirrors FrameSpec's independent flags
pub struct FrameSpecWire {
    /// Title.
    pub title: String,
    /// Kind.
    pub kind: FrameKindWire,
    /// Focused.
    pub active: bool,
    /// Dragged.
    pub dragging: bool,
    /// Close state.
    pub close: Option<GadgetStateWire>,
    /// Minimize state.
    pub minimize: Option<GadgetStateWire>,
    /// Maximize state.
    pub maximize: Option<GadgetStateWire>,
    /// Grip state.
    pub resize_grip: Option<GadgetStateWire>,
    /// Vertical scrollbar shown.
    pub scrollbar_vertical: bool,
    /// Horizontal scrollbar shown.
    pub scrollbar_horizontal: bool,
}

impl From<&FrameSpec<'_>> for FrameSpecWire {
    fn from(s: &FrameSpec<'_>) -> Self {
        let g = |state: Option<GadgetState>| state.map(GadgetStateWire::from);
        Self {
            title: s.title.to_owned(),
            kind: s.kind.into(),
            active: s.active,
            dragging: s.dragging,
            close: g(s.gadgets.close),
            minimize: g(s.gadgets.minimize),
            maximize: g(s.gadgets.maximize),
            resize_grip: g(s.gadgets.resize_grip),
            scrollbar_vertical: s.scrollbars.vertical,
            scrollbar_horizontal: s.scrollbars.horizontal,
        }
    }
}

/// A gadget with its server-computed rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GadgetRectWire {
    /// Which gadget.
    pub gadget: GadgetWire,
    /// Layer-local base pixels.
    pub rect: PixelRect,
}

/// Server-computed frame geometry, painted as-is by the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameLayoutWire {
    /// Full frame.
    pub outer: PixelRect,
    /// Title bar.
    pub title_bar: PixelRect,
    /// Title text area.
    pub title_text: PixelRect,
    /// Client area.
    pub client: PixelRect,
    /// Positioned gadgets.
    pub gadgets: Vec<GadgetRectWire>,
    /// Resize grip.
    pub resize_grip: Option<PixelRect>,
    /// Vertical scrollbar.
    pub scrollbar_vertical: Option<PixelRect>,
    /// Horizontal scrollbar.
    pub scrollbar_horizontal: Option<PixelRect>,
}

/// Bevel kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BevelWire {
    /// Raised.
    Raised,
    /// Recessed.
    Recessed,
}

/// Orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrientationWire {
    /// Vertical.
    Vertical,
    /// Horizontal.
    Horizontal,
}

/// Scrollbar hover element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollHoverWire {
    /// None.
    None,
    /// Start arrow.
    Start,
    /// End arrow.
    End,
    /// Track.
    Track,
    /// Thumb.
    Thumb,
}

/// Scrollbar description.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrollSpecWire {
    /// Offset from minimum.
    pub position: i32,
    /// Range.
    pub total: i32,
    /// Visible page.
    pub visible: i32,
    /// Owning window focused.
    pub active: bool,
    /// Hover element.
    pub hover: ScrollHoverWire,
    /// Owning window dragged.
    pub dragging: bool,
}

impl From<&ScrollSpec> for ScrollSpecWire {
    fn from(s: &ScrollSpec) -> Self {
        let hover = match s.hover {
            ScrollHover::None => ScrollHoverWire::None,
            ScrollHover::Start => ScrollHoverWire::Start,
            ScrollHover::End => ScrollHoverWire::End,
            ScrollHover::Track => ScrollHoverWire::Track,
            ScrollHover::Thumb => ScrollHoverWire::Thumb,
        };
        Self {
            position: s.position,
            total: s.total,
            visible: s.visible,
            active: s.active,
            hover,
            dragging: s.dragging,
        }
    }
}

// Reverse conversions are used by the headless reference decoder, which
// replays a recorded frame through the same cell skin as the terminal.

impl From<FrameKindWire> for FrameKind {
    fn from(k: FrameKindWire) -> Self {
        match k {
            FrameKindWire::Window => Self::Window,
            FrameKindWire::Dialog => Self::Dialog,
            FrameKindWire::Single => Self::Single,
        }
    }
}

impl From<GadgetStateWire> for GadgetState {
    fn from(s: GadgetStateWire) -> Self {
        match s {
            GadgetStateWire::Normal => Self::Normal,
            GadgetStateWire::Hover => Self::Hover,
            GadgetStateWire::Pressed => Self::Pressed,
        }
    }
}

impl From<GadgetWire> for Gadget {
    fn from(g: GadgetWire) -> Self {
        match g {
            GadgetWire::Close => Self::Close,
            GadgetWire::Zoom => Self::Zoom,
            GadgetWire::Depth => Self::Depth,
            GadgetWire::Size => Self::Size,
            // The wire carries the arrow glyph without its direction; the cell
            // skin only uses the direction for the glyph shape.
            GadgetWire::Arrow => Self::Arrow(Direction::Up),
        }
    }
}

impl From<OrientationWire> for Orientation {
    fn from(o: OrientationWire) -> Self {
        match o {
            OrientationWire::Vertical => Self::Vertical,
            OrientationWire::Horizontal => Self::Horizontal,
        }
    }
}

impl From<ScrollHoverWire> for ScrollHover {
    fn from(h: ScrollHoverWire) -> Self {
        match h {
            ScrollHoverWire::None => Self::None,
            ScrollHoverWire::Start => Self::Start,
            ScrollHoverWire::End => Self::End,
            ScrollHoverWire::Track => Self::Track,
            ScrollHoverWire::Thumb => Self::Thumb,
        }
    }
}

impl From<&ScrollSpecWire> for ScrollSpec {
    fn from(s: &ScrollSpecWire) -> Self {
        Self {
            position: s.position,
            total: s.total,
            visible: s.visible,
            active: s.active,
            hover: s.hover.into(),
            dragging: s.dragging,
        }
    }
}

impl<'a> From<&'a FrameSpecWire> for FrameSpec<'a> {
    fn from(s: &'a FrameSpecWire) -> Self {
        Self {
            title: &s.title,
            kind: s.kind.into(),
            active: s.active,
            dragging: s.dragging,
            gadgets: FrameGadgets {
                close: s.close.map(GadgetState::from),
                minimize: s.minimize.map(GadgetState::from),
                maximize: s.maximize.map(GadgetState::from),
                resize_grip: s.resize_grip.map(GadgetState::from),
            },
            scrollbars: FrameScrollbars::new(s.scrollbar_vertical, s.scrollbar_horizontal),
        }
    }
}

// ── Data widget payloads ────────────────────────────────────────────────────

/// One sample.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PointData {
    /// X.
    pub x: f64,
    /// Y.
    pub y: f64,
}

/// One series.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeriesData {
    /// Legend label.
    pub label: String,
    /// Palette slot.
    pub palette: usize,
    /// Samples.
    pub points: Vec<PointData>,
}

/// An inclusive range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RangeData {
    /// Lower bound.
    pub min: f64,
    /// Upper bound.
    pub max: f64,
}

/// Severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeverityWire {
    /// Warning.
    Warning,
    /// Critical.
    Critical,
}

impl From<Severity> for SeverityWire {
    fn from(s: Severity) -> Self {
        match s {
            Severity::Warning => Self::Warning,
            Severity::Critical => Self::Critical,
        }
    }
}

impl From<SeverityWire> for Severity {
    fn from(s: SeverityWire) -> Self {
        match s {
            SeverityWire::Warning => Self::Warning,
            SeverityWire::Critical => Self::Critical,
        }
    }
}

/// A threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThresholdData {
    /// Value.
    pub value: f64,
    /// Severity.
    pub severity: SeverityWire,
}

/// Chart kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKindWire {
    /// Line.
    Line,
    /// Bars.
    Bars,
    /// Sparkline.
    Sparkline,
}

impl From<ChartKind> for ChartKindWire {
    fn from(k: ChartKind) -> Self {
        match k {
            ChartKind::Line => Self::Line,
            ChartKind::Bars => Self::Bars,
            ChartKind::Sparkline => Self::Sparkline,
        }
    }
}

impl From<ChartKindWire> for ChartKind {
    fn from(k: ChartKindWire) -> Self {
        match k {
            ChartKindWire::Line => Self::Line,
            ChartKindWire::Bars => Self::Bars,
            ChartKindWire::Sparkline => Self::Sparkline,
        }
    }
}

/// Sparkline style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SparkStyleWire {
    /// Bars.
    Bars,
    /// Line.
    Line,
}

impl From<SparkStyle> for SparkStyleWire {
    fn from(s: SparkStyle) -> Self {
        match s {
            SparkStyle::Bars => Self::Bars,
            SparkStyle::Line => Self::Line,
        }
    }
}

impl From<SparkStyleWire> for SparkStyle {
    fn from(s: SparkStyleWire) -> Self {
        match s {
            SparkStyleWire::Bars => SparkStyle::Bars,
            SparkStyleWire::Line => SparkStyle::Line,
        }
    }
}

/// A chart carried as data, never as rasterised cells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartData {
    /// Kind.
    pub kind: ChartKindWire,
    /// Series.
    pub series: Vec<SeriesData>,
    /// Explicit x range.
    pub x_range: Option<RangeData>,
    /// Explicit y range.
    pub y_range: Option<RangeData>,
    /// Value unit.
    pub unit: String,
    /// X-axis unit.
    pub x_unit: String,
    /// Title.
    pub title: String,
    /// Axes shown.
    pub show_axes: bool,
    /// Legend shown.
    pub show_legend: bool,
    /// Thresholds.
    pub thresholds: Vec<ThresholdData>,
    /// Sparkline style.
    pub spark_style: SparkStyleWire,
}

fn thresholds_to_wire(thresholds: &[Threshold]) -> Vec<ThresholdData> {
    thresholds
        .iter()
        .map(|t| ThresholdData {
            value: t.value,
            severity: t.severity.into(),
        })
        .collect()
}

fn thresholds_from_wire(thresholds: &[ThresholdData]) -> Vec<Threshold> {
    thresholds
        .iter()
        .map(|t| Threshold {
            value: t.value,
            severity: t.severity.into(),
        })
        .collect()
}

impl From<&ChartSpec> for ChartData {
    fn from(s: &ChartSpec) -> Self {
        Self {
            kind: s.kind.into(),
            series: s
                .series
                .iter()
                .map(|series| SeriesData {
                    label: series.label.clone(),
                    palette: series.palette,
                    points: series
                        .points
                        .iter()
                        .map(|p| PointData { x: p.x, y: p.y })
                        .collect(),
                })
                .collect(),
            x_range: s.x_range.map(|(min, max)| RangeData { min, max }),
            y_range: s.y_range.map(|(min, max)| RangeData { min, max }),
            unit: s.unit.clone(),
            x_unit: s.x_unit.clone(),
            title: s.title.clone(),
            show_axes: s.show_axes,
            show_legend: s.show_legend,
            thresholds: thresholds_to_wire(&s.thresholds),
            spark_style: s.spark_style.into(),
        }
    }
}

impl From<&ChartData> for ChartSpec {
    fn from(d: &ChartData) -> Self {
        Self {
            kind: d.kind.into(),
            series: d
                .series
                .iter()
                .map(|s| Series {
                    label: s.label.clone(),
                    palette: s.palette,
                    points: s.points.iter().map(|p| Point::new(p.x, p.y)).collect(),
                })
                .collect(),
            x_range: d.x_range.map(|r| (r.min, r.max)),
            y_range: d.y_range.map(|r| (r.min, r.max)),
            unit: d.unit.clone(),
            x_unit: d.x_unit.clone(),
            title: d.title.clone(),
            show_axes: d.show_axes,
            show_legend: d.show_legend,
            thresholds: thresholds_from_wire(&d.thresholds),
            spark_style: d.spark_style.into(),
        }
    }
}

/// Gauge style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GaugeStyleWire {
    /// Bar.
    Bar,
    /// Barometer.
    Barometer,
}

impl From<GaugeStyle> for GaugeStyleWire {
    fn from(s: GaugeStyle) -> Self {
        match s {
            GaugeStyle::Bar => Self::Bar,
            GaugeStyle::Barometer => Self::Barometer,
        }
    }
}

impl From<GaugeStyleWire> for GaugeStyle {
    fn from(s: GaugeStyleWire) -> Self {
        match s {
            GaugeStyleWire::Bar => GaugeStyle::Bar,
            GaugeStyleWire::Barometer => GaugeStyle::Barometer,
        }
    }
}

/// A gauge carried as data, never as rasterised cells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GaugeData {
    /// Value.
    pub value: f64,
    /// Minimum.
    pub min: f64,
    /// Maximum.
    pub max: f64,
    /// Label.
    pub label: String,
    /// Unit.
    pub unit: String,
    /// Detail.
    pub detail: String,
    /// Style.
    pub style: GaugeStyleWire,
    /// Thresholds.
    pub thresholds: Vec<ThresholdData>,
}

impl From<&GaugeSpec> for GaugeData {
    fn from(s: &GaugeSpec) -> Self {
        Self {
            value: s.value,
            min: s.min,
            max: s.max,
            label: s.label.clone(),
            unit: s.unit.clone(),
            detail: s.detail.clone(),
            style: s.style.into(),
            thresholds: thresholds_to_wire(&s.thresholds),
        }
    }
}

impl From<&GaugeData> for GaugeSpec {
    fn from(d: &GaugeData) -> Self {
        Self {
            value: d.value,
            min: d.min,
            max: d.max,
            label: d.label.clone(),
            unit: d.unit.clone(),
            detail: d.detail.clone(),
            style: d.style.into(),
            thresholds: thresholds_from_wire(&d.thresholds),
        }
    }
}

/// One drawing primitive. Coordinates are layer-local.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// A text run at a layer-local cell origin.
    Text {
        /// Stable primitive id (v2 sub-layer diffs).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Cell origin.
        cell: CellPos,
        /// Clipped text.
        text: String,
        /// Style.
        style: WireStyle,
    },
    /// A hyperlink text run.
    Link {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Cell origin.
        cell: CellPos,
        /// Text.
        text: String,
        /// Style.
        style: WireStyle,
        /// Target URL.
        target: String,
    },
    /// A filled rectangle.
    Fill {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Layer-local base pixels.
        rect: PixelRect,
        /// Fill character.
        ch: String,
        /// Style.
        style: WireStyle,
    },
    /// A style patch over existing glyphs.
    Style {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Layer-local base pixels.
        rect: PixelRect,
        /// Style to merge.
        style: WireStyle,
    },
    /// A semantic frame with its server-computed layout.
    Frame {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Layer-local base pixels.
        rect: PixelRect,
        /// Frame description.
        spec: FrameSpecWire,
        /// Server-computed geometry.
        layout: FrameLayoutWire,
        /// Layer-local base-pixel clip rectangle, when the draw was clipped.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<PixelRect>,
    },
    /// A bevel.
    Bevel {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Layer-local base pixels.
        rect: PixelRect,
        /// Kind.
        bevel: BevelWire,
        /// Layer-local base-pixel clip rectangle, when the draw was clipped.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<PixelRect>,
    },
    /// A standalone gadget.
    Gadget {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Layer-local base pixels.
        rect: PixelRect,
        /// Kind.
        gadget: GadgetWire,
        /// State.
        state: GadgetStateWire,
        /// Layer-local base-pixel clip rectangle, when the draw was clipped.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<PixelRect>,
    },
    /// A scrollbar.
    Scrollbar {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Layer-local base pixels.
        rect: PixelRect,
        /// Orientation.
        orientation: OrientationWire,
        /// Scroll description.
        spec: ScrollSpecWire,
        /// Layer-local base-pixel clip rectangle, when the draw was clipped.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<PixelRect>,
    },
    /// A chart, carried as data.
    Chart {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Layer-local base pixels.
        rect: PixelRect,
        /// Data.
        spec: ChartData,
        /// Layer-local base-pixel clip rectangle, when the draw was clipped.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<PixelRect>,
    },
    /// A gauge, carried as data.
    Gauge {
        /// Stable primitive id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        /// Layer-local base pixels.
        rect: PixelRect,
        /// Data.
        spec: GaugeData,
        /// Layer-local base-pixel clip rectangle, when the draw was clipped.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<PixelRect>,
    },
}

/// One layer: a complete display list for one top-level view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    /// Stable id: the view's `ViewId`.
    pub id: u64,
    /// Content revision.
    pub rev: u64,
    /// Layer origin in session space.
    pub origin: WireOrigin,
    /// Display list.
    pub ops: Vec<Op>,
}

// ── Window manager and cursor ───────────────────────────────────────────────

/// Window display mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    /// Normal.
    Normal,
    /// Minimized.
    Minimized,
    /// Maximized.
    Maximized,
}

/// Authoritative window state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    /// Stable id.
    pub id: u64,
    /// Title.
    pub title: String,
    /// Cell bounds.
    pub bounds: CellRect,
    /// Sub-cell offset.
    pub offset: WireOffset,
    /// Z-order (0 = back).
    pub z: u16,
    /// Display mode.
    pub state: WindowMode,
    /// Focused.
    pub focused: bool,
    /// Modal.
    pub modal: bool,
    /// Parent window.
    pub parent: Option<u64>,
}

/// Authoritative window-manager state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WmState {
    /// Windows, back to front.
    pub windows: Vec<WindowState>,
    /// Focused window id.
    pub focus: Option<u64>,
    /// Controller lease holder.
    pub controller: Option<u64>,
}

/// Cursor state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorState {
    /// Session base pixels.
    pub pos: PixelPos,
    /// Shape name.
    pub shape: String,
    /// Visible.
    pub visible: bool,
}

// ── Client -> server ────────────────────────────────────────────────────────

/// The role a client holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Read-only.
    Viewer,
    /// May send input.
    Controller,
}

/// The session's reference renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RendererKind {
    /// Cell renderer.
    Cell,
    /// Pixel renderer.
    Pixel,
}

/// A pointer: cell plus sub-cell offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pointer {
    /// Session cell.
    pub cell: CellPos,
    /// Sub-cell offset in reference pixels.
    pub offset: WireOffset,
}

impl Pointer {
    /// Converts to a cell position using the #36 snap rule (round half up).
    ///
    /// Sub-cell rounding is a wire helper, not a hit test: the browser already
    /// sends the containing cell, and input mapping uses that cell directly.
    #[must_use]
    pub fn snapped_cell(self, metric: BaseMetric) -> Position {
        let snap = |cell: u16, offset: u16, cell_px: u16| {
            if cell_px == 0 {
                cell
            } else {
                cell.saturating_add((offset + cell_px / 2) / cell_px)
            }
        };
        Position::new(
            snap(self.cell.x, self.offset.x, metric.width),
            snap(self.cell.y, self.offset.y, metric.height),
        )
    }
}

/// Mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    /// Left.
    Left,
    /// Right.
    Right,
    /// Middle.
    Middle,
}

/// Wheel delta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WheelDelta {
    /// Horizontal ticks.
    pub x: i16,
    /// Vertical ticks.
    pub y: i16,
}

/// A key code on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum KeyCodeWire {
    /// A character.
    Char {
        /// The character.
        ch: char,
    },
    /// Enter.
    Enter,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Escape.
    Esc,
    /// Delete.
    Delete,
    /// Insert.
    Insert,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// Up.
    Up,
    /// Down.
    Down,
    /// Left.
    Left,
    /// Right.
    Right,
    /// Function key.
    Function {
        /// 1..=12.
        n: u8,
    },
}

/// One normalized client input event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientInputEvent {
    /// Button pressed.
    PointerDown {
        /// Gesture id.
        interaction: String,
        /// Position.
        pointer: Pointer,
        /// Button.
        button: PointerButton,
        /// Modifiers.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Pointer moved.
    PointerMove {
        /// Gesture id.
        interaction: String,
        /// Position.
        pointer: Pointer,
        /// Buttons held.
        #[serde(default)]
        buttons: Vec<PointerButton>,
        /// Modifiers.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Button released.
    PointerUp {
        /// Gesture id.
        interaction: String,
        /// Position.
        pointer: Pointer,
        /// Button.
        button: PointerButton,
        /// Modifiers.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Wheel scrolled.
    Wheel {
        /// Position.
        pointer: Pointer,
        /// Delta.
        delta: WheelDelta,
        /// Modifiers.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Key pressed.
    Key {
        /// Key code.
        code: KeyCodeWire,
        /// Printable text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// Modifiers.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Clipboard paste.
    Paste {
        /// Text.
        text: String,
    },
}

/// Client message payloads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientKind {
    /// Diagnostics; never layout authority.
    ClientInfo {
        /// Client name.
        name: String,
        /// Viewport in cells.
        viewport: CellSize,
        /// Device pixel ratio.
        dpr: f32,
    },
    /// Normalized input events.
    Input {
        /// Events.
        events: Vec<ClientInputEvent>,
    },
    /// Client window resized (local scaling only).
    Resize {
        /// Viewport in cells.
        viewport: CellSize,
    },
    /// Client lost state.
    ResyncRequest {
        /// Last applied sequence.
        since_seq: u64,
    },
    /// Flow-control hint.
    Ack {
        /// Applied sequence.
        ack: u64,
    },
    /// Liveness probe.
    Ping {
        /// Timestamp.
        t: u64,
    },
}

/// A client -> server message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientMessage {
    /// Protocol version.
    pub protocol: u8,
    /// Per-client sequence.
    pub seq: u64,
    /// Payload.
    #[serde(flatten)]
    pub kind: ClientKind,
}

// ── Server -> client ────────────────────────────────────────────────────────

/// Server message payloads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerKind {
    /// Handshake.
    Welcome {
        /// Payload/skin schema version.
        schema_version: u32,
        /// Session id.
        session: String,
        /// Role granted.
        role: Role,
        /// Capabilities.
        capabilities: Vec<String>,
        /// Reference renderer.
        renderer: RendererKind,
        /// Reference cell metric.
        base_metric: BaseMetric,
        /// Desktop size in cells.
        desktop: CellSize,
        /// Controller lease.
        controller: Option<u64>,
        /// This connection's own client id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client: Option<u64>,
    },
    /// Full state on connect/resync.
    Snapshot {
        /// Skin JSON, when the host provides one.
        skin: Option<serde_json::Value>,
        /// WM state.
        wm: WmState,
        /// All layers.
        layers: Vec<Layer>,
        /// Cursor.
        cursor: Option<CursorState>,
        /// Desktop size in cells (additive, #43).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        desktop: Option<CellSize>,
    },
    /// Full WM state.
    Wm {
        /// Windows, back to front.
        windows: Vec<WindowState>,
        /// Focused id.
        focus: Option<u64>,
        /// Controller lease.
        controller: Option<u64>,
        /// Desktop size in cells (additive, #43).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        desktop: Option<CellSize>,
    },
    /// Full replacement of one layer.
    Layer {
        /// The layer.
        #[serde(flatten)]
        layer: Layer,
    },
    /// A layer disappeared.
    LayerRemove {
        /// Layer id.
        id: u64,
    },
    /// Skin changed.
    Skin {
        /// New skin JSON.
        skin: serde_json::Value,
    },
    /// Cursor moved.
    Cursor {
        /// Cursor state.
        #[serde(flatten)]
        cursor: CursorState,
    },
    /// Controller lease changed.
    Controller {
        /// New holder.
        holder: Option<u64>,
        /// Unix milliseconds.
        since: u64,
    },
    /// Deltas dropped; a snapshot follows.
    Resync {
        /// Reason.
        reason: String,
    },
    /// Protocol/auth/role error.
    Error {
        /// Machine-readable code.
        code: String,
        /// Human-readable message.
        message: String,
        /// Connection ends after this message.
        fatal: bool,
    },
    /// Liveness reply.
    Pong {
        /// Echoed timestamp.
        t: u64,
    },
}

/// A server -> client message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerMessage {
    /// Protocol version.
    pub protocol: u8,
    /// Per-connection sequence.
    pub seq: u64,
    /// Payload.
    #[serde(flatten)]
    pub kind: ServerKind,
}

// ── Envelopes and errors ────────────────────────────────────────────────────

/// A protocol decode error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    /// JSON could not be parsed.
    Malformed(String),
    /// Incompatible message-shape version.
    IncompatibleVersion {
        /// Version the peer announced.
        got: u8,
        /// Version this build speaks.
        expected: u8,
    },
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(message) => write!(f, "malformed message: {message}"),
            Self::IncompatibleVersion { got, expected } => {
                write!(
                    f,
                    "incompatible protocol version {got} (expected {expected})"
                )
            }
        }
    }
}

impl std::error::Error for ProtocolError {}

fn decode_versioned<T>(text: &str) -> Result<T, ProtocolError>
where
    T: serde::de::DeserializeOwned + ProtocolVersioned,
{
    let message: T =
        serde_json::from_str(text).map_err(|e| ProtocolError::Malformed(e.to_string()))?;
    if message.protocol() != PROTOCOL_VERSION {
        return Err(ProtocolError::IncompatibleVersion {
            got: message.protocol(),
            expected: PROTOCOL_VERSION,
        });
    }
    Ok(message)
}

trait ProtocolVersioned {
    fn protocol(&self) -> u8;
}

impl ProtocolVersioned for ServerMessage {
    fn protocol(&self) -> u8 {
        self.protocol
    }
}

impl ProtocolVersioned for ClientMessage {
    fn protocol(&self) -> u8 {
        self.protocol
    }
}

impl ServerMessage {
    /// Creates a message with the current protocol version.
    #[must_use]
    pub fn new(seq: u64, kind: ServerKind) -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            seq,
            kind,
        }
    }

    /// Encodes a JSON text frame.
    ///
    /// # Errors
    /// Returns a [`serde_json::Error`] if the payload cannot be encoded.
    pub fn encode(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Decodes a JSON text frame and checks the protocol version.
    ///
    /// # Errors
    /// Returns [`ProtocolError`] for malformed JSON or a version mismatch.
    pub fn decode(text: &str) -> Result<Self, ProtocolError> {
        decode_versioned(text)
    }
}

impl ClientMessage {
    /// Creates a message with the current protocol version.
    #[must_use]
    pub fn new(seq: u64, kind: ClientKind) -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            seq,
            kind,
        }
    }

    /// Encodes a JSON text frame.
    ///
    /// # Errors
    /// Returns a [`serde_json::Error`] if the payload cannot be encoded.
    pub fn encode(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Decodes a JSON text frame and checks the protocol version.
    ///
    /// # Errors
    /// Returns [`ProtocolError`] for malformed JSON or a version mismatch.
    pub fn decode(text: &str) -> Result<Self, ProtocolError> {
        decode_versioned(text)
    }
}

/// A recorded description of one rendered frame: the diff engine's input and
/// the payload source of `snapshot`.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// Reference metric used for all pixel coordinates.
    pub base_metric: BaseMetric,
    /// Desktop size in cells.
    pub desktop: CellSize,
    /// WM state.
    pub wm: WmState,
    /// Layers in recording order.
    pub layers: Vec<Layer>,
    /// Cursor.
    pub cursor: Option<CursorState>,
}

impl Frame {
    /// Builds the self-contained `snapshot` message for this frame.
    #[must_use]
    pub fn snapshot(&self, seq: u64, skin: Option<serde_json::Value>) -> ServerMessage {
        ServerMessage::new(
            seq,
            ServerKind::Snapshot {
                skin,
                wm: self.wm.clone(),
                layers: self.layers.clone(),
                cursor: self.cursor.clone(),
                desktop: Some(self.desktop),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> WireStyle {
        Style {
            fg: Some(Color::Rgb(0x11, 0x22, 0x33)),
            bg: Some(Color::LightBlue),
            underline_color: None,
            add_modifier: Modifier::BOLD | Modifier::UNDERLINED,
            sub_modifier: Modifier::empty(),
        }
        .into()
    }

    fn chart() -> ChartSpec {
        ChartSpec::line()
            .with_series(vec![
                Series::new("cpu").with_points(vec![Point::new(0.0, 1.5), Point::new(1.0, 2.5)])
            ])
            .with_unit("%")
            .with_title("CPU")
            .with_thresholds(vec![Threshold::new(90.0, Severity::Critical)])
    }

    fn gauge() -> GaugeSpec {
        GaugeSpec::bar(62.0, "MEM")
            .with_detail("5.1/8 GB")
            .with_thresholds(vec![Threshold::new(80.0, Severity::Warning)])
    }

    fn layer() -> Layer {
        Layer {
            id: 17,
            rev: 4,
            origin: WireOrigin {
                cell: CellPos { x: 10, y: 4 },
                offset: WireOffset { x: 3, y: 0 },
            },
            ops: vec![
                Op::Text {
                    id: Some(1),
                    cell: CellPos { x: 1, y: 1 },
                    text: "Hello".to_owned(),
                    style: style(),
                },
                Op::Fill {
                    id: None,
                    rect: PixelRect {
                        x: 0,
                        y: 0,
                        width: 80,
                        height: 16,
                    },
                    ch: " ".to_owned(),
                    style: WireStyle::default(),
                },
                Op::Chart {
                    id: Some(2),
                    rect: PixelRect {
                        x: 0,
                        y: 16,
                        width: 320,
                        height: 160,
                    },
                    spec: (&chart()).into(),
                    clip: None,
                },
                Op::Gauge {
                    id: Some(3),
                    rect: PixelRect {
                        x: 0,
                        y: 200,
                        width: 320,
                        height: 24,
                    },
                    spec: (&gauge()).into(),
                    clip: None,
                },
            ],
        }
    }

    fn wm() -> WmState {
        WmState {
            windows: vec![WindowState {
                id: 17,
                title: "Editor".to_owned(),
                bounds: CellRect {
                    x: 10,
                    y: 4,
                    width: 60,
                    height: 20,
                },
                offset: WireOffset { x: 3, y: 0 },
                z: 3,
                state: WindowMode::Normal,
                focused: true,
                modal: false,
                parent: None,
            }],
            focus: Some(17),
            controller: None,
        }
    }

    #[test]
    fn test_style_roundtrip() {
        let wire: WireStyle = Style {
            fg: Some(Color::Indexed(42)),
            bg: Some(Color::DarkGray),
            underline_color: None,
            add_modifier: Modifier::ITALIC | Modifier::CROSSED_OUT,
            sub_modifier: Modifier::empty(),
        }
        .into();
        let back: Style = wire.clone().into();
        assert_eq!(back.fg, Some(Color::Indexed(42)));
        assert_eq!(back.bg, Some(Color::DarkGray));
        assert!(back.add_modifier.contains(Modifier::ITALIC));
        assert!(back.add_modifier.contains(Modifier::CROSSED_OUT));
        assert!(!back.add_modifier.contains(Modifier::BOLD));
        assert!(serde_json::to_string(&wire)
            .unwrap()
            .contains("\"kind\":\"indexed\""));
    }

    #[test]
    fn test_chart_data_roundtrip() {
        let original = chart();
        let wire: ChartData = (&original).into();
        let back: ChartSpec = (&wire).into();
        assert_eq!(original, back);
        let json = serde_json::to_string(&wire).unwrap();
        assert_eq!(wire, serde_json::from_str::<ChartData>(&json).unwrap());
    }

    #[test]
    fn test_gauge_data_roundtrip() {
        let original = gauge();
        let wire: GaugeData = (&original).into();
        assert_eq!(original, GaugeSpec::from(&wire));
    }

    #[test]
    fn test_snapshot_roundtrip() {
        let wm = wm();
        let layer = layer();
        let frame = Frame {
            base_metric: BaseMetric::default(),
            desktop: CellSize {
                cols: 120,
                rows: 40,
            },
            wm: wm.clone(),
            layers: vec![layer.clone()],
            cursor: Some(CursorState {
                pos: PixelPos { x: 96, y: 48 },
                shape: "bar".to_owned(),
                visible: true,
            }),
        };
        let message = frame.snapshot(1, None);
        let decoded = ServerMessage::decode(&message.encode().unwrap()).unwrap();
        assert_eq!(message, decoded);
        match decoded.kind {
            ServerKind::Snapshot {
                wm: decoded_wm,
                layers,
                ..
            } => {
                assert_eq!(decoded_wm, wm);
                assert_eq!(layers, vec![layer]);
            }
            other => panic!("expected snapshot, got {other:?}"),
        }
    }

    #[test]
    fn test_layer_message_flattens() {
        let message = ServerMessage::new(7, ServerKind::Layer { layer: layer() });
        let json = message.encode().unwrap();
        for needle in [
            "\"type\":\"layer\"",
            "\"id\":17",
            "\"rev\":4",
            "\"origin\"",
            "\"ops\"",
        ] {
            assert!(json.contains(needle), "missing {needle} in {json}");
        }
        assert_eq!(message, ServerMessage::decode(&json).unwrap());
    }

    #[test]
    fn test_client_input_roundtrip() {
        let message = ClientMessage::new(
            3,
            ClientKind::Input {
                events: vec![
                    ClientInputEvent::PointerDown {
                        interaction: "c-1".to_owned(),
                        pointer: Pointer {
                            cell: CellPos { x: 12, y: 5 },
                            offset: WireOffset { x: 3, y: 0 },
                        },
                        button: PointerButton::Left,
                        modifiers: vec!["ctrl".to_owned()],
                    },
                    ClientInputEvent::Key {
                        code: KeyCodeWire::Char { ch: 'a' },
                        text: Some("a".to_owned()),
                        modifiers: Vec::new(),
                    },
                    ClientInputEvent::Paste {
                        text: "hi".to_owned(),
                    },
                ],
            },
        );
        let decoded = ClientMessage::decode(&message.encode().unwrap()).unwrap();
        assert_eq!(message, decoded);
    }

    #[test]
    fn test_welcome_roundtrip() {
        let message = ServerMessage::new(
            0,
            ServerKind::Welcome {
                schema_version: SCHEMA_VERSION,
                session: "session-1".to_owned(),
                role: Role::Viewer,
                capabilities: CAPABILITIES.iter().map(|c| (*c).to_owned()).collect(),
                renderer: RendererKind::Cell,
                base_metric: BaseMetric::default(),
                desktop: CellSize {
                    cols: 120,
                    rows: 40,
                },
                controller: None,
                client: Some(7),
            },
        );
        let text = message.encode().unwrap();
        assert!(text.contains("\"type\":\"welcome\""));
        assert!(text.contains("\"client\":7"));
        assert_eq!(message, ServerMessage::decode(&text).unwrap());
    }

    #[test]
    fn test_additive_optional_fields_default_when_absent() {
        let welcome = r#"{"protocol":1,"seq":0,"type":"welcome","schema_version":1,"session":"s","role":"viewer","capabilities":[],"renderer":"cell","base_metric":{"width":8,"height":16},"desktop":{"cols":80,"rows":24},"controller":null}"#;
        match ServerMessage::decode(welcome).unwrap().kind {
            ServerKind::Welcome { client, .. } => assert_eq!(client, None),
            other => panic!("expected welcome, got {other:?}"),
        }
        let wm =
            r#"{"protocol":1,"seq":2,"type":"wm","windows":[],"focus":null,"controller":null}"#;
        match ServerMessage::decode(wm).unwrap().kind {
            ServerKind::Wm { desktop, .. } => assert_eq!(desktop, None),
            other => panic!("expected wm, got {other:?}"),
        }
        let snapshot = r#"{"protocol":1,"seq":3,"type":"snapshot","skin":null,"wm":{"windows":[],"focus":null,"controller":null},"layers":[],"cursor":null}"#;
        match ServerMessage::decode(snapshot).unwrap().kind {
            ServerKind::Snapshot { desktop, .. } => assert_eq!(desktop, None),
            other => panic!("expected snapshot, got {other:?}"),
        }
    }

    #[test]
    fn test_geometric_ops_default_missing_clip() {
        // An old host that predates the `clip` field must still decode.
        let chart = serde_json::json!({
            "op": "chart",
            "rect": {"x": 0, "y": 0, "width": 80, "height": 16},
            "spec": {
                "kind": "line",
                "series": [],
                "x_range": null,
                "y_range": null,
                "unit": "",
                "x_unit": "",
                "title": "",
                "show_axes": false,
                "show_legend": false,
                "thresholds": [],
                "spark_style": "bars"
            }
        });
        match serde_json::from_value::<Op>(chart).unwrap() {
            Op::Chart { clip, .. } => assert_eq!(clip, None),
            other => panic!("expected a chart op, got {other:?}"),
        }
    }

    #[test]
    fn test_incompatible_version_is_refused() {
        let error =
            ServerMessage::decode(r#"{"protocol":2,"seq":1,"type":"pong","t":0}"#).unwrap_err();
        assert!(matches!(
            error,
            ProtocolError::IncompatibleVersion { got: 2, .. }
        ));
    }

    #[test]
    fn test_malformed_is_reported() {
        assert!(matches!(
            ServerMessage::decode("{not json").unwrap_err(),
            ProtocolError::Malformed(_)
        ));
    }

    #[test]
    fn test_pointer_snap_round_half_up() {
        let pointer = Pointer {
            cell: CellPos { x: 4, y: 2 },
            offset: WireOffset { x: 5, y: 9 },
        };
        // 5 >= 8/2 -> +1, 9 >= 16/2 -> +1
        assert_eq!(
            pointer.snapped_cell(BaseMetric::default()),
            Position::new(5, 3)
        );
        let low = Pointer {
            cell: CellPos { x: 4, y: 2 },
            offset: WireOffset { x: 3, y: 7 },
        };
        assert_eq!(low.snapped_cell(BaseMetric::default()), Position::new(4, 2));
    }
}
