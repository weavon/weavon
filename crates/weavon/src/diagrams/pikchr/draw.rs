//! Writes the finished objects of a Pikchr drawing as SVG.

use super::Parser;
use super::shape::{Class, Edge, Justify, Metrics, Object, Point, arc_center, between, sub};
use super::value::color_text;
use crate::diagrams::chart::push_arc;
use crate::diagrams::graph::draw_cylinder;
use crate::diagrams::svg::{
    Anchor, MAX_CANVAS, Paint, Svg, TextPaint, num, push_command, push_polyline,
};
use crate::diagrams::theme::Theme;
use weavon_ast::SortColdFn as _;

const MAX_SCALE: f64 = 1_000_000.0;

struct Canvas {
    svg: Svg,
    metrics: Metrics,
    /// The length and the half width of an arrowhead in pixels.
    head: (f64, f64),
}

/// The colors and the border of one object.
struct Ink {
    stroke: String,
    fill: String,
    width: f64,
    dashes: Option<String>,
}

impl Ink {
    fn stroke_width(&self) -> crate::StrResult<String> {
        if self.width <= MAX_CANVAS {
            Ok(num(self.width))
        } else {
            Err(cold!("a border is wider than 16384 pixels (the size limit)").into())
        }
    }
}

pub(super) fn draw(parser: &Parser<'_>, ids: &str, theme: Theme) -> crate::StrResult<String> {
    if parser.variable("scale") > MAX_SCALE {
        return Err(cold!("'scale' is larger than 1000000 (the size limit)").into());
    }
    let metrics = parser.metrics();
    let pixels = metrics.pixels;
    let mut canvas = Canvas {
        svg: Svg::new(ids, theme),
        metrics,
        head: (
            parser.variable("arrowht").max(0.0) * pixels,
            parser.variable("arrowwid").max(0.0) * pixels / 2.0,
        ),
    };
    let mut order: Vec<&Object> = parser.objects.iter().collect();
    order.sort_cold_fn(|a, b| a.layer.cmp(&b.layer));
    for object in order {
        parser.budget.step()?;
        canvas.object(object)?;
    }
    let sides = ["leftmargin", "topmargin", "rightmargin", "bottommargin"];
    let margin = parser.variable("margin");
    canvas
        .svg
        .pad(sides.map(|side| (margin + parser.variable(side)).max(0.0) * pixels));
    canvas.svg.finish("Pikchr diagram")
}

impl Canvas {
    fn point(&self, (x, y): Point) -> Point {
        (x * self.metrics.pixels, -y * self.metrics.pixels)
    }

    fn object(&mut self, object: &Object) -> crate::StrResult<()> {
        if !matches!(object.class, Class::Block | Class::Place) {
            let ink = self.ink(object);
            if object.class.is_line() {
                if !object.invisible {
                    self.line(object, &ink)?;
                }
            } else {
                self.block(object, &ink)?;
            }
        }
        self.labels(object);
        Ok(())
    }

    fn ink(&self, object: &Object) -> Ink {
        let pixels = self.metrics.pixels;
        let none = || "none".to_owned();
        let theme = self.svg.theme();
        let width = object.thickness * pixels;
        let stroke = color_text(object.color, theme.ink)
            .filter(|_| !object.invisible && width > 0.0)
            .unwrap_or_else(none);
        let fill = color_text(object.fill, theme.ink);
        let dashes = if object.dashed > 0.0 {
            Some([object.dashed * pixels; 2])
        } else if object.dotted > 0.0 {
            Some([width, object.dotted * pixels])
        } else {
            None
        };
        Ink {
            fill: match fill {
                Some(fill) => fill,
                None if object.class == Class::Dot => stroke.clone(),
                None => none(),
            },
            stroke,
            width,
            // A viewer does not show a dot of zero pixels.
            dashes: dashes.map(|dashes| {
                dashes
                    .map(|dash| num(dash.clamp(0.5, MAX_CANVAS)))
                    .join(" ")
            }),
        }
    }

