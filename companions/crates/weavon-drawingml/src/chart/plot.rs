use super::*;
use crate::{custom::arc, units::union};
use axes::Axis;
fn point_on(center: (f64, f64), r: f64, degrees: f64) -> (f64, f64) {
    let (s, c) = math::sin_cos_degrees(degrees);
    (center.0 + c * r, center.1 + s * r)
}
fn sector(
    center: (f64, f64),
    outer: f64,
    inner: f64,
    start: f64,
    span: f64,
    color: Color,
    f: &mut Fuel,
) -> Result<(EvaluatedPath, Rect)> {
    let mut path = EvaluatedPath::new(Some(color), None);
    let at = |r, a| point_on(center, r, a);
    let from = at(outer, start);
    let (x, y) = (round(from.0), round(from.1));
    path.push(PathOp::MoveTo(x, y), f)?;
    arc(&mut path, from, (outer, outer), start, span, f)?;
    let to = at(inner, start + span);
    path.push(PathOp::LineTo(round(to.0), round(to.1)), f)?;
    if inner > 0. {
        arc(&mut path, to, (inner, inner), start + span, -span, f)?;
    }
    path.push(PathOp::Close, f)?;
    let mut bounds = [x, y, 0, 0];
    for angle in [
        start,
        start + span,
        0.,
        90.,
        180.,
        270.,
        360.,
        450.,
        540.,
        630.,
        720.,
    ] {
        if angle < start || angle > start + span {
            continue;
        }
        for radius in [outer, inner] {
            f.step(1)?;
            let (u, v) = at(radius, angle);
            bounds = union(bounds, [round(u), round(v), 0, 0])
        }
    }
    Ok((path, bounds))
}
fn indexed<'a>(n: Node<'a>, kind: &str, f: &mut Fuel) -> Result<BoundedVec<Option<Node<'a>>>> {
    let mut entries = BoundedVec::new();
    for node in n.children().filter(|e| e.name() == kind) {
        f.step(1)?;
        let i = integer(node, "idx", usize::MAX);
        if i >= MAX_SERIES_POINTS {
            return Err(InvalidChart("point limit"));
        }
        while entries.len() <= i {
            entries.push(None, f)?
        }
        entries[i] = Some(node);
    }
    Ok(entries)
}

struct Labels<'a> {
    defaults: LabelStyle<'a>,
    entries: BoundedVec<Option<Node<'a>>>,
}
#[derive(Default, Copy, Clone)]
struct LabelStyle<'a> {
    flags: [bool; 6],
    text: Option<Node<'a>>,
    position: &'a str,
    layout: Option<Node<'a>>,
}
impl<'a> LabelStyle<'a> {
    fn apply(mut self, n: Node<'a>) -> Self {
        for (flag, key) in self.flags.iter_mut().zip([
            "delete",
            "showSerName",
            "showCatName",
            "showVal",
            "showPercent",
            "showBubbleSize",
        ]) {
            if n.child(key).is_some() {
                *flag = n.flag(key);
            }
        }
        self.text = n.child("tx").or(self.text);
        self.layout = n
            .child("layout")
            .and_then(|n| n.child("manualLayout"))
            .or(self.layout);
        if !n.val("dLblPos").is_empty() {
            self.position = n.val("dLblPos")
        }
        self
    }
}
impl<'a> Labels<'a> {
    fn read(node: Node<'a>, f: &mut Fuel) -> Result<Option<Self>> {
        let Some(n) = node.child("dLbls") else {
            return Ok(None);
        };
        Ok(Some(Self {
            defaults: LabelStyle::default().apply(n),
            entries: indexed(n, "dLbl", f)?,
        }))
    }
}

