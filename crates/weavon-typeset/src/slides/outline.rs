mod presets;

use weavon_scene::{Geometry, PathFill, PathStep, RelativeRect, ShapePath};

use self::presets::Preset;
use super::stage::{points, signed_points};

type Point = (f64, f64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    Move(Point),
    Line(Point),
    Cubic(Point, Point, Point),
    Close,
}

#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub(crate) steps: Vec<Step>,
    pub(crate) fill: PathFill,
    pub(crate) line: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Outline {
    pub(crate) parts: Vec<Part>,
    pub(crate) text: [f64; 4],
}

impl Outline {
    pub(crate) fn of(geometry: &Geometry, w: f64, h: f64) -> Self {
        match geometry {
            Geometry::Preset { shape, adjust } => Preset {
                shape: *shape,
                adjust,
                w,
                h,
            }
            .outline(),
            Geometry::Custom { paths, text_area } => Self {
                parts: paths.get().iter().map(|path| custom(path, w, h)).collect(),
                text: insets(text_area, w, h),
            },
            _ => Self::closed(rect(w, h)),
        }
    }

    fn closed(steps: Vec<Step>) -> Self {
        Self {
            parts: vec![Part {
                steps,
                fill: PathFill::Normal,
                line: true,
            }],
            text: [0.0; 4],
        }
    }

    fn open(steps: Vec<Step>) -> Self {
        Self {
            parts: vec![Part {
                steps,
                fill: PathFill::None,
                line: true,
            }],
            text: [0.0; 4],
        }
    }

    fn polygon(points: &[Point]) -> Self {
        Self::closed(polygon(points))
    }

    fn with_text(mut self, text: [f64; 4]) -> Self {
        self.text = text;
        self
    }

    pub(crate) fn flip(&mut self, horizontal: bool, vertical: bool, w: f64, h: f64) {
        let at = |(x, y): Point| {
            (
                if horizontal { w - x } else { x },
                if vertical { h - y } else { y },
            )
        };
        for step in self.parts.iter_mut().flat_map(|part| &mut part.steps) {
            *step = match *step {
                Step::Move(to) => Step::Move(at(to)),
                Step::Line(to) => Step::Line(at(to)),
                Step::Cubic(a, b, to) => Step::Cubic(at(a), at(b), at(to)),
                Step::Close => Step::Close,
            };
        }
    }

    pub(crate) fn is_rect(&self, w: f64, h: f64) -> bool {
        matches!(self.parts.as_slice(), [part] if part.steps == rect(w, h))
    }
}

fn push_fixed3(out: &mut String, value: f64) {
    let scaled = if value.is_finite() {
        (value * 1000.0).round()
    } else {
        0.0
    };
    if scaled.is_sign_negative() && value.is_finite() {
        out.push('-');
    }
    let abs = scaled.abs() as u64;
    weavon_data::push_u64(out, abs / 1000);
    out.push('.');
    let frac = abs % 1000;
    out.push(char::from(b'0' + (frac / 100) as u8));
    out.push(char::from(b'0' + ((frac / 10) % 10) as u8));
    out.push(char::from(b'0' + (frac % 10) as u8));
}

pub(crate) fn path_data(steps: &[Step]) -> String {
    let mut out = String::new();
    let pair = |out: &mut String, p: Point| {
        push_fixed3(out, p.0);
        out.push(' ');
        push_fixed3(out, p.1);
    };
    for step in steps {
        match *step {
            Step::Move(p) => {
                out.push('M');
                pair(&mut out, p);
            }
            Step::Line(p) => {
                out.push('L');
                pair(&mut out, p);
            }
            Step::Cubic(a, b, to) => {
                out.push('C');
                pair(&mut out, a);
                out.push(' ');
                pair(&mut out, b);
                out.push(' ');
                pair(&mut out, to);
            }
            Step::Close => out.push('Z'),
        }
    }
    out
}

fn insets(area: &RelativeRect, w: f64, h: f64) -> [f64; 4] {
    let part = |value: weavon_scene::PctThousandths| f64::from(value.get()) / 100_000.0;
    [
        part(area.left()) * w,
        part(area.top()) * h,
        part(area.right()) * w,
        part(area.bottom()) * h,
    ]
}

