//! The guides and the paths of a custom shape (`a:custGeom`).

use std::collections::HashMap;

use crate::geometry::{Angle, Emu, Point, Size};
use crate::scene::{Geometry, PathStep, ShapePath};
use crate::source::{CustomGeometry, CustomPath, CustomStep, Guide, PathFill, Sides};
use crate::units::{Percent, mul_div};

/// The value 1. A guide keeps 16 bits after the point, so a formula with a
/// division loses nothing that a path can show.
const ONE: i128 = 1 << 16;

/// The largest value of a guide. The product of two values fits an `i128`.
const LIMIT: i128 = Emu::MAX.get() as i128 * ONE;

const HALF_TURN: i64 = 10_800_000;

/// The outline of a custom shape with a size. The second value is `false` when
/// a formula or a coordinate has a name that the shape does not define.
/// Returns `None` when `keep_going` stops evaluation early.
#[inline(never)]
pub(crate) fn outline(
    source: &CustomGeometry,
    size: Size,
    keep_going: &mut dyn FnMut() -> bool,
) -> Option<(Geometry, bool)> {
    let mut guides = Guides {
        width: i128::from(size.width().get()) * ONE,
        height: i128::from(size.height().get()) * ONE,
        index: HashMap::with_capacity(source.guides.len()),
        values: Vec::with_capacity(source.guides.len()),
        is_complete: true,
    };
    for (at, Guide { name, formula }) in source.guides.iter().enumerate() {
        if at & 63 == 0 && !keep_going() {
            return None;
        }
        let value = guides.formula(formula);
        if let Some(&slot) = guides.index.get(name.as_str()) {
            guides.values[slot] = value;
        } else {
            let slot = guides.values.len();
            guides.values.push(value);
            guides.index.insert(name.as_str(), slot);
        }
    }
    let mut paths = Vec::with_capacity(source.paths.len());
    for path in &source.paths {
        if let Some(built) = guides.path(path, keep_going)? {
            paths.push(built);
        }
    }
    if paths.is_empty() {
        paths.push(ShapePath {
            space: Size::default(),
            steps: vec![PathStep::Move {
                to: Point::default(),
            }],
            fill: PathFill::None,
            no_line: true,
        });
    }
    let text_area = source.text_area.as_ref().map(|area| {
        let part = |distance: i128, side: i128| match side {
            0 => Percent::ZERO,
            side => {
                let part = mul_div(distance, Percent::FULL.get().into(), side);
                Percent::new(part.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
            }
        };
        let (width, height) = (guides.width, guides.height);
        Sides {
            left: part(guides.value(&area.left), width),
            top: part(guides.value(&area.top), height),
            right: part(width - guides.value(&area.right), width),
            bottom: part(height - guides.value(&area.bottom), height),
        }
    });
    let geometry = Geometry::Custom {
        paths,
        text_area: text_area.unwrap_or_default(),
    };
    Some((geometry, guides.is_complete))
}

struct Guides<'a> {
    width: i128,
    height: i128,
    index: HashMap<&'a str, usize>,
    values: Vec<i128>,
    is_complete: bool,
}