enum Magnitude<'a> {
    Fixed(f64),
    Percentage(f64),
    Custom([BoundedVec<Option<&'a str>>; 2]),
}
struct Errors<'a> {
    x: bool,
    cap: i64,
    direction: &'a str,
    magnitude: Magnitude<'a>,
}
impl<'a> Errors<'a> {
    fn read(e: Node<'a>, series: &Series<'a>, horizontal: bool, f: &mut Fuel) -> Result<Self> {
        let v = value(e, "val", 1.).abs();
        let x = match e.val("errDir") {
            "x" => !horizontal,
            "y" => horizontal,
            _ => false,
        };
        let magnitude = match e.val("errValType") {
            "percentage" => Magnitude::Percentage(v / 100.),
            "stdErr" | "stdDev" => {
                let raw = |pt: &Datum<'_>| if x { pt.x } else { pt.raw };
                let len = series.points.len().max(1) as f64;
                f.step(2 * series.points.len())?;
                let mean = series.points.iter().map(raw).sum::<f64>() / len;
                let sum = series
                    .points
                    .iter()
                    .map(|pt| {
                        let d = raw(pt) - mean;
                        d * d
                    })
                    .sum::<f64>();
                let sd = math::sqrt(sum / (len - 1.).max(1.));
                Magnitude::Fixed(if e.val("errValType") == "stdErr" {
                    sd / math::sqrt(len)
                } else {
                    v * sd
                })
            }
            "cust" => Magnitude::Custom([cache(e.child("minus"), f)?, cache(e.child("plus"), f)?]),
            _ => Magnitude::Fixed(v),
        };
        Ok(Self {
            x,
            cap: if e.flag("noEndCap") { 0 } else { 25400 },
            direction: e.val("errBarType"),
            magnitude,
        })
    }
    fn values(&self, p: &Datum<'_>) -> [f64; 2] {
        let [minus, plus] = match &self.magnitude {
            Magnitude::Fixed(v) => [*v; 2],
            Magnitude::Percentage(v) => [v * (if self.x { p.x } else { p.raw }).abs(); 2],
            Magnitude::Custom(caches) => core::array::from_fn(|i| {
                caches[i]
                    .get(p.i)
                    .copied()
                    .flatten()
                    .and_then(number)
                    .unwrap_or(0.)
                    .abs()
            }),
        };
        match self.direction {
            "plus" => [0., plus],
            "minus" => [minus, 0.],
            _ => [minus, plus],
        }
    }
}

