//! Headless reference decoder for the Dual UI display list.
//!
//! Replays a recorded [`Frame`] on a [`Buffer`] through the same cell skin and
//! text fallbacks the terminal uses, so the result can be compared cell by cell
//! with what [`Application::draw`](crate::application::Application::draw) wrote
//! into the terminal buffer. It is the oracle behind the web rendering golden
//! tests: if the recording loses geometry, text or clipping, the decoded buffer
//! diverges from the terminal.
//!
//! This is a *cell* reference renderer, so it matches `CellCanvas`: layer
//! sub-cell pixel offsets snap to the cell grid and bevels are a no-op (the cell
//! skin encodes elevation in styles and glyphs instead).

use std::collections::HashMap;

use crate::canvas::{Canvas, CellCanvas};
use crate::core::{Buffer, Rect};
use crate::data::{ChartSpec, GaugeSpec};
use crate::web::protocol::{BaseMetric, Frame, Layer, Op, PixelRect};

/// Decodes `frame` into a cell buffer of the announced desktop size.
///
/// Non-window layers keep their recording slot (background first, bars and
/// overlays last); window layers are ordered by the authoritative
/// [`WmState`](crate::web::protocol::WmState) `z`, exactly like the browser
/// client.
#[must_use]
pub fn render_frame(frame: &Frame) -> Buffer {
    let area = Rect::new(0, 0, frame.desktop.cols, frame.desktop.rows);
    let mut buffer = Buffer::empty(area);
    {
        let mut canvas = CellCanvas::new(&mut buffer);
        for layer in ordered_layers(frame) {
            apply_layer(&mut canvas, layer, frame.base_metric, area);
        }
    }
    buffer
}

fn ordered_layers(frame: &Frame) -> Vec<&Layer> {
    let mut layers: Vec<&Layer> = frame.layers.iter().collect();
    if frame.wm.windows.len() < 2 {
        return layers;
    }
    let z_of: HashMap<u64, u16> = frame
        .wm
        .windows
        .iter()
        .map(|window| (window.id, window.z))
        .collect();
    let slots: Vec<usize> = (0..layers.len())
        .filter(|index| z_of.contains_key(&layers[*index].id))
        .collect();
    if slots.len() < 2 {
        return layers;
    }
    let mut windows: Vec<&Layer> = slots.iter().map(|index| layers[*index]).collect();
    windows.sort_by_key(|layer| z_of.get(&layer.id).copied().unwrap_or(0));
    for (slot, window) in slots.into_iter().zip(windows) {
        layers[slot] = window;
    }
    layers
}

fn apply_layer(canvas: &mut CellCanvas<'_>, layer: &Layer, metric: BaseMetric, area: Rect) {
    let origin = layer.origin.cell;
    for op in &layer.ops {
        apply_op(canvas, op, origin, metric, area);
    }
}

fn apply_op(
    canvas: &mut CellCanvas<'_>,
    op: &Op,
    origin: crate::web::protocol::CellPos,
    metric: BaseMetric,
    area: Rect,
) {
    match op {
        Op::Text {
            cell, text, style, ..
        }
        | Op::Link {
            cell, text, style, ..
        } => {
            let x = origin.x.saturating_add(cell.x);
            let y = origin.y.saturating_add(cell.y);
            canvas.draw_text(x, y, text, style.clone().into(), area);
        }
        Op::Fill {
            rect, ch, style, ..
        } => {
            let rect = cell_rect(origin, metric, *rect);
            let symbol = ch.chars().next().unwrap_or(' ');
            canvas.fill(rect, symbol, style.clone().into());
        }
        Op::Style { rect, style, .. } => {
            canvas.set_style(cell_rect(origin, metric, *rect), style.clone().into());
        }
        Op::Frame {
            rect, clip, spec, ..
        } => {
            let rect = cell_rect(origin, metric, *rect);
            let spec: crate::canvas::FrameSpec<'_> = spec.into();
            crate::cell_skin::draw_frame(
                canvas,
                rect,
                &spec,
                clip_rect(origin, metric, *clip, area),
            );
        }
        // The cell canvas has no three-dimensional elevation: the historical
        // cell output keeps the bytes of the surrounding fill and text.
        Op::Bevel { .. } => {}
        Op::Gadget {
            rect,
            clip,
            gadget,
            state,
            ..
        } => {
            crate::cell_skin::draw_gadget(
                canvas,
                cell_rect(origin, metric, *rect),
                (*gadget).into(),
                (*state).into(),
                clip_rect(origin, metric, *clip, area),
            );
        }
        Op::Scrollbar {
            rect,
            clip,
            orientation,
            spec,
            ..
        } => {
            crate::cell_skin::draw_scrollbar(
                canvas,
                cell_rect(origin, metric, *rect),
                (*orientation).into(),
                &spec.into(),
                clip_rect(origin, metric, *clip, area),
            );
        }
        Op::Chart {
            rect, clip, spec, ..
        } => {
            let spec: ChartSpec = spec.into();
            crate::chart_text::draw_chart(
                canvas,
                cell_rect(origin, metric, *rect),
                &spec,
                clip_rect(origin, metric, *clip, area),
            );
        }
        Op::Gauge {
            rect, clip, spec, ..
        } => {
            let spec: GaugeSpec = spec.into();
            crate::chart_text::draw_gauge(
                canvas,
                cell_rect(origin, metric, *rect),
                &spec,
                clip_rect(origin, metric, *clip, area),
            );
        }
    }
}

