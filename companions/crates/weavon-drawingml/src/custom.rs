use crate::{
    Color,
    DrawingError::InvalidGeometry,
    EvaluatedDrawing, EvaluatedPath, FillMode, Fuel, MAX_PATH_COMMANDS, PathOp, Result,
    guides::Guides,
    units::{LIMIT, Point, Rect, round},
    xml::Node,
};
use core::f64::consts::{FRAC_PI_2, TAU};
use weavon_base::math;

pub(crate) struct PathBuilder {
    pub path: EvaluatedPath,
    size: Point,
    grid: Point,
    current: (f64, f64),
    start: (f64, f64),
}
impl PathBuilder {
    pub fn new(size: Point, grid: Point, fill: FillMode, stroke: bool) -> Self {
        let mut path = EvaluatedPath::new(
            (fill != FillMode::None).then_some(Color::BLACK),
            stroke.then_some(Color::BLACK),
        );
        path.fill_mode = fill;
        Self {
            path,
            size,
            grid,
            current: (0., 0.),
            start: (0., 0.),
        }
    }
    fn coordinate(&self, v: f64, x: bool) -> f64 {
        let (grid, size) = if x {
            (self.grid.0, self.size.0)
        } else {
            (self.grid.1, self.size.1)
        };
        let scaled = if grid == 0 {
            v
        } else {
            v * size as f64 / grid as f64
        };
        scaled.clamp(-(LIMIT as f64), LIMIT as f64)
    }
    pub fn command(
        &mut self,
        op: &str,
        values: [f64; 6],
        count: &mut usize,
        f: &mut Fuel,
    ) -> Result<()> {
        if *count >= MAX_PATH_COMMANDS {
            return Err(InvalidGeometry("path command limit"));
        }
        f.step(1)?;
        let points: [f64; 6] = core::array::from_fn(|i| self.coordinate(values[i], i % 2 == 0));
        let [x, y, a, b, c, d] = points.map(round);
        let pair = |i: usize| (points[i], points[i + 1]);
        let mut to = pair(0);
        let before = self.path.ops.len();
        let cmd = match op {
            "moveTo" => {
                self.start = to;
                PathOp::MoveTo(x, y)
            }
            "lnTo" => PathOp::LineTo(x, y),
            "quadBezTo" => {
                to = pair(2);
                PathOp::QuadTo(x, y, a, b)
            }
            "cubicBezTo" => {
                to = pair(4);
                PathOp::CubicTo(x, y, a, b, c, d)
            }
            "close" => {
                to = self.start;
                PathOp::Close
            }
            "arcTo" => {
                let start = (values[2] % 21600000.) / 60000.;
                let sweep = values[3] / 60000.;
                let radii = (to.0.max(0.), to.1.max(0.));
                self.current = arc(&mut self.path, self.current, radii, start, sweep, f)?;
                *count += (self.path.ops.len() - before).max(1);
                if *count > MAX_PATH_COMMANDS {
                    return Err(InvalidGeometry("path command limit"));
                }
                return Ok(());
            }
            _ => return Err(InvalidGeometry("path operation")),
        };
        self.path.push(cmd, f)?;
        self.current = to;
        *count += 1;
        Ok(())
    }
}
pub(crate) fn arc(
    path: &mut EvaluatedPath,
    from: (f64, f64),
    (rx, ry): (f64, f64),
    start: f64,
    sweep: f64,
    f: &mut Fuel,
) -> Result<(f64, f64)> {
    if sweep == 0. {
        return Ok(from);
    }
    let param = |a: f64| {
        let (s, c) = math::sin_cos_degrees(a);
        if rx == 0. || ry == 0. {
            a.to_radians()
        } else {
            math::atan2(rx * s, ry * c)
        }
    };
    let mut a = param(start);
    let (s, c) = math::sin_cos_degrees(a.to_degrees());
    let (cx, cy) = (from.0 - rx * c, from.1 - ry * s);
    if sweep.abs() > 90. * MAX_PATH_COMMANDS as f64 {
        return Err(InvalidGeometry("path command limit"));
    }
    let part = sweep % 360.;
    let end = param(start + part);
    let mut span = end - a;
    if span * part < 0. {
        span += TAU.copysign(part)
    }
    span += (sweep / 360.) as i32 as f64 * TAU;
    let mut segments = 1;
    while span.abs() > FRAC_PI_2 * segments as f64 + 1e-12 || sweep.abs() > 90. * segments as f64 {
        f.step(1)?;
        segments += 1;
    }
    let delta = span / segments as f64;
    let k = 4. / 3. * math::tan(delta / 4.);
    let mut to = from;
    let first = a;
    for i in 1..=segments {
        f.step(1)?;
        let (s, c) = math::sin_cos_degrees(a.to_degrees());
        a = if i == segments {
            end
        } else {
            first + i as f64 * delta
        };
        let (t, u) = math::sin_cos_degrees(a.to_degrees());
        to = (cx + rx * u, cy + ry * t);
        path.push(
            PathOp::CubicTo(
                round(cx + rx * (c - k * s)),
                round(cy + ry * (s + k * c)),
                round(cx + rx * (u + k * t)),
                round(cy + ry * (t - k * u)),
                round(to.0),
                round(to.1),
            ),
            f,
        )?;
    }
    Ok(to)
}
pub(crate) fn text_rect(edges: [f64; 4]) -> Rect {
    let [x, y, r, b] = edges.map(|v| round(v).clamp(-LIMIT, LIMIT));
    [x, y, (r - x).max(0), (b - y).max(0)]
}
pub(crate) fn evaluate(
    n: Node<'_>,
    g: &Guides<'_>,
    out: &mut EvaluatedDrawing,
    f: &mut Fuel,
) -> Result<Option<Rect>> {
    let rect = if let Some(area) = n.child("rect") {
        let mut edges = [0.; 4];
        for (v, k) in edges.iter_mut().zip(["l", "t", "r", "b"]) {
            *v = g.operand(area.get(k), f)?
        }
        Some(text_rect(edges))
    } else {
        None
    };
    let list = n.child("pathLst").ok_or(InvalidGeometry("path list"))?;
    let mut count = 0;
    for p in list.children().filter(|p| p.name() == "path") {
        f.step(1)?;
        let fill = match p.get("fill") {
            "none" => FillMode::None,
            "darken" => FillMode::Darken,
            "darkenLess" => FillMode::DarkenLess,
            "lighten" => FillMode::Lighten,
            "lightenLess" => FillMode::LightenLess,
            _ => FillMode::Normal,
        };
        let grid = (p.geometry_int("w")?, p.geometry_int("h")?);
        if grid.0 < 0 || grid.1 < 0 {
            return Err(InvalidGeometry("negative path dimension"));
        }
        let mut path = PathBuilder::new(
            g.size,
            grid,
            fill,
            !matches!(p.get("stroke"), "false" | "0"),
        );
        for cmd in p.children() {
            let mut values = [0.; 6];
            if cmd.name() == "arcTo" {
                for (slot, k) in values.iter_mut().zip(["wR", "hR", "stAng", "swAng"]) {
                    *slot = g.operand(cmd.get(k), f)?
                }
            } else {
                let len = match cmd.name() {
                    "moveTo" | "lnTo" => 1,
                    "quadBezTo" => 2,
                    "cubicBezTo" => 3,
                    "close" => 0,
                    _ => return Err(InvalidGeometry("unknown command")),
                };
                let mut pts = cmd.children();
                for pair in values.as_chunks_mut::<2>().0.iter_mut().take(len) {
                    let pt = pts
                        .next()
                        .filter(|e| e.name() == "pt")
                        .ok_or(InvalidGeometry("path point"))?;
                    pair[0] = g.operand(pt.get("x"), f)?;
                    pair[1] = g.operand(pt.get("y"), f)?;
                }
                if pts.next().is_some() {
                    return Err(InvalidGeometry("extra point"));
                }
            }
            path.command(cmd.name(), values, &mut count, f)?;
        }
        if path.path.ops.is_empty() {
            return Err(InvalidGeometry("empty path"));
        }
        out.paths.push(path.path, f)?;
    }
    if count == 0 {
        return Err(InvalidGeometry("empty geometry"));
    }
    Ok(rect)
}
