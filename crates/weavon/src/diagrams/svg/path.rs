//! Path data of SVG polylines, with rounded corners and crossing bridges.

use super::push_num;

/// Adds the path data of an open polyline. A positive radius turns each
/// corner with a quadratic curve, limited to half of the two segments.
pub(super) fn push_path_data(
    out: &mut String,
    points: &[(f64, f64)],
    radius: f64,
    bridges: &[(f64, f64)],
    bridge_radius: f64,
) {
    if bridges.is_empty() || bridge_radius <= 0.0 {
        push_rounded_path_data(out, points, radius);
        return;
    }
    let Some(&first) = points.first() else {
        return;
    };
    out.push('M');
    push_num(out, first.0);
    out.push(' ');
    push_num(out, first.1);
    let mut drawn = first;
    for index in 1..points.len().saturating_sub(1) {
        let previous = points[index - 1];
        let corner = points[index];
        let next = points[index + 1];
        let (in_x, in_y) = (corner.0 - previous.0, corner.1 - previous.1);
        let (out_x, out_y) = (next.0 - corner.0, next.1 - corner.1);
        let in_len = in_x.hypot(in_y);
        let out_len = out_x.hypot(out_y);
        if radius <= 0.0 || in_len < 1e-9 || out_len < 1e-9 {
            continue;
        }
        if (in_x * out_y - in_y * out_x).abs() / (in_len * out_len) < 0.01 {
            continue;
        }
        let turn = radius.min(in_len / 2.0).min(out_len / 2.0);
        let before = (
            corner.0 - in_x / in_len * turn,
            corner.1 - in_y / in_len * turn,
        );
        let after = (
            corner.0 + out_x / out_len * turn,
            corner.1 + out_y / out_len * turn,
        );
        push_bridged_line(out, drawn, before, bridges, bridge_radius);
        out.push_str(" Q");
        push_num(out, corner.0);
        out.push(' ');
        push_num(out, corner.1);
        out.push(' ');
        push_num(out, after.0);
        out.push(' ');
        push_num(out, after.1);
        drawn = after;
    }
    let last = points[points.len() - 1];
    push_bridged_line(out, drawn, last, bridges, bridge_radius);
}

/// Adds a straight line from `from` to `to` and bends a horizontal line up
/// over a vertical edge at each of `bridges` that lies on it.
pub(super) fn push_bridged_line(
    out: &mut String,
    from: (f64, f64),
    to: (f64, f64),
    bridges: &[(f64, f64)],
    bridge_radius: f64,
) -> (f64, f64) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    if dx.abs() < 1e-9 && dy.abs() < 1e-9 {
        return from;
    }
    if dy.abs() >= 0.05 || dx.abs() < 0.05 || bridge_radius <= 0.0 {
        out.push_str(" L");
        push_num(out, to.0);
        out.push(' ');
        push_num(out, to.1);
        return to;
    }
    let direction = if dx > 0.0 { 1.0 } else { -1.0 };
    let length = dx.abs();
    let mut crossings: Vec<f64> = bridges
        .iter()
        .filter(|&&(_, y)| (y - from.1).abs() < 0.05)
        .filter_map(|&(x, _)| {
            let along = (x - from.0) * direction;
            (along > 0.01 && along < length - 0.01).then_some(x)
        })
        .collect();
    crossings.sort_by(|a, b| ((a - from.0) * direction).total_cmp(&((b - from.0) * direction)));
    let mut cursor = from.0;
    let mut bridged = false;
    for x in crossings {
        let start = x - direction * bridge_radius;
        let end = x + direction * bridge_radius;
        let start_along = (start - from.0) * direction;
        let end_along = (end - from.0) * direction;
        let cursor_along = (cursor - from.0) * direction;
        if start_along < cursor_along + 0.5 || end_along > length - 0.1 {
            continue;
        }
        out.push_str(" L");
        push_num(out, start);
        out.push(' ');
        push_num(out, from.1);
        out.push_str(" A");
        push_num(out, bridge_radius);
        out.push(' ');
        push_num(out, bridge_radius);
        out.push_str(" 0 0 ");
        out.push(if direction > 0.0 { '1' } else { '0' });
        out.push(' ');
        push_num(out, end);
        out.push(' ');
        push_num(out, from.1);
        cursor = end;
        bridged = true;
    }
    if (cursor - to.0).abs() > 1e-9 || !bridged {
        out.push_str(" L");
        push_num(out, to.0);
        out.push(' ');
        push_num(out, to.1);
    }
    to
}

/// Adds the path data of an open polyline without bridges.
pub(super) fn push_rounded_path_data(out: &mut String, points: &[(f64, f64)], radius: f64) {
    let Some(&(first_x, first_y)) = points.first() else {
        return;
    };
    out.push('M');
    push_num(out, first_x);
    out.push(' ');
    push_num(out, first_y);
    let mut drawn = (first_x, first_y);
    for index in 1..points.len().saturating_sub(1) {
        let previous = points[index - 1];
        let corner = points[index];
        let next = points[index + 1];
        let (in_x, in_y) = (corner.0 - previous.0, corner.1 - previous.1);
        let (out_x, out_y) = (next.0 - corner.0, next.1 - corner.1);
        let in_len = in_x.hypot(in_y);
        let out_len = out_x.hypot(out_y);
        if radius <= 0.0 || in_len < 1e-9 || out_len < 1e-9 {
            continue;
        }
        // A nearly straight corner has no visible turn, so keep the line.
        if (in_x * out_y - in_y * out_x).abs() / (in_len * out_len) < 0.01 {
            continue;
        }
        let turn = radius.min(in_len / 2.0).min(out_len / 2.0);
        let before = (
            corner.0 - in_x / in_len * turn,
            corner.1 - in_y / in_len * turn,
        );
        let after = (
            corner.0 + out_x / out_len * turn,
            corner.1 + out_y / out_len * turn,
        );
        out.push_str(" L");
        push_num(out, before.0);
        out.push(' ');
        push_num(out, before.1);
        out.push_str(" Q");
        push_num(out, corner.0);
        out.push(' ');
        push_num(out, corner.1);
        out.push(' ');
        push_num(out, after.0);
        out.push(' ');
        push_num(out, after.1);
        drawn = after;
    }
    let (last_x, last_y) = points[points.len() - 1];
    if (last_x - drawn.0).abs() > 1e-9 || (last_y - drawn.1).abs() > 1e-9 {
        out.push_str(" L");
        push_num(out, last_x);
        out.push(' ');
        push_num(out, last_y);
    }
}

pub(super) fn push_point_list(out: &mut String, points: &[(f64, f64)]) {
    for (i, &(x, y)) in points.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        push_num(out, x);
        out.push(',');
        push_num(out, y);
    }
}
