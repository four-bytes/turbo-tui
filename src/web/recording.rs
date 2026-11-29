//! `RecordingCanvas` — records semantic drawing ops instead of cells.
//!
//! One [`Layer`] per top-level view: the desktop background, every window, the
//! menu and status bars and every overlay (layer roots announce themselves via
//! [`Canvas::begin_layer`]). Ops are recorded in layer-local base pixels (shape
//! primitives) or layer-local cells (text runs), so a browser at a different
//! resolution can paint them natively. Data widgets record their **data**
//! (`chart`, `gauge`), never rasterised cells.

use std::collections::HashMap;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::canvas::{
    Bevel, Canvas, FrameLayout, FrameSpec, Gadget, GadgetState, Orientation, ScrollSpec,
};
use crate::core::{LayerOrigin, Link, LinkTarget, PixelOffset, Position, Rect, Style};
use crate::view::ViewId;
use crate::web::protocol::{
    BaseMetric, BevelWire, CellPos, CellSize, ChartData, CursorState, Frame, FrameLayoutWire,
    FrameSpecWire, GadgetRectWire, GadgetWire, GaugeData, Layer, Op, OrientationWire, PixelPos,
    PixelRect, ScrollSpecWire, WireOrigin, WireStyle, WmState,
};

/// Layer id used for draws that happen outside any `begin_layer` call.
pub const ROOT_LAYER_ID: u64 = u64::MAX;

struct LayerBuffer {
    id: u64,
    origin: LayerOrigin,
    ops: Vec<Op>,
}

/// A [`Canvas`] that records a per-layer display list.
pub struct RecordingCanvas {
    area: Rect,
    base_metric: BaseMetric,
    layers: Vec<LayerBuffer>,
    index: HashMap<u64, usize>,
    current: Option<usize>,
    cursor: Option<Position>,
    next_op_id: u32,
}

impl RecordingCanvas {
    /// Creates a recorder for a `cells`-sized desktop at `base_metric`.
    #[must_use]
    pub fn new(cells: Rect, base_metric: BaseMetric) -> Self {
        Self {
            area: cells,
            base_metric,
            layers: Vec::new(),
            index: HashMap::new(),
            current: None,
            cursor: None,
            next_op_id: 0,
        }
    }

    /// The reference metric of this recorder.
    #[must_use]
    pub fn base_metric(&self) -> BaseMetric {
        self.base_metric
    }

    /// Converts a completed recording into a [`Frame`].
    ///
    /// `cursor` is the absolute cell position returned by
    /// [`Application::draw`](crate::application::Application::draw); it is
    /// converted to session base pixels here.
    #[must_use]
    pub fn finish(mut self, wm: WmState, cursor: Option<Position>) -> Frame {
        let cursor = cursor.map(|pos| CursorState {
            pos: PixelPos {
                x: pos.x.saturating_mul(self.base_metric.width),
                y: pos.y.saturating_mul(self.base_metric.height),
            },
            shape: "bar".to_owned(),
            visible: true,
        });
        let layers = self
            .layers
            .drain(..)
            .map(|buffer| Layer {
                id: buffer.id,
                // Revisions are assigned by the diff engine when a layer is
                // actually sent, so an unsent change never bumps a client's rev.
                rev: 0,
                origin: WireOrigin {
                    cell: CellPos::from(buffer.origin.cell),
                    offset: buffer.origin.offset.into(),
                },
                ops: buffer.ops,
            })
            .collect();
        Frame {
            base_metric: self.base_metric,
            desktop: CellSize {
                cols: self.area.width,
                rows: self.area.height,
            },
            wm,
            layers,
            cursor,
        }
    }

    fn next_id(&mut self) -> u32 {
        let id = self.next_op_id;
        self.next_op_id = self.next_op_id.wrapping_add(1);
        id
    }

    fn layer_index(&mut self) -> usize {
        if let Some(index) = self.current {
            return index;
        }
        *self.ensure_layer(
            ROOT_LAYER_ID,
            LayerOrigin::new(self.area.as_position(), PixelOffset::ZERO),
        )
    }