#[inline(never)]
fn polygon(points: &[Point]) -> Vec<Step> {
    let mut steps = Vec::with_capacity(points.len() + 1);
    for (index, &point) in points.iter().enumerate() {
        steps.push(if index == 0 {
            Step::Move(point)
        } else {
            Step::Line(point)
        });
    }
    steps.push(Step::Close);
    steps
}

#[inline(never)]
fn rect(w: f64, h: f64) -> Vec<Step> {
    polygon(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)])
}

/// Adds an elliptical arc. The angles are in degrees, clockwise from the
/// right. The current point is the start of the arc.
#[inline(never)]
fn arc(steps: &mut Vec<Step>, center: Point, (rx, ry): Point, start: f64, sweep: f64) {
    let sweep = sweep.clamp(-360.0, 360.0);
    let count = (sweep.abs() / 90.0).ceil().max(1.0);
    let step = (sweep / count).to_radians();
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut angle = start.to_radians();
    for _ in 0..count as usize {
        let (sin0, cos0) = angle.sin_cos();
        angle += step;
        let (sin1, cos1) = angle.sin_cos();
        let at = |cos: f64, sin: f64| (center.0 + rx * cos, center.1 + ry * sin);
        steps.push(Step::Cubic(
            at(cos0 - k * sin0, sin0 + k * cos0),
            at(cos1 + k * sin1, sin1 - k * cos1),
            at(cos1, sin1),
        ));
    }
}

#[inline(never)]
fn ellipse(center: Point, radius: Point, clockwise: bool) -> Vec<Step> {
    let mut steps = vec![Step::Move((center.0 + radius.0, center.1))];
    let sweep = if clockwise { 360.0 } else { -360.0 };
    arc(&mut steps, center, radius, 0.0, sweep);
    steps.push(Step::Close);
    steps
}

fn custom(path: &ShapePath, w: f64, h: f64) -> Part {
    let space = path.space();
    let scale = |size: f64, whole: f64| if whole > 0.0 { size / whole } else { 1.0 };
    let (sx, sy) = (
        scale(w, points(space.width)),
        scale(h, points(space.height)),
    );
    let at = |to: weavon_scene::Offset| (signed_points(to.x) * sx, signed_points(to.y) * sy);
    let mut steps = Vec::with_capacity(path.steps().len());
    let (mut here, mut start) = ((0.0, 0.0), (0.0, 0.0));
    for step in path.steps() {
        match *step {
            PathStep::Move { to } => {
                here = at(to);
                start = here;
                steps.push(Step::Move(here));
            }
            PathStep::Line { to } => {
                here = at(to);
                steps.push(Step::Line(here));
            }
            PathStep::Quad { control, to } => {
                let (control, to) = (at(control), at(to));
                let toward = |from: Point| {
                    (
                        from.0 + (control.0 - from.0) * 2.0 / 3.0,
                        from.1 + (control.1 - from.1) * 2.0 / 3.0,
                    )
                };
                steps.push(Step::Cubic(toward(here), toward(to), to));
                here = to;
            }
            PathStep::Cubic {
                control1,
                control2,
                to,
            } => {
                here = at(to);
                steps.push(Step::Cubic(at(control1), at(control2), here));
            }
            PathStep::Arc {
                rx,
                ry,
                start: from,
                sweep,
            } => {
                let radius = (points(rx) * sx, points(ry) * sy);
                let from = degrees(from.angle);
                let (sin, cos) = from.to_radians().sin_cos();
                let center = (here.0 - radius.0 * cos, here.1 - radius.1 * sin);
                arc(&mut steps, center, radius, from, degrees(sweep.angle));
                if let Some(Step::Cubic(_, _, to)) = steps.last() {
                    here = *to;
                }
            }
            PathStep::Close => {
                here = start;
                steps.push(Step::Close);
            }
            _ => {}
        }
    }
    Part {
        steps,
        fill: path.fill,
        line: !path.no_line,
    }
}

/// The degrees of an angle in 60,000ths of a degree.
pub(crate) fn degrees(angle: i32) -> f64 {
    f64::from(angle) / 60_000.0
}