    fn block(&mut self, object: &Object, ink: &Ink) -> crate::StrResult<()> {
        let pixels = self.metrics.pixels;
        let (width, height) = (object.width * pixels, object.height * pixels);
        let (x, y) = self.point(object.center);
        let (left, top) = (x - width / 2.0, y - height / 2.0);
        let svg = &mut self.svg;
        svg.include_box(left, top, width, height);
        if object.class == Class::Text || ink.stroke == "none" && ink.fill == "none" {
            return Ok(());
        }
        let stroke_width = ink.stroke_width()?;
        let paint = Paint {
            stroke: Some(&ink.stroke),
            stroke_width: Some(&stroke_width),
            dasharray: ink.dashes.as_deref(),
            opacity: None,
        };
        let fill = ink.fill.as_str();
        match object.class {
            Class::Circle | Class::Ellipse | Class::Dot => {
                svg.ellipse_painted(x, y, width / 2.0, height / 2.0, fill, paint);
            }
            Class::Box | Class::Oval => {
                let corner = object.corner() * pixels;
                svg.rect_painted(left, top, width, height, corner, fill, paint, false);
            }
            Class::Diamond => svg.polygon_painted(
                &[(x, top), (left + width, y), (x, top + height), (left, y)],
                fill,
                paint,
            ),
            Class::Cylinder => {
                let rim = object.rim() * pixels;
                draw_cylinder(svg, (left, top, width, height), rim, fill, paint);
            }
            Class::File => {
                let fold = object.fold() * pixels;
                let (right, bottom) = (left + width, top + height);
                let corner = [(right - fold, top), (right, top + fold)];
                let outline = [
                    (left, top),
                    corner[0],
                    corner[1],
                    (right, bottom),
                    (left, bottom),
                ];
                svg.polygon_painted(&outline, fill, paint);
                let mut crease = String::new();
                let inner = (right - fold, top + fold);
                push_polyline(&mut crease, &[corner[0], inner, corner[1]], 0.0);
                svg.raw_path(&crease, "none", paint, (left, top, width, height));
            }
            Class::Text | Class::Block | Class::Place => {}
            Class::Arc | Class::Arrow | Class::Line | Class::Move | Class::Spline => {}
        }
        Ok(())
    }

    /// Draws a line object with its arrowheads.
    fn line(&mut self, object: &Object, ink: &Ink) -> crate::StrResult<()> {
        let mut points: Vec<Point> = object.path.iter().map(|&p| self.point(p)).collect();
        for &(x, y) in &points {
            self.svg.require_in_range(x);
            self.svg.require_in_range(y);
        }
        points.dedup();
        if points.len() < 2 {
            return Ok(());
        }
        let stroke_width = ink.stroke_width()?;
        let paint = Paint {
            stroke: Some(&ink.stroke),
            stroke_width: Some(&stroke_width),
            dasharray: ink.dashes.as_deref(),
            opacity: None,
        };
        let pixels = self.metrics.pixels;
        let bounds = |points: &[Point]| {
            let first = points.first().copied().unwrap_or_default();
            let fold = |low: Point, &(x, y): &Point| (low.0.min(x), low.1.min(y));
            let low = points.iter().fold(first, fold);
            let high = points
                .iter()
                .fold(first, |high, &(x, y)| (high.0.max(x), high.1.max(y)));
            (low.0, low.1, high.0 - low.0, high.1 - low.1)
        };
        let mut data = String::new();
        if object.class == Class::Arc {
            self.arc(object, ink, paint);
            return Ok(());
        }
        let corner = object.radius * pixels;
        if object.closed {
            let area = bounds(&points);
            // The path starts in the middle of a side, so each corner can be
            // round.
            let start = between(0.5, points[0], points[1]);
            points.rotate_left(1);
            points.insert(0, start);
            points.push(start);
            push_polyline(&mut data, &points, corner);
            data.push_str(" Z");
            self.svg.raw_path(&data, &ink.fill, paint, area);
            return Ok(());
        }
        let count = points.len();
        let mut heads = Vec::new();
        if object.end_arrow {
            heads.push(self.arrowhead(points[count - 2], &mut points[count - 1]));
        }
        if object.start_arrow {
            heads.push(self.arrowhead(points[1], &mut points[0]));
        }
        push_polyline(&mut data, &points, corner);
        self.svg.raw_path(&data, "none", paint, bounds(&points));
        self.heads(&heads, ink);
        Ok(())
    }