    fn ensure_layer(&mut self, id: u64, origin: LayerOrigin) -> &mut usize {
        if self.index.contains_key(&id) {
            return self.index.get_mut(&id).expect("index entry exists");
        }
        let index = self.layers.len();
        self.layers.push(LayerBuffer {
            id,
            origin,
            ops: Vec::new(),
        });
        self.index.insert(id, index);
        self.current = Some(index);
        self.index.get_mut(&id).expect("just inserted")
    }

    fn layer(&mut self) -> &mut LayerBuffer {
        let index = self.layer_index();
        &mut self.layers[index]
    }

    /// Layer-local base-pixel rectangle (`cell - origin.cell`, then × metric).
    fn pixel_rect(&self, rect: Rect) -> PixelRect {
        let origin = self
            .current
            .and_then(|index| self.layers.get(index))
            .map_or(self.area.as_position(), |layer| layer.origin.cell);
        let scale = |cell: u16, origin: u16, metric: u16| -> u16 {
            let cells = u32::from(cell.saturating_sub(origin));
            let px = cells.saturating_mul(u32::from(metric));
            u16::try_from(px).unwrap_or(u16::MAX)
        };
        let m = self.base_metric;
        PixelRect {
            x: scale(rect.x, origin.x, m.width),
            y: scale(rect.y, origin.y, m.height),
            width: u16::try_from(u32::from(rect.width).saturating_mul(u32::from(m.width)))
                .unwrap_or(u16::MAX),
            height: u16::try_from(u32::from(rect.height).saturating_mul(u32::from(m.height)))
                .unwrap_or(u16::MAX),
        }
    }

    /// Clips a text run to `clip` the way the cell backend does: wide clusters
    /// that would cross an edge are dropped, control characters are skipped.
    ///
    /// Returns the first visible column and the surviving text.
    fn clipped_text(x: u16, y: u16, text: &str, clip: Rect) -> Option<(u16, String)> {
        if y < clip.y || y >= clip.bottom() || clip.width == 0 {
            return None;
        }
        let mut col = x;
        let mut start = None;
        let mut out = String::new();
        for grapheme in text.graphemes(true) {
            if col >= clip.right() {
                break;
            }
            if grapheme.chars().any(char::is_control) {
                continue;
            }
            let width = u16::try_from(grapheme.width()).unwrap_or(u16::MAX);
            if width == 0 {
                continue;
            }
            if col >= clip.x && col.saturating_add(width) <= clip.right() {
                if start.is_none() {
                    start = Some(col);
                }
                out.push_str(grapheme);
            }
            col = col.saturating_add(width);
        }
        start.map(|start| (start, out))
    }

    fn push_text(&mut self, x: u16, y: u16, text: &str, style: Style, clip: Rect) {
        let Some((start, text)) = Self::clipped_text(x, y, text, clip) else {
            return;
        };
        let origin = self.layer_origin();
        let cell = CellPos {
            x: start.saturating_sub(origin.cell.x),
            y: y.saturating_sub(origin.cell.y),
        };
        let style = WireStyle::from(style);
        let id = Some(self.next_id());
        self.layer().ops.push(Op::Text {
            id,
            cell,
            text,
            style,
        });
    }

    fn layer_origin(&self) -> LayerOrigin {
        self.current
            .and_then(|index| self.layers.get(index))
            .map_or(
                LayerOrigin::new(self.area.as_position(), PixelOffset::ZERO),
                |layer| layer.origin,
            )
    }

    fn intersects(rect: Rect, clip: Rect) -> bool {
        let intersection = rect.intersection(clip);
        intersection.width > 0 && intersection.height > 0
    }
}

impl Canvas for RecordingCanvas {
    fn metric(&self) -> (u16, u16) {
        (self.base_metric.width, self.base_metric.height)
    }

    fn supports_subcell(&self) -> bool {
        true
    }

    fn requires_full_frame(&self) -> bool {
        true
    }

