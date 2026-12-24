//! The outline of one `CFF ` or `CFF2` glyph.

use crate::error::FontError;
use crate::face::{Face, GlyphId, PathSink, Rect, cubic_controls};

use super::Source;
use super::charstring::Step;
use super::parse::{Kind, Result};

pub(crate) fn outline(
    face: &Face<'_>,
    glyph: GlyphId,
    sink: &mut dyn PathSink,
) -> std::result::Result<(), FontError> {
    let (table, kind) = super::table(face)?;
    let steps = steps(table, kind, glyph).map_err(|fault| kind.error(fault))?;
    let mut open = false;
    for step in steps {
        match step.map(to_units) {
            Step::Move((x, y)) => {
                if std::mem::replace(&mut open, true) {
                    sink.close();
                }
                sink.move_to(x, y);
            }
            Step::Line((x, y)) => sink.line_to(x, y),
            Step::Curve((x1, y1), (x2, y2), (x, y)) => sink.cubic_to(x1, y1, x2, y2, x, y),
        }
    }
    if open {
        sink.close();
    }
    Ok(())
}

fn steps(table: &[u8], kind: Kind, glyph: GlyphId) -> Result<Vec<Step<(i64, i64)>>> {
    let source = Source::parse(table, kind)?;
    let fd = source.fd_select.fd(glyph.0, source.fd_count)?;
    let font = source.font(vec![source.font_dict(fd)?.local]);
    font.outline(glyph.0)
}

/// Converts a 16.16 fixed point. A font unit fits in f32 without visible
/// loss.
fn to_units((x, y): (i64, i64)) -> (f32, f32) {
    let unit = |v: i64| (v as f64 / 65536.0) as f32;
    (unit(x), unit(y))
}

pub(crate) fn ink_box(face: &Face<'_>, glyph: GlyphId) -> Option<Rect> {
    let mut bounds = Bounds::default();
    outline(face, glyph, &mut bounds).ok()?;
    let ((x_min, y_min), (x_max, y_max)) = bounds.corners?;
    // The cast saturates at the i16 limits.
    Some(Rect {
        x_min: x_min.floor() as i16,
        y_min: y_min.floor() as i16,
        x_max: x_max.ceil() as i16,
        y_max: y_max.ceil() as i16,
    })
}

type Point = (f32, f32);

#[derive(Default)]
struct Bounds {
    corners: Option<(Point, Point)>,
    current: Point,
}

impl Bounds {
    fn include(&mut self, (x, y): Point) {
        let ((x_min, y_min), (x_max, y_max)) = self.corners.unwrap_or(((x, y), (x, y)));
        self.corners = Some(((x_min.min(x), y_min.min(y)), (x_max.max(x), y_max.max(y))));
    }
}

impl PathSink for Bounds {
    fn move_to(&mut self, x: f32, y: f32) {
        self.current = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.include(self.current);
        self.include((x, y));
        self.current = (x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let [(x1, y1), (x2, y2)] = cubic_controls(self.current, (x1, y1), (x, y));
        self.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x0, y0) = self.current;
        let (xs, ys) = ([x0, x1, x2, x], [y0, y1, y2, y]);
        self.include((x0, y0));
        for t in turns(xs).into_iter().chain(turns(ys)).flatten() {
            self.include((cubic(xs, t), cubic(ys, t)));
        }
        self.include((x, y));
        self.current = (x, y);
    }

    fn close(&mut self) {}
}

fn cubic([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    let s = 1.0 - t;
    s * s * s * a + 3.0 * s * s * t * b + 3.0 * s * t * t * c + t * t * t * d
}

/// Returns the parameters in the curve where the derivative of one coordinate
/// is zero.
fn turns([p0, p1, p2, p3]: [f32; 4]) -> [Option<f32>; 2] {
    let (d0, d1, d2) = (p1 - p0, p2 - p1, p3 - p2);
    let (a, b, c) = (d0 - 2.0 * d1 + d2, 2.0 * (d1 - d0), d0);
    let inside = |t: f32| (t > 0.0 && t < 1.0).then_some(t);
    if a.abs() < 1e-6 {
        return [inside(-c / b), None];
    }
    let root = (b * b - 4.0 * a * c).sqrt();
    [
        inside((-b + root) / (2.0 * a)),
        inside((-b - root) / (2.0 * a)),
    ]
}