impl Guides<'_> {
    /// The value of a number or a name.
    #[inline(never)]
    fn value(&mut self, text: &str) -> i128 {
        let text = text.trim();
        let known = self
            .index
            .get(text)
            .and_then(|&slot| self.values.get(slot).copied());
        known
            .or_else(|| {
                text.parse()
                    .ok()
                    .map(|value: i64| fit(i128::from(value) * ONE))
            })
            .or_else(|| self.preset(text))
            .unwrap_or_else(|| {
                self.is_complete = false;
                0
            })
    }

    /// The names that each shape has (ECMA-376 20.1.10.56).
    #[inline(never)]
    fn preset(&self, name: &str) -> Option<i128> {
        let (width, height) = (self.width, self.height);
        let short = width.min(height);
        let turn = |eighths: i64| Some(i128::from(eighths * HALF_TURN / 4) * ONE);
        match name {
            "l" | "t" => return Some(0),
            "r" | "w" => return Some(width),
            "b" | "h" => return Some(height),
            "hc" => return Some(width / 2),
            "vc" => return Some(height / 2),
            "ss" => return Some(short),
            "ls" => return Some(width.max(height)),
            "cd8" => return turn(1),
            "cd4" => return turn(2),
            "3cd8" => return turn(3),
            "cd2" => return turn(4),
            "5cd8" => return turn(5),
            "3cd4" => return turn(6),
            "7cd8" => return turn(7),
            _ => {}
        }
        let (side, part) = [("wd", width), ("hd", height), ("ssd", short)]
            .into_iter()
            .find_map(|(prefix, side)| Some((side, name.strip_prefix(prefix)?)))?;
        let part: u16 = part.parse().ok()?;
        (part > 0).then(|| side / i128::from(part))
    }

    /// The value of a formula, for example `*/ w 1 3` (ECMA-376 20.1.9.11).
    #[inline(never)]
    fn formula(&mut self, text: &str) -> i128 {
        let mut words = text.split_ascii_whitespace();
        let name = words.next().unwrap_or_default();
        let mut next = || words.next().map_or(0, |word| self.value(word));
        let (x, y, z) = (next(), next(), next());
        let quotient = |value: i128, by: i128| {
            if by == 0 { 0 } else { value / by }
        };
        fit(match name {
            "val" => x,
            "*/" => quotient(x * y, z),
            "+-" => x + y - z,
            "+/" => quotient((x + y) * ONE, z),
            "?:" => {
                if x > 0 {
                    y
                } else {
                    z
                }
            }
            "abs" => x.abs(),
            "max" => x.max(y),
            "min" => x.min(y),
            "pin" => {
                if y < x {
                    x
                } else {
                    y.min(z)
                }
            }
            "mod" => hypot(hypot(x, y), z),
            "sqrt" => (x.max(0) * ONE).isqrt(),
            "at2" => arc_tangent(x, y) * ONE,
            "cat2" => quotient(x * y, hypot(y, z)),
            "sat2" => quotient(x * z, hypot(y, z)),
            "sin" => scaled(x, angle(y).sin_cos().0),
            "cos" => scaled(x, angle(y).sin_cos().1),
            "tan" => {
                let (sin, cos) = angle(y).sin_cos();
                let sine = scaled(x, sin);
                match cos {
                    0 => sine.signum() * LIMIT,
                    cos => quotient(sine << 40, cos >> 20),
                }
            }
            _ => {
                self.is_complete = false;
                0
            }
        })
    }

    fn length(&mut self, text: &str) -> Emu {
        Emu::saturating(rounded(self.value(text)))
    }

    fn point(&mut self, [x, y]: &[String; 2]) -> Point {
        Point::new(self.length(x), self.length(y))
    }

    fn step(&mut self, source: &CustomStep) -> PathStep {
        match source {
            CustomStep::Move(to) => PathStep::Move { to: self.point(to) },
            CustomStep::Line(to) => PathStep::Line { to: self.point(to) },
            CustomStep::Quad([control, to]) => PathStep::Quad {
                control: self.point(control),
                to: self.point(to),
            },
            CustomStep::Cubic([control1, control2, to]) => PathStep::Cubic {
                control1: self.point(control1),
                control2: self.point(control2),
                to: self.point(to),
            },
            CustomStep::Arc {
                rx,
                ry,
                start,
                sweep,
            } => PathStep::Arc {
                rx: self.length(rx).max(Emu::ZERO),
                ry: self.length(ry).max(Emu::ZERO),
                start: angle(self.value(start)),
                sweep: rounded(self.value(sweep)).clamp(-2 * HALF_TURN, 2 * HALF_TURN) as i32,
            },
            CustomStep::Close => PathStep::Close,
        }
    }

    /// A path starts at the corner of its box when it has no first move.
    #[inline(never)]
    fn path(
        &mut self,
        source: &CustomPath,
        keep_going: &mut dyn FnMut() -> bool,
    ) -> Option<Option<ShapePath>> {
        let mut steps = Vec::with_capacity(source.steps.len());
        for (at, step) in source.steps.iter().enumerate() {
            if at & 63 == 0 && !keep_going() {
                return None;
            }
            steps.push(self.step(step));
        }
        let Some(first) = steps.first() else {
            return Some(None);
        };
        if !matches!(first, PathStep::Move { .. }) {
            let to = Point::default();
            steps.insert(0, PathStep::Move { to });
        }
        Some(Some(ShapePath {
            space: source.space,
            steps,
            fill: source.fill,
            no_line: source.no_line,
        }))
    }
}

fn fit(value: i128) -> i128 {
    value.clamp(-LIMIT, LIMIT)
}

fn rounded(value: i128) -> i64 {
    mul_div(value, 1, ONE) as i64
}

fn angle(value: i128) -> Angle {
    Angle::new(rounded(value))
}

/// A value multiplied by a sine, which has 60 bits after the point.
fn scaled(value: i128, sine: i128) -> i128 {
    (value * (sine >> 10)) >> 50
}

fn hypot(x: i128, y: i128) -> i128 {
    (x * x + y * y).isqrt()
}

/// The direction of a point in 60,000ths of a degree, from -180 to 180
/// degrees.
#[inline(never)]
fn arc_tangent(x: i128, y: i128) -> i128 {
    let error = |angle: i64| {
        let (sin, cos) = Angle::new(angle).sin_cos();
        sin * x.abs() - cos * y.abs()
    };
    if (x, y) == (0, 0) {
        return 0;
    }
    let (mut low, mut high) = (0, HALF_TURN / 2);
    while high - low > 1 {
        let middle = (low + high) / 2;
        if error(middle) <= 0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    let nearest = if error(high).abs() < error(low).abs() {
        high
    } else {
        low
    };
    let of_side = if x < 0 { HALF_TURN - nearest } else { nearest };
    i128::from(of_side) * if y < 0 { -1 } else { 1 }
}