fn cell_rect(origin: crate::web::protocol::CellPos, metric: BaseMetric, rect: PixelRect) -> Rect {
    let (x, width) = cells(rect.x, rect.width, metric.width);
    let (y, height) = cells(rect.y, rect.height, metric.height);
    Rect::new(
        origin.x.saturating_add(x),
        origin.y.saturating_add(y),
        width,
        height,
    )
}

fn cells(offset: u16, length: u16, metric: u16) -> (u16, u16) {
    let metric = metric.max(1);
    // `length` is a whole number of cells by construction; round up so a
    // partly written cell still exists for the reference buffer.
    let cells = u16::try_from(u32::from(length).div_ceil(u32::from(metric))).unwrap_or(u16::MAX);
    (offset / metric, cells)
}

fn clip_rect(
    origin: crate::web::protocol::CellPos,
    metric: BaseMetric,
    clip: Option<PixelRect>,
    fallback: Rect,
) -> Rect {
    clip.map_or(fallback, |clip| cell_rect(origin, metric, clip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Position;
    use crate::web::protocol::{
        BaseMetric, CellPos, CellSize, Frame, Layer, Op, WireOffset, WireOrigin, WireStyle, WmState,
    };

    fn frame(layers: Vec<Layer>) -> Frame {
        Frame {
            base_metric: BaseMetric::default(),
            desktop: CellSize { cols: 20, rows: 5 },
            wm: WmState::default(),
            layers,
            cursor: None,
        }
    }

    fn layer(ops: Vec<Op>) -> Layer {
        Layer {
            id: 1,
            rev: 0,
            origin: WireOrigin {
                cell: CellPos { x: 2, y: 1 },
                offset: WireOffset { x: 0, y: 0 },
            },
            ops,
        }
    }

    #[test]
    fn test_text_is_placed_at_the_layer_origin() {
        let frame = frame(vec![layer(vec![Op::Text {
            id: None,
            cell: CellPos { x: 1, y: 0 },
            text: "Hi".to_owned(),
            style: WireStyle::default(),
        }])]);
        let buffer = render_frame(&frame);
        assert_eq!(buffer.cell(Position::new(3, 1)).unwrap().symbol(), "H");
        assert_eq!(buffer.cell(Position::new(4, 1)).unwrap().symbol(), "i");
    }

    #[test]
    fn test_fill_uses_the_base_metric() {
        let frame = frame(vec![layer(vec![Op::Fill {
            id: None,
            rect: PixelRect {
                x: 8,
                y: 16,
                width: 16,
                height: 32,
            },
            ch: "#".to_owned(),
            style: WireStyle {
                fg: None,
                bg: None,
                attrs: Vec::new(),
            },
        }])]);
        let buffer = render_frame(&frame);
        // Origin (2,1) + (1,1) … 2×2 cells.
        assert_eq!(buffer.cell(Position::new(3, 2)).unwrap().symbol(), "#");
        assert_eq!(buffer.cell(Position::new(4, 3)).unwrap().symbol(), "#");
        assert_eq!(buffer.cell(Position::new(5, 2)).unwrap().symbol(), " ");
    }
}