    fn area(&self) -> Rect {
        self.area
    }

    fn begin_layer(&mut self, id: ViewId, origin: LayerOrigin) {
        let index = self.ensure_layer(id.as_usize() as u64, origin);
        self.current = Some(*index);
    }

    fn end_layer(&mut self) {
        self.current = None;
    }

    fn draw_text(&mut self, x: u16, y: u16, text: &str, style: Style, clip: Rect) {
        self.push_text(x, y, text, style, clip);
    }

    fn draw_text_link(
        &mut self,
        x: u16,
        y: u16,
        text: &str,
        style: Style,
        link: &Link,
        clip: Rect,
    ) {
        let Some((start, text)) = Self::clipped_text(x, y, text, clip) else {
            return;
        };
        let origin = self.layer_origin();
        let cell = CellPos {
            x: start.saturating_sub(origin.cell.x),
            y: y.saturating_sub(origin.cell.y),
        };
        let id = Some(self.next_id());
        self.layer().ops.push(Op::Link {
            id,
            cell,
            text,
            style: style.into(),
            target: match &link.target {
                LinkTarget::Url(url) => url.clone(),
                other => other.to_string(),
            },
        });
    }

    fn put_char(&mut self, x: u16, y: u16, ch: char, style: Style, clip: Rect) {
        let mut buffer = [0u8; 4];
        self.push_text(x, y, ch.encode_utf8(&mut buffer), style, clip);
    }

    fn put_symbol(&mut self, x: u16, y: u16, symbol: &str, style: Style, clip: Rect) {
        self.push_text(x, y, symbol, style, clip);
    }

    fn fill(&mut self, rect: Rect, ch: char, style: Style) {
        let area = rect.intersection(self.area);
        if area.width == 0 || area.height == 0 {
            return;
        }
        let id = Some(self.next_id());
        let pixel = self.pixel_rect(area);
        self.layer().ops.push(Op::Fill {
            id,
            rect: pixel,
            ch: ch.to_string(),
            style: style.into(),
        });
    }

    fn set_style(&mut self, rect: Rect, style: Style) {
        let area = rect.intersection(self.area);
        if area.width == 0 || area.height == 0 {
            return;
        }
        let id = Some(self.next_id());
        let pixel = self.pixel_rect(area);
        self.layer().ops.push(Op::Style {
            id,
            rect: pixel,
            style: style.into(),
        });
    }

    fn set_cursor(&mut self, pos: Option<Position>) {
        self.cursor = pos;
    }

    fn draw_frame(&mut self, rect: Rect, spec: &FrameSpec<'_>, clip: Rect) {
        if rect.width < 2 || rect.height < 1 || !Self::intersects(rect, clip) {
            return;
        }
        let cell_layout = crate::cell_skin::frame_layout(rect, spec);
        let layout = self.layout_to_wire(&cell_layout);
        let id = Some(self.next_id());
        let pixel = self.pixel_rect(rect);
        let visible = rect.intersection(clip);
        let clip = (visible != rect).then(|| self.pixel_rect(visible));
        self.layer().ops.push(Op::Frame {
            id,
            rect: pixel,
            clip,
            spec: FrameSpecWire::from(spec),
            layout,
        });
    }

    fn draw_bevel(&mut self, rect: Rect, bevel: Bevel, clip: Rect) {
        if !Self::intersects(rect, clip) {
            return;
        }
        let id = Some(self.next_id());
        let pixel = self.pixel_rect(rect);
        let visible = rect.intersection(clip);
        let clip = (visible != rect).then(|| self.pixel_rect(visible));
        self.layer().ops.push(Op::Bevel {
            id,
            rect: pixel,
            clip,
            bevel: match bevel {
                Bevel::Raised => BevelWire::Raised,
                Bevel::Recessed => BevelWire::Recessed,
            },
        });
    }

