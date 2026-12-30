use crate::{
    Angle60k, Color,
    DrawingError::{InvalidGeometry, NestingLimit},
    EvaluatedDrawing, EvaluatedLabel, FillMode, Fuel, MAX_GROUP_DEPTH, Matrix2D, PathOp, Result,
    ThemePalette, custom, effects,
    guides::Guides,
    nested, presets,
    units::{LIMIT, Point, Rect, frame, round, union},
    xml::{Document, Node},
};

fn crop(n: Node<'_>) -> Result<Rect> {
    let side = |key| -> Result<i64> {
        let Some(raw) = n.attr(key) else { return Ok(0) };
        let value = if let Some(s) = raw.strip_suffix('%') {
            let v = s
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && !s.contains(['e', 'E']))
                .ok_or(InvalidGeometry("crop percentage"))?;
            round(v * 1000.)
        } else {
            n.geometry_int(key)?
        };
        Ok(value.clamp(-100000, 100000))
    };
    let uv = [
        side("l")?,
        side("t")?,
        100000 - side("r")?,
        100000 - side("b")?,
    ];
    if uv[0] > uv[2] || uv[1] > uv[3] {
        return Err(InvalidGeometry("inverted crop"));
    }
    Ok(uv)
}
pub fn crop_uv(input: &str, f: &mut Fuel) -> Result<Rect> {
    let doc = Document::parse(input, f)?;
    crop(
        doc.root()
            .find("srcRect")
            .ok_or(InvalidGeometry("missing crop"))?,
    )
}
fn pair(n: Node<'_>, tag: &str, keys: (&str, &str), default: Point) -> Result<Point> {
    let Some(p) = n.child(tag) else {
        return Ok(default);
    };
    let get = |k, d| -> Result<i64> {
        let v = p
            .attr(k)
            .map_or(Ok(d), str::parse)
            .map_err(|_| InvalidGeometry("transform number"))?;
        if !(-LIMIT..=LIMIT).contains(&v) {
            return Err(InvalidGeometry("transform range"));
        }
        Ok(v)
    };
    Ok((get(keys.0, default.0)?, get(keys.1, default.1)?))
}
#[derive(Clone, Copy)]
struct Placement {
    matrix: Matrix2D,
    rotation: Angle60k,
    scale: [i128; 2],
}
fn transform(parent: Placement, n: Option<Node<'_>>, default: Point) -> Result<(Placement, Point)> {
    let Some(n) = n else {
        return Ok((parent, default));
    };
    let (x, y) = pair(n, "off", ("x", "y"), (0, 0))?;
    let (w, h) = pair(n, "ext", ("cx", "cy"), default)?;
    let (u, v) = pair(n, "chOff", ("x", "y"), (0, 0))?;
    let (cw, ch) = pair(n, "chExt", ("cx", "cy"), (w, h))?;
    frame((w, h))?;
    frame((cw, ch))?;
    let angle = n.geometry_int("rot")?;
    let [px, py] = parent.scale;
    let turn = Angle60k::new(angle).get();
    let swap = (2700000..8100000).contains(&(turn % 10800000));
    let mirrored = (px < 0) != (py < 0);
    let rotation = Angle60k::new(
        i64::from(parent.rotation.get()) + i64::from(if mirrored { -turn } else { turn }),
    );
    let (sin, cos) = rotation.sin_cos();
    let unit = Matrix2D::S;
    let scale = |n: i64, d: i64, axis: i128, other: i128, flip: bool| -> Result<i128> {
        let mut value = if swap { other.abs() } else { axis.abs() };
        if d != 0 {
            value = value
                .checked_mul(n as i128)
                .ok_or(InvalidGeometry("transform scale"))?
                / d as i128;
        }
        Ok(if (axis < 0) != flip { -value } else { value })
    };
    let sx = scale(w, cw, px, py, n.bool("flipH"))?;
    let sy = scale(h, ch, py, px, n.bool("flipV"))?;
    let scaled = |trig: f64, scale: i128| {
        (round(trig * unit as f64) as i128)
            .checked_mul(scale)
            .map(|v| v / unit)
            .ok_or(InvalidGeometry("transform scale"))
    };
    let (a, b, c, d) = (
        scaled(cos, sx)?,
        scaled(sin, sx)?,
        scaled(-sin, sy)?,
        scaled(cos, sy)?,
    );
    let origin = |p: i128, q: i128, i: usize| -> Result<i128> {
        let m = parent.matrix.0;
        let sum = |a: i128, x: i64, b: i128, y: i64| {
            a.checked_mul(x as i128)?
                .checked_add(b.checked_mul(y as i128)?)
        };
        let center =
            sum(m[i], 2 * x + w, m[i + 2], 2 * y + h).ok_or(InvalidGeometry("transform center"))?;
        let offset =
            sum(p, 2 * u + cw, q, 2 * v + ch).ok_or(InvalidGeometry("transform offset"))?;
        center
            .checked_sub(offset)
            .and_then(|v| m[i + 4].checked_add(v / 2))
            .ok_or(InvalidGeometry("transform origin"))
    };
    let matrix = Matrix2D([a, b, c, d, origin(a, c, 0)?, origin(b, d, 1)?]);
    Ok((
        Placement {
            matrix,
            rotation,
            scale: [sx, sy],
        },
        (w, h),
    ))
}
pub(crate) fn map_op(m: Matrix2D, op: PathOp) -> Result<PathOp> {
    Ok(match op {
        PathOp::MoveTo(x, y) => {
            let (x, y) = m.point(x, y)?;
            PathOp::MoveTo(x, y)
        }
        PathOp::LineTo(x, y) => {
            let (x, y) = m.point(x, y)?;
            PathOp::LineTo(x, y)
        }
        PathOp::QuadTo(a, b, x, y) => {
            let (a, b) = m.point(a, b)?;
            let (x, y) = m.point(x, y)?;
            PathOp::QuadTo(a, b, x, y)
        }
        PathOp::CubicTo(a, b, c, d, x, y) => {
            let (a, b) = m.point(a, b)?;
            let (c, d) = m.point(c, d)?;
            let (x, y) = m.point(x, y)?;
            PathOp::CubicTo(a, b, c, d, x, y)
        }
        PathOp::Close => PathOp::Close,
    })
}
fn extrema(start: i64, a: i64, b: i64, end: i64, limits: &mut (i64, i64)) {
    limits.0 = limits.0.min(end);
    limits.1 = limits.1.max(end);
    if a.min(b) >= limits.0 && a.max(b) <= limits.1 {
        return;
    }
    let [x, p, q, y] = [start, a, b, end].map(|v| v as f64);
    let u = -x + 3. * p - 3. * q + y;
    let v = x - 2. * p + q;
    let w = p - x;
    let disc = v * v - u * w;
    if disc < 0. {
        return;
    }
    let roots = if u == 0. {
        if v == 0. {
            return;
        }
        [-w / (2. * v), 0.]
    } else {
        let d = weavon_base::math::sqrt(disc);
        [(-v + d) / u, (-v - d) / u]
    };
    for t in roots {
        if t > 0. && t < 1. {
            let s = 1. - t;
            let at = round(s * s * s * x + 3. * s * s * t * p + 3. * s * t * t * q + t * t * t * y);
            limits.0 = limits.0.min(at);
            limits.1 = limits.1.max(at);
        }
    }
}
fn path_bounds(ops: &[PathOp], [x, y, w, h]: Rect, f: &mut Fuel) -> Result<Rect> {
    let mut horizontal = (x, x + w);
    let mut vertical = (y, y + h);
    let mut start = (0, 0);
    let mut previous = start;
    for &op in ops {
        f.step(1)?;
        let (p, q) = previous;
        let (a, b, c, d, u, v) = match op {
            PathOp::MoveTo(u, v) => {
                start = (u, v);
                (u, v, u, v, u, v)
            }
            PathOp::LineTo(u, v) => (u, v, u, v, u, v),
            PathOp::QuadTo(a, b, u, v) => (
                (p + 2 * a) / 3,
                (q + 2 * b) / 3,
                (u + 2 * a) / 3,
                (v + 2 * b) / 3,
                u,
                v,
            ),
            PathOp::CubicTo(a, b, c, d, u, v) => (a, b, c, d, u, v),
            PathOp::Close => {
                previous = start;
                continue;
            }
        };
        extrema(p, a, c, u, &mut horizontal);
        extrema(q, b, d, v, &mut vertical);
        previous = (u, v);
    }
    Ok([
        horizontal.0,
        vertical.0,
        horizontal.1 - horizontal.0,
        vertical.1 - vertical.0,
    ])
}
struct Shapes<'a> {
    theme: &'a ThemePalette,
    out: EvaluatedDrawing,
    bounds: Option<Rect>,
}
impl Shapes<'_> {
    fn visit(
        &mut self,
        n: Node<'_>,
        parent: Placement,
        size: Point,
        depth: usize,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(1)?;
        let group = matches!(n.name(), "grpSp" | "wgp" | "group");
        if group && depth >= MAX_GROUP_DEPTH {
            return Err(NestingLimit);
        }
        let props = n
            .child(if group || n.name() == "spTree" {
                "grpSpPr"
            } else {
                "spPr"
            })
            .unwrap_or(n);
        let xfrm = props.child("xfrm");
        let (m, size) = transform(parent, xfrm, size)?;
        let geom = if matches!(n.name(), "prstGeom" | "custGeom") {
            Some(n)
        } else {
            props.child("prstGeom").or_else(|| props.child("custGeom"))
        };
        if geom.is_some() || matches!(n.name(), "sp" | "pic" | "cxnSp" | "wsp") {
            return self.shape(n, props, geom, m, size, f);
        }
        for child in n
            .children()
            .filter(|c| !matches!(c.name(), "grpSpPr" | "spPr" | "nvGrpSpPr" | "xfrm"))
        {
            nested(f, |f| {
                self.visit(child, m, size, depth + usize::from(group), f)
            })?;
        }
        Ok(())
    }
    fn shape(
        &mut self,
        n: Node<'_>,
        props: Node<'_>,
        geom: Option<Node<'_>>,
        placement: Placement,
        size: Point,
        f: &mut Fuel,
    ) -> Result<()> {
        let m = placement.matrix;
        let first = self.out.paths.len();
        let guides = if let Some(g) = geom {
            Guides::parse(g, size, f)?
        } else {
            Guides::new(size)?
        };
        let rect = match geom {
            Some(g) if g.name() == "custGeom" => custom::evaluate(g, &guides, &mut self.out, f)?,
            _ => presets::evaluate(
                geom.map_or("rect", |g| g.get("prst")),
                &guides,
                &mut self.out,
                f,
            )?,
        };
        let mut bounds = m.bounds(frame(size)?)?;
        let body = text_body(n);
        let body_pr = body
            .and_then(|b| b.child("bodyPr"))
            .or_else(|| n.child("bodyPr"));
        let rect = if let Some(pr) = body_pr {
            let [x, y, w, h] = rect.unwrap_or(frame(size)?);
            let inset = |key| pr.geometry_int(key).map(|n| n.clamp(-LIMIT, LIMIT));
            let (l, t, r, b) = (
                inset("lIns")?,
                inset("tIns")?,
                inset("rIns")?,
                inset("bIns")?,
            );
            Some([x + l, y + t, (w - l - r).max(0), (h - t - b).max(0)])
        } else {
            rect
        };
        let text = rect.map(|r| m.bounds(r)).transpose()?;
        if first == 0 {
            self.out.text_rect_emu = text
        }
        let uv = n.find("srcRect").map(crop).transpose()?;
        let paint = |props: Node<'_>, fallback, f: &mut Fuel| -> Result<Option<Color>> {
            if props.child("noFill").is_some() {
                return Ok(None);
            }
            if let Some(s) = props.fill() {
                return self.theme.paint(s, f);
            }
            Ok(fallback)
        };
        let fill = paint(props, self.theme.scheme("accent1"), f)?;
        let ln = props.child("ln");
        let stroke_width = ln.map_or(Ok(0), |l| l.geometry_int("w"))?;
        if !(0..=LIMIT).contains(&stroke_width) {
            return Err(InvalidGeometry("line width"));
        }
        let line = if let Some(ln) = ln {
            paint(ln, Some(Color::BLACK), f)?
        } else {
            Some(Color::BLACK)
        };
        for path in &mut self.out.paths[first..] {
            f.step(1 + path.ops.len())?;
            if path.fill_mode != FillMode::None {
                path.fill = fill
            }
            if path.stroke.is_some() {
                path.stroke = line
            }
            path.stroke_width_emu = stroke_width;
            path.crop_uv = uv;
            for op in path.ops.iter_mut() {
                *op = map_op(m, *op)?
            }
            bounds = path_bounds(&path.ops, bounds, f)?;
        }
        let expanded = effects::apply(props, first, bounds, self.theme, &mut self.out, f)?;
        self.bounds = Some(self.bounds.map_or(expanded, |b| union(b, expanded)));
        if let Some(body) = body {
            let label = body.words(f)?;
            if !label.is_empty() {
                self.out.labels.push(
                    EvaluatedLabel {
                        text: label,
                        rect_emu: text.unwrap_or(bounds),
                        size_hundredths_pt: body
                            .find("rPr")
                            .map_or(1800, |p| p.int("sz", 1800).clamp(1, 400000) as i32),
                        rotation_60k: placement.rotation.get(),
                    },
                    f,
                )?;
            }
        }
        Ok(())
    }
}
pub(crate) fn text_body(n: Node<'_>) -> Option<Node<'_>> {
    n.child("txBody")
        .or_else(|| n.child("txbx"))
        .or_else(|| n.child("t"))
}

pub(crate) fn extract(
    n: Node<'_>,
    size: Point,
    theme: &ThemePalette,
    f: &mut Fuel,
) -> Result<EvaluatedDrawing> {
    let mut shapes = Shapes {
        theme,
        out: EvaluatedDrawing::new(frame(size)?),
        bounds: None,
    };
    shapes.visit(
        n,
        Placement {
            matrix: Matrix2D::IDENTITY,
            rotation: Angle60k::new(0),
            scale: [Matrix2D::S; 2],
        },
        size,
        0,
        f,
    )?;
    shapes.out.bounds_emu = shapes.bounds.ok_or(InvalidGeometry("missing shape"))?;
    Ok(shapes.out)
}
pub fn evaluate_shape_xml(
    shape_xml: &str,
    box_size_emu: Point,
    theme: &ThemePalette,
    fuel: &mut Fuel,
) -> Result<EvaluatedDrawing> {
    nested(fuel, |f| {
        let doc = Document::parse(shape_xml, f)?;
        extract(doc.root(), box_size_emu, theme, f)?.finish(f)
    })
}
