use std::f64::consts::PI;

use crate::VecResult;
use crate::scene::{Item, PathSeg, Transform};
use crate::svg_path::{charge_segments, ellipse_path, parse_path_data, parse_points, rect_path};

use super::SvgParser;
use super::dom::{Node, Tag};
use super::style::{StyleState, parse_length};

/// Computes the endpoint position and tangent angle (radians) at the start or
/// end of a path, for orienting SVG markers.
pub(super) fn path_endpoint_tangent(segs: &[PathSeg], at_start: bool) -> Option<(f64, f64, f64)> {
    let mut points = Vec::new();
    let mut start = (0.0, 0.0);
    for &seg in segs {
        match seg {
            PathSeg::MoveTo(x, y) => {
                start = (x, y);
                points.push((x, y));
            }
            PathSeg::LineTo(x, y) => points.push((x, y)),
            PathSeg::QuadTo(x1, y1, x, y) => points.extend([(x1, y1), (x, y)]),
            PathSeg::CubicTo(x1, y1, x2, y2, x, y) => {
                points.extend([(x1, y1), (x2, y2), (x, y)]);
            }
            PathSeg::Close => points.push(start),
        }
    }
    if !at_start {
        points.reverse();
    }
    let (&p, rest) = points.split_first()?;
    let near = rest.iter().find(|q| (q.0 - p.0).hypot(q.1 - p.1) > 1e-9)?;
    let (from, to) = if at_start { (&p, near) } else { (near, &p) };
    Some((p.0, p.1, (to.1 - from.1).atan2(to.0 - from.0)))
}

/// Parses a length from its text, the reference of a percentage, and the font size.
pub(super) type LengthParser = fn(&str, f64, f64) -> Option<f64>;

impl Node<'_> {
    pub(super) fn length(
        &self,
        name: &str,
        reference: f64,
        font_size: f64,
        parse: LengthParser,
    ) -> Option<f64> {
        parse(self.attr(name)?, reference, font_size)
    }
}

impl<'a> SvgParser<'a> {
    /// Reads four lengths of `node` that alternate between the x and y axes.
    pub(super) fn axis_lengths(
        &self,
        node: &Node<'_>,
        names: [&str; 4],
        font_size: f64,
        parse: LengthParser,
    ) -> [Option<f64>; 4] {
        let mut axes = [self.viewport_w, self.viewport_h].into_iter().cycle();
        names.map(|name| node.length(name, axes.next()?, font_size, parse))
    }

    pub(super) fn extract_shape_path(
        &mut self,
        node: &Node<'_>,
        font_size: f64,
    ) -> VecResult<Vec<PathSeg>> {
        let (vw, vh) = (self.viewport_w, self.viewport_h);
        let lengths = |names| {
            self.axis_lengths(node, names, font_size, parse_length)
                .map(|len| len.unwrap_or(0.0))
        };
        let text = |name| node.attr(name).unwrap_or("");

        let segs = match node.tag {
            Some(Tag::Rect) => {
                let [x, y, w, h] = lengths(["x", "y", "width", "height"]);
                let rx = node.length("rx", vw, font_size, parse_length);
                let ry = node.length("ry", vh, font_size, parse_length);
                let (rx, ry) = (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0));
                if w > 0.0 && h > 0.0 {
                    let needed = if rx > 0.0 && ry > 0.0 { 10 } else { 5 };
                    charge_segments(&mut self.total_segments, self.limits, needed)?;
                }
                rect_path(x, y, w, h, rx, ry)
            }
            Some(tag @ (Tag::Circle | Tag::Ellipse)) => {
                let [cx, cy, mut rx, mut ry] = lengths(["cx", "cy", "rx", "ry"]);
                if tag == Tag::Circle {
                    let diag = (vw * vw + vh * vh).sqrt() / std::f64::consts::SQRT_2;
                    rx = node
                        .length("r", diag, font_size, parse_length)
                        .unwrap_or(0.0);
                    ry = rx;
                }
                if rx > 0.0 && ry > 0.0 {
                    charge_segments(&mut self.total_segments, self.limits, 6)?;
                }
                ellipse_path(cx, cy, rx, ry)
            }
            Some(Tag::Line) => {
                let [x1, y1, x2, y2] = lengths(["x1", "y1", "x2", "y2"]);
                charge_segments(&mut self.total_segments, self.limits, 2)?;
                vec![PathSeg::MoveTo(x1, y1), PathSeg::LineTo(x2, y2)]
            }
            Some(tag @ (Tag::Polyline | Tag::Polygon)) => {
                let closed = tag == Tag::Polygon;
                parse_points(
                    text("points"),
                    closed,
                    self.limits,
                    &mut self.total_segments,
                )?
            }
            Some(Tag::Path) => parse_path_data(text("d"), self.limits, &mut self.total_segments)?,
            _ => Vec::new(),
        };
        Ok(segs)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "a marker takes its end point and the stroke width, the style and the transform of its parent path"
    )]
    pub(super) fn emit_marker(
        &mut self,
        marker_id: &str,
        endpoint: (f64, f64, f64),
        at_start: bool,
        stroke_width: f64,
        parent_style: &StyleState<'a>,
        parent_xform: Transform,
        depth: usize,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let Some(node) = self.by_id(marker_id).filter(|n| n.is(Tag::Marker)) else {
            return Ok(());
        };
        let (px, py, angle) = endpoint;
        let view_box = node.view_box();
        let number = |name| {
            node.attr(name)
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        let ref_x = number("refX").unwrap_or(0.0);
        let ref_y = number("refY").unwrap_or(0.0);
        let size = |name| number(name).filter(|v| *v > 0.0).unwrap_or(3.0);
        let (mw, mh) = (size("markerWidth"), size("markerHeight"));
        let orient = node.attr("orient").unwrap_or("0").trim();
        let rot = if orient.eq_ignore_ascii_case("auto") {
            angle
        } else if orient.eq_ignore_ascii_case("auto-start-reverse") {
            if at_start { angle + PI } else { angle }
        } else {
            orient.parse::<f64>().unwrap_or(0.0).to_radians()
        };
        let user_space = node
            .attr("markerUnits")
            .is_some_and(|v| v.eq_ignore_ascii_case("userSpaceOnUse"));
        let unit_scale = if user_space { 1.0 } else { stroke_width };
        let (sx, sy) = match view_box {
            Some([_, _, vw, vh]) if vw > 0.0 && vh > 0.0 => {
                ((mw * unit_scale) / vw, (mh * unit_scale) / vh)
            }
            _ => (unit_scale, unit_scale),
        };
        let marker_xform = parent_xform
            .multiply(Transform::translate(px, py))
            .multiply(Transform::rotate(rot))
            .multiply(Transform::scale(sx, sy))
            .multiply(Transform::translate(-ref_x, -ref_y));

        let marker_style = StyleState {
            clip: parent_style.clip.clone(),
            ..StyleState::default()
        };
        for child in self.elements(node) {
            self.visit_element(child, &marker_style, marker_xform, depth + 1, false, items)?;
        }
        Ok(())
    }
}