    fn draw_gadget(&mut self, rect: Rect, gadget: Gadget, state: GadgetState, clip: Rect) {
        if !Self::intersects(rect, clip) {
            return;
        }
        let id = Some(self.next_id());
        let pixel = self.pixel_rect(rect);
        let visible = rect.intersection(clip);
        let clip = (visible != rect).then(|| self.pixel_rect(visible));
        self.layer().ops.push(Op::Gadget {
            id,
            rect: pixel,
            clip,
            gadget: gadget.into(),
            state: state.into(),
        });
    }

    fn draw_scrollbar(
        &mut self,
        rect: Rect,
        orientation: Orientation,
        spec: &ScrollSpec,
        clip: Rect,
    ) {
        if !Self::intersects(rect, clip) {
            return;
        }
        let id = Some(self.next_id());
        let pixel = self.pixel_rect(rect);
        let visible = rect.intersection(clip);
        let clip = (visible != rect).then(|| self.pixel_rect(visible));
        self.layer().ops.push(Op::Scrollbar {
            id,
            rect: pixel,
            clip,
            orientation: match orientation {
                Orientation::Vertical => OrientationWire::Vertical,
                Orientation::Horizontal => OrientationWire::Horizontal,
            },
            spec: ScrollSpecWire::from(spec),
        });
    }

    fn draw_chart(&mut self, rect: Rect, spec: &crate::data::ChartSpec, clip: Rect) {
        if !Self::intersects(rect, clip) {
            return;
        }
        let id = Some(self.next_id());
        let pixel = self.pixel_rect(rect);
        let visible = rect.intersection(clip);
        let clip = (visible != rect).then(|| self.pixel_rect(visible));
        self.layer().ops.push(Op::Chart {
            id,
            rect: pixel,
            clip,
            spec: ChartData::from(spec),
        });
    }

    fn draw_gauge(&mut self, rect: Rect, spec: &crate::data::GaugeSpec, clip: Rect) {
        if !Self::intersects(rect, clip) {
            return;
        }
        let id = Some(self.next_id());
        let pixel = self.pixel_rect(rect);
        let visible = rect.intersection(clip);
        let clip = (visible != rect).then(|| self.pixel_rect(visible));
        self.layer().ops.push(Op::Gauge {
            id,
            rect: pixel,
            clip,
            spec: GaugeData::from(spec),
        });
    }
}

