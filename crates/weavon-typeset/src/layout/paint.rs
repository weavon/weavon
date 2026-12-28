use super::super::display::{Cap, PaintOp, Path, Pen, Saved, Segment, Shape};
use super::*;

#[inline(never)]
pub(super) fn fill(out: &mut DisplayList, color: Rgb, x: f64, y: f64, w: f64, h: f64) {
    draw(
        out,
        Pen::fill(color),
        Shape::Rect([x, y, w, h].into()),
        PaintOp::Fill,
    );
}

pub(super) fn stroke_rect(out: &mut DisplayList, color: Rgb, x: f64, y: f64, w: f64, h: f64) {
    stroke_rect_width(out, color, 0.5, x, y, w, h);
}

#[inline(never)]
pub(super) fn stroke_rect_width(
    out: &mut DisplayList,
    color: Rgb,
    width: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) {
    draw(
        out,
        Pen::stroke(color, width),
        Shape::Rect([x, y, w, h].into()),
        PaintOp::Stroke,
    );
}

fn draw(out: &mut DisplayList, pen: Pen, shape: Shape, paint: PaintOp) {
    out.push(DrawOp::Path(Path { pen, shape, paint }));
}

fn stroke_lines(out: &mut DisplayList, pen: Pen, lines: &[[f64; 4]]) {
    let mut segments = Vec::with_capacity(2 * lines.len());
    for &[x1, y1, x2, y2] in lines {
        segments.push(Segment::Move((x1, y1).into()));
        segments.push(Segment::Line((x2, y2).into()));
    }
    draw(out, pen, Shape::Segments(segments), PaintOp::Stroke);
}

#[expect(
    clippy::too_many_arguments,
    reason = "cell border helper takes box geometry and top/bottom flags"
)]
#[inline(never)]
pub(super) fn stroke_cell_edges(
    out: &mut DisplayList,
    color: Rgb,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    top: bool,
    bottom: bool,
) {
    let x2 = x + w;
    let y2 = y + h;
    let mut lines = vec![[x, y, x, y2], [x2, y, x2, y2]];
    if top {
        lines.push([x, y2, x2, y2]);
    }
    if bottom {
        lines.push([x, y, x2, y]);
    }
    stroke_lines(out, Pen::stroke(color, 0.5), &lines);
}

/// Strokes the sides of a box border that have a stroke.
pub(super) fn stroke_box_borders(
    out: &mut DisplayList,
    borders: &[Option<(Rgb, f64)>; 4],
    rect: [f64; 4],
) {
    let edges = borders.map(|border| {
        border.map(|(color, width)| Edge {
            width,
            color,
            space: 0.0,
        })
    });
    stroke_edges(out, &edges, rect, true, true);
}

/// Strokes the Word borders `edges` of a box at `[x, y, w, h]`, with square
/// line ends so that the corners close. `top` and `bottom` say whether to
/// draw those two borders.
pub(super) fn stroke_edges(
    out: &mut DisplayList,
    edges: &[Option<Edge>; 4],
    [x, y, w, h]: [f64; 4],
    top: bool,
    bottom: bool,
) {
    let (x2, y2) = (x + w, y + h);
    let lines = [
        (top, [x, y2, x2, y2]),
        (true, [x2, y2, x2, y]),
        (bottom, [x, y, x2, y]),
        (true, [x, y, x, y2]),
    ];
    let mut drawn = edges
        .iter()
        .zip(lines)
        .filter_map(|(edge, (draw, line))| Some((edge.as_ref().filter(|_| draw)?, line)))
        .peekable();
    if drawn.peek().is_none() {
        return;
    }
    out.push(DrawOp::Save(Saved::Cap(Cap::Square)));
    for (edge, line) in drawn {
        stroke_lines(out, Pen::stroke(edge.color, edge.width), &[line]);
    }
    out.push(DrawOp::Restore);
}

#[inline(never)]
fn rounded_rect([x, y, w, h]: [f64; 4], radius: f64) -> Shape {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = 0.552_284_749_8 * r;
    let x1 = x + w;
    let y1 = y + h;
    let line = |x: f64, y: f64| Segment::Line((x, y).into());
    let curve = |[x1, y1, x2, y2, x, y]: [f64; 6]| {
        Segment::Curve((x1, y1).into(), (x2, y2).into(), (x, y).into())
    };
    Shape::Segments(vec![
        Segment::Move((x + r, y).into()),
        line(x1 - r, y),
        curve([x1 - r + k, y, x1, y + r - k, x1, y + r]),
        line(x1, y1 - r),
        curve([x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1]),
        line(x + r, y1),
        curve([x + r - k, y1, x, y1 - r + k, x, y1 - r]),
        line(x, y + r),
        curve([x, y + r - k, x + r - k, y, x + r, y]),
        Segment::Close,
    ])
}

pub(super) fn fill_rounded_rect(
    out: &mut DisplayList,
    color: Rgb,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
) {
    let shape = rounded_rect([x, y, w, h], radius);
    draw(out, Pen::fill(color), shape, PaintOp::Fill);
}

#[expect(
    clippy::too_many_arguments,
    reason = "rounded rect stroke needs color, width, box and radius"
)]
pub(super) fn stroke_rounded_rect(
    out: &mut DisplayList,
    color: Rgb,
    width: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
) {
    let shape = rounded_rect([x, y, w, h], radius);
    draw(out, Pen::stroke(color, width), shape, PaintOp::Stroke);
}

#[inline(never)]
pub(super) fn line_to(out: &mut DisplayList, color: Rgb, width: f64, x1: f64, y: f64, x2: f64) {
    stroke_lines(out, Pen::stroke(color, width), &[[x1, y, x2, y]]);
}