    fn arc(&mut self, object: &Object, ink: &Ink, paint: Paint<'_>) {
        let [from, to] = object.path[..] else {
            return;
        };
        let Some((center, radius)) = arc_center(object, from, to) else {
            return;
        };
        let pixels = self.metrics.pixels;
        let (radius, center) = (radius * pixels, self.point(center));
        self.svg.require_in_range(radius);
        let turn = if object.clockwise { 1.0 } else { -1.0 };
        let (mut from, mut to) = (self.point(from), self.point(to));
        // The point that is `length` pixels clockwise from `at`.
        let along = |at: Point, length: f64| {
            let (sin, cos) = (length / radius).sin_cos();
            let (x, y) = sub(at, center);
            (center.0 + x * cos - y * sin, center.1 + x * sin + y * cos)
        };
        let length = self.head.0;
        let mut heads = Vec::new();
        if object.end_arrow {
            heads.push(self.arrowhead(along(to, -turn * length), &mut to.clone()));
            to = along(to, -turn * length / 2.0);
        }
        if object.start_arrow {
            heads.push(self.arrowhead(along(from, turn * length), &mut from.clone()));
            from = along(from, turn * length / 2.0);
        }
        let mut data = String::new();
        push_command(&mut data, 'M', &[from]);
        push_arc(&mut data, radius, (false, object.clockwise), to);
        let (width, height) = (object.width * pixels, object.height * pixels);
        let (x, y) = self.point(object.center);
        let area = (x - width / 2.0, y - height / 2.0, width, height);
        self.svg.raw_path(&data, "none", paint, area);
        self.heads(&heads, ink);
    }

    /// The corners of an arrowhead from `before` to `end`. The end of the
    /// line moves back into the arrowhead.
    fn arrowhead(&self, before: Point, end: &mut Point) -> [Point; 3] {
        let tip = *end;
        let (x, y) = sub(before, tip);
        let length = x.hypot(y).max(1e-9);
        let (x, y) = (x / length, y / length);
        let (long, half) = self.head;
        let base = (tip.0 + x * long, tip.1 + y * long);
        let back = (long / 2.0).min(length);
        *end = (tip.0 + x * back, tip.1 + y * back);
        [
            tip,
            (base.0 - y * half, base.1 + x * half),
            (base.0 + y * half, base.1 - x * half),
        ]
    }

    fn heads(&mut self, heads: &[[Point; 3]], ink: &Ink) {
        for head in heads {
            self.svg.polygon_styled(head, &ink.stroke, &ink.stroke);
        }
    }

    fn labels(&mut self, object: &Object) {
        if object.labels.is_empty() {
            return;
        }
        let theme_ink = self.svg.theme().ink;
        let color = color_text(object.color, theme_ink).unwrap_or_else(|| theme_ink.to_owned());
        let center = self.point(object.text_anchor());
        let pixels = self.metrics.pixels;
        let gap = object.text_gap();
        for placed in super::shape::place_labels(&object.labels, &self.metrics, gap) {
            let label = placed.label;
            if label.text.trim().is_empty() {
                continue;
            }
            // A viewer removes a space at the start and at the end.
            let text = label.text.trim_start_matches(' ');
            let start = label.text.len() - text.len();
            let text = text.trim_end_matches(' ');
            let end = label.text.len() - start - text.len();
            let text = [
                "\u{a0}".repeat(start),
                text.to_owned(),
                "\u{a0}".repeat(end),
            ]
            .concat();
            let turn = (label.aligned && object.class.is_line()).then(|| {
                let way = sub(
                    self.point(object.anchor(Edge::End)),
                    self.point(object.anchor(Edge::Start)),
                );
                (way.1.atan2(way.0).to_degrees(), center)
            });
            let paint = TextPaint {
                fill: Some(&color),
                font_size: Some(self.metrics.font_size(label)),
                bold: label.bold,
                italic: label.italic,
                mono: label.mono,
                turn,
                ..TextPaint::default()
            };
            self.svg.text_painted(
                center.0 + object.label_x(label.justify, &self.metrics) * pixels,
                center.1 - placed.rise * pixels,
                &[text],
                match label.justify {
                    Justify::Center => Anchor::Middle,
                    Justify::Left => Anchor::Start,
                    Justify::Right => Anchor::End,
                },
                paint,
            );
        }
    }
}