impl RecordingCanvas {
    fn layout_to_wire(&self, layout: &FrameLayout) -> FrameLayoutWire {
        let rect = |r: Rect| self.pixel_rect(r);
        FrameLayoutWire {
            outer: rect(layout.outer),
            title_bar: rect(layout.title_bar),
            title_text: rect(layout.title_text),
            client: rect(layout.client),
            gadgets: layout
                .gadgets
                .iter()
                .map(|(gadget, rect)| GadgetRectWire {
                    gadget: GadgetWire::from(*gadget),
                    rect: self.pixel_rect(*rect),
                })
                .collect(),
            resize_grip: layout.resize_grip.map(rect),
            scrollbar_vertical: layout.scrollbars[0].map(rect),
            scrollbar_horizontal: layout.scrollbars[1].map(rect),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Style;

    fn canvas() -> RecordingCanvas {
        RecordingCanvas::new(Rect::new(0, 0, 80, 24), BaseMetric::default())
    }

    #[test]
    fn test_records_text_in_layer_local_cells() {
        let mut canvas = canvas();
        canvas.begin_layer(
            ViewId::new(),
            LayerOrigin::new(Position::new(10, 4), PixelOffset::ZERO),
        );
        canvas.draw_text(11, 5, "Hi", Style::default(), Rect::new(10, 4, 60, 20));
        canvas.end_layer();
        let frame = canvas.finish(WmState::default(), None);
        assert_eq!(frame.layers.len(), 1);
        match &frame.layers[0].ops[0] {
            Op::Text { cell, text, .. } => {
                assert_eq!(*cell, CellPos { x: 1, y: 1 });
                assert_eq!(text, "Hi");
            }
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn test_shape_ops_are_base_pixels() {
        let mut canvas = canvas();
        canvas.begin_layer(
            ViewId::new(),
            LayerOrigin::new(Position::new(2, 1), PixelOffset::ZERO),
        );
        canvas.fill(Rect::new(3, 2, 2, 1), ' ', Style::default());
        canvas.end_layer();
        let frame = canvas.finish(WmState::default(), None);
        match &frame.layers[0].ops[0] {
            Op::Fill { rect, .. } => {
                assert_eq!(rect.x, 8);
                assert_eq!(rect.y, 16);
                assert_eq!(rect.width, 16);
                assert_eq!(rect.height, 16);
            }
            other => panic!("expected fill, got {other:?}"),
        }
    }

    #[test]
    fn test_chart_records_data_not_cells() {
        let mut canvas = canvas();
        canvas.begin_layer(
            ViewId::new(),
            LayerOrigin::new(Position::new(0, 0), PixelOffset::ZERO),
        );
        let spec = crate::data::ChartSpec::line()
            .with_series(vec![crate::data::Series::new("cpu")
                .with_points(vec![crate::data::Point::new(0.0, 1.0)])]);
        canvas.draw_chart(Rect::new(0, 0, 40, 10), &spec, Rect::new(0, 0, 80, 24));
        canvas.end_layer();
        let frame = canvas.finish(WmState::default(), None);
        match &frame.layers[0].ops[0] {
            Op::Chart { spec, .. } => {
                assert_eq!(spec.series[0].points.len(), 1);
            }
            other => panic!("expected chart, got {other:?}"),
        }
    }

    #[test]
    fn test_text_clipped_to_clip_rect() {
        let mut canvas = canvas();
        canvas.begin_layer(
            ViewId::new(),
            LayerOrigin::new(Position::new(0, 0), PixelOffset::ZERO),
        );
        canvas.draw_text(0, 0, "hello", Style::default(), Rect::new(2, 0, 3, 1));
        canvas.end_layer();
        let frame = canvas.finish(WmState::default(), None);
        match &frame.layers[0].ops[0] {
            Op::Text { cell, text, .. } => {
                assert_eq!(*cell, CellPos { x: 2, y: 0 });
                assert_eq!(text, "llo");
            }
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn test_draw_outside_clip_is_dropped() {
        let mut canvas = canvas();
        canvas.begin_layer(
            ViewId::new(),
            LayerOrigin::new(Position::new(0, 0), PixelOffset::ZERO),
        );
        canvas.draw_text(0, 0, "x", Style::default(), Rect::new(10, 10, 5, 5));
        canvas.draw_bevel(
            Rect::new(0, 0, 4, 4),
            Bevel::Raised,
            Rect::new(10, 10, 5, 5),
        );
        canvas.end_layer();
        let frame = canvas.finish(WmState::default(), None);
        assert!(frame.layers[0].ops.is_empty());
    }

    #[test]
    fn test_requires_full_frame() {
        assert!(canvas().requires_full_frame());
        assert!(canvas().supports_subcell());
    }

    #[test]
    fn test_shape_ops_carry_the_clip_rect() {
        let mut canvas = canvas();
        canvas.begin_layer(
            ViewId::new(),
            LayerOrigin::new(Position::new(10, 4), PixelOffset::ZERO),
        );
        let spec = crate::data::ChartSpec::line();
        // 40×10 cells at (12,5), clipped to a 20×8 window at (10,4): the wire
        // op must keep the full rect for geometry and the clipped rect for
        // drawing, otherwise the browser paints past the window.
        canvas.draw_chart(Rect::new(12, 5, 40, 10), &spec, Rect::new(10, 4, 20, 8));
        canvas.end_layer();
        let frame = canvas.finish(WmState::default(), None);
        match &frame.layers[0].ops[0] {
            Op::Chart {
                rect,
                clip: Some(clip),
                ..
            } => {
                assert!(clip.width < rect.width, "clip must narrow the chart");
                assert!(clip.height < rect.height, "clip must shorten the chart");
            }
            other => panic!("expected a clipped chart, got {other:?}"),
        }
    }
}