impl Layout<'_> {
    fn error_bars(
        &mut self,
        e: &Errors<'_>,
        (s, p): (&Series<'_>, &Datum<'_>),
        axes: [&Axis<'_>; 2],
        at: Point,
        id: &str,
        f: &mut Fuel,
    ) -> Result<()> {
        let x = e.x;
        let axis = axes[usize::from(!x)];
        let value = if x { p.x } else { p.y };
        let [minus, plus] = e.values(p);
        let a = axis.at(value - minus, self.plot);
        let b = axis.at(value + plus, self.plot);
        let cap = e.cap;
        let pt = |t, offset| {
            if axis.vertical() {
                (at.0 + offset, t)
            } else {
                (t, at.1 + offset)
            }
        };
        self.line(pt(a, 0), pt(b, 0), s.color, f)?;
        if cap > 0 {
            for v in [a, b] {
                self.line(pt(v, -cap), pt(v, cap), s.color, f)?
            }
        }
        let (x, y) = pt(a.min(b), -cap);
        let (r, d) = pt(a.max(b), cap);
        self.record(Role::ErrorBar, id, [x, y, r - x, d - y], None, 0, f)
    }
    fn mark(
        &mut self,
        labels: Option<&Labels<'_>>,
        (s, p): (&Series<'_>, &Datum<'_>),
        id: &str,
        r: Rect,
        percent: Option<f64>,
        f: &mut Fuel,
    ) -> Result<()> {
        self.record(Role::DataMark, id, r, None, 0, f)?;
        let Some(labels) = labels else { return Ok(()) };
        let style = labels
            .entries
            .get(p.i)
            .copied()
            .flatten()
            .map_or(labels.defaults, |n| labels.defaults.apply(n));
        let [delete, name, category, show_value, show_percent, bubble] = style.flags;
        if delete {
            return Ok(());
        }
        let mut text = if let Some(tx) = style.text {
            tx.words(f)?
        } else {
            String::new()
        };
        if text.is_empty() {
            f.reserve(1024 + 2 * s.name.len() + 2 * p.category.len())?;
            let mut add = |piece: &str| {
                if !text.is_empty() {
                    text.push_str(", ")
                }
                text.push_str(piece)
            };
            if name {
                add(&s.name)
            }
            if category {
                add(p.category)
            }
            if show_value || (show_percent && percent.is_none()) {
                add(&p.raw.to_string())
            }
            if show_percent && let Some(percent) = percent {
                add(&format!("{}%", round(100. * percent)))
            }
            if bubble {
                add(&p.bubble.to_string())
            }
        }
        if !text.is_empty() {
            self.data_label(style.position, style.layout, id, &text, r, f)?
        }
        Ok(())
    }
    fn pie(&mut self, idx: usize, g: &Group<'_>, f: &mut Fuel) -> Result<()> {
        let [x, y, w, h] = self.plot;
        let mid = (x as f64 + w as f64 / 2., y as f64 + h as f64 / 2.);
        let hole = if g.kind == Kind::Pie {
            0.
        } else {
            percentage(g.node, "holeSize", 50.).clamp(10., 90.) / 100.
        };
        let rings = if g.kind == Kind::Pie {
            1
        } else {
            g.series.len().max(1)
        };
        let defaults = Labels::read(g.node, f)?;
        for (si, s) in g.series.iter().take(rings).enumerate() {
            let labels = Labels::read(s.node, f)?;
            let entries = indexed(s.node, "dPt", f)?;
            f.step(s.points.len() + 1)?;
            let total = s.points.iter().map(|p| p.raw.abs()).sum::<f64>();
            if total == 0. {
                continue;
            }
            let series_explosion = value(s.node, "explosion", 0.).clamp(0., 400.);
            let mut explosion = series_explosion;
            for d in s.node.children().filter(|d| d.name() == "dPt") {
                f.step(1)?;
                explosion = explosion.max(value(d, "explosion", 0.).clamp(0., 400.));
            }
            let radius = w.min(h) as f64 / 2. / (1. + explosion / 100.);
            let step = radius * (1. - hole) / rings as f64;
            let inner = hole * radius + si as f64 * step;
            let mut start = value(g.node, "firstSliceAng", 0.).clamp(0., 360.) - 90.;
            for p in s.points.iter() {
                f.step(1)?;
                let share = p.raw.abs() / total;
                let span = 360. * share;
                let d = entries.get(p.i).copied().flatten();
                let exp = d
                    .and_then(|n| number(n.val("explosion")))
                    .unwrap_or(series_explosion)
                    .clamp(0., 400.);
                let center = point_on(mid, radius * exp / 100., start + span / 2.);
                let color = if let Some(c) = d.and_then(|d| d.child("spPr")) {
                    self.theme.paint(c, f)?
                } else {
                    None
                }
                .unwrap_or(self.theme.colors[4 + p.i % 6]);
                let (path, r) = sector(center, inner + step, inner, start, span, color, f)?;
                self.out.paths.push(path, f)?;
                f.reserve(64)?;
                self.mark(
                    labels.as_ref().or(defaults.as_ref()),
                    (s, p),
                    &format!("{idx}:{si}:{}", p.i),
                    r,
                    Some(share),
                    f,
                )?;
                start += span;
            }
        }
        Ok(())
    }
    pub(super) fn plot_group(
        &mut self,
        idx: usize,
        g: &Group<'_>,
        axes: &[Axis<'_>],
        f: &mut Fuel,
    ) -> Result<()> {
        if g.kind.round() {
            return self.pie(idx, g, f);
        }
        let axis = |id: &str| {
            axes.iter()
                .find(|a| a.id == id)
                .ok_or(InvalidChart("missing axis"))
        };
        let (x_axis, y_axis) = (axis(g.axis[0])?, axis(g.axis[1])?);
        let span = if g.horizontal {
            self.plot[3]
        } else {
            self.plot[2]
        };
        let divisions = if x_axis.between {
            g.count
        } else {
            g.count.saturating_sub(1)
        };
        let band = span as f64 / divisions.max(1) as f64;
        let gap = percentage(g.node, "gapWidth", 150.).clamp(0., 500.) / 100.;
        let overlap = percentage(g.node, "overlap", if g.stack { 100. } else { 0. })
            .clamp(-100., 100.)
            / 100.;
        let n = g.series.len().max(1) as f64;
        let bar = band / (1. + (n - 1.) * (1. - overlap) + gap);
        let mut largest = 0_f64;
        for s in g.series.iter() {
            f.step(s.points.len() + 1)?;
            for p in s.points.iter() {
                largest = largest.max(p.bubble.abs())
            }
        }
        let defaults = Labels::read(g.node, f)?;
        let bubble_scale = value(g.node, "bubbleScale", 100.).clamp(0., 300.);
        let by_width = g.node.val("sizeRepresents") == "w";
        let connected = matches!(g.kind, Kind::Line | Kind::Area)
            || (g.kind == Kind::Scatter
                && matches!(
                    g.node.val("scatterStyle"),
                    "line" | "lineMarker" | "smooth" | "smoothMarker"
                ));
        for (si, s) in g.series.iter().enumerate() {
            f.step(1)?;
            let labels = Labels::read(s.node, f)?;
            let marker = s.node.child("marker");
            let marker_radius =
                if g.kind == Kind::Area || marker.is_some_and(|m| m.val("symbol") == "none") {
                    0
                } else {
                    round(marker.map_or(5., |n| value(n, "size", 5.)).clamp(2., 72.) * 6350.)
                };
            let mut errors = BoundedVec::new();
            for e in s.node.children().filter(|e| e.name() == "errBars") {
                errors.push(Errors::read(e, s, g.horizontal, f)?, f)?;
            }
            let mut polyline =
                EvaluatedPath::new((g.kind == Kind::Area).then_some(s.color), Some(s.color));
            let offset = (si as f64 - (n - 1.) / 2.) * bar * (1. - overlap);
            let point = |a, b| if g.horizontal { (b, a) } else { (a, b) };
            let mut start = 0;
            for (pi, p) in s.points.iter().enumerate() {
                f.step(1)?;
                f.reserve(64)?;
                let id = format!("{idx}:{si}:{}", p.i);
                let cat = x_axis.at(p.x, self.plot);
                let val = y_axis.at(p.y, self.plot);
                let (x, y) = point(cat, val);
                if connected {
                    polyline.push(
                        if pi == start {
                            PathOp::MoveTo(x, y)
                        } else {
                            PathOp::LineTo(x, y)
                        },
                        f,
                    )?
                }
                let r = if g.kind == Kind::Bar {
                    let bottom = y_axis.at(p.base, self.plot);
                    let a = cat + round(offset - bar / 2.);
                    let b = cat + round(offset + bar / 2.);
                    let (x, y) = point(a, val.min(bottom));
                    let (w, h) = point(b - a, (bottom - val).abs());
                    let mut path = EvaluatedPath::new(Some(s.color), None);
                    path.polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], f)?;
                    self.out.paths.push(path, f)?;
                    [x, y, w, h]
                } else {
                    let radius = if g.kind == Kind::Bubble {
                        let q = p.bubble.abs() / largest.max(f64::MIN_POSITIVE);
                        let k = if by_width { q } else { math::sqrt(q) };
                        round(self.plot[2].min(self.plot[3]) as f64 * k * bubble_scale / 800.)
                    } else {
                        marker_radius
                    };
                    if radius > 0 {
                        let mut marker = EvaluatedPath::new(Some(s.color), None);
                        marker.push(PathOp::MoveTo(x + radius, y), f)?;
                        arc(
                            &mut marker,
                            ((x + radius) as f64, y as f64),
                            (radius as f64, radius as f64),
                            0.,
                            360.,
                            f,
                        )?;
                        marker.push(PathOp::Close, f)?;
                        self.out.paths.push(marker, f)?;
                    }
                    [x - radius, y - radius, 2 * radius, 2 * radius]
                };
                self.mark(
                    labels.as_ref().or(defaults.as_ref()),
                    (s, p),
                    &id,
                    r,
                    g.percent.then_some((p.y - p.base).abs()),
                    f,
                )?;
                for e in errors.iter() {
                    self.error_bars(
                        e,
                        (s, p),
                        [x_axis, y_axis],
                        if g.kind == Kind::Bar {
                            point(cat + round(offset), val)
                        } else {
                            (x, y)
                        },
                        &id,
                        f,
                    )?;
                }
                if connected
                    && s.points
                        .get(pi + 1)
                        .is_none_or(|next| !g.span_blanks && next.i != p.i + 1)
                {
                    if g.kind == Kind::Area {
                        for p in s.points[start..=pi].iter().rev() {
                            let (x, y) =
                                point(x_axis.at(p.x, self.plot), y_axis.at(p.base, self.plot));
                            polyline.push(PathOp::LineTo(x, y), f)?;
                        }
                        polyline.push(PathOp::Close, f)?;
                    }
                    start = pi + 1;
                }
            }
            if !polyline.ops.is_empty() {
                self.out.paths.push(polyline, f)?;
            }
        }
        Ok(())
    }
}
