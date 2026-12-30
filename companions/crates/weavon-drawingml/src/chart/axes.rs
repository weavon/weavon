use super::*;
fn floor(v: f64) -> f64 {
    if v.abs() > 9e15 {
        return v;
    }
    let i = v as i64 as f64;
    if i > v { i - 1. } else { i }
}
pub(super) fn nice(x: f64) -> f64 {
    let base = math::pow10(math::decimal_exponent(x).unwrap_or(0));
    let ratio = x / base;
    base * if ratio <= 1. {
        1.
    } else if ratio <= 2. {
        2.
    } else if ratio <= 5. {
        5.
    } else {
        10.
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    pub min: f64,
    pub max: f64,
    pub major: f64,
    pub minor: f64,
    pub log_base: Option<f64>,
    pub reversed: bool,
}
impl Scale {
    pub fn fraction(&self, x: f64) -> f64 {
        let value = if self.log_base.is_some() {
            (math::log10(x.max(self.min)) - math::log10(self.min))
                / (math::log10(self.max) - math::log10(self.min))
        } else {
            (x - self.min) / (self.max - self.min)
        };
        let v = value.clamp(0., 1.);
        if self.reversed { 1. - v } else { v }
    }
}
pub fn linear_scale(min: f64, max: f64, zero: bool) -> Result<Scale> {
    Range {
        lo: min,
        hi: max,
        zero,
        ..Range::default()
    }
    .scale(None)
}
#[derive(Default)]
struct Range {
    lo: f64,
    hi: f64,
    positive: Option<f64>,
    zero: bool,
    percent: bool,
}
impl Range {
    fn add(&mut self, v: f64) {
        self.lo = self.lo.min(v);
        self.hi = self.hi.max(v);
        if v > 0. {
            self.positive = Some(self.positive.map_or(v, |x| x.min(v)))
        }
    }
    fn scale(&self, node: Option<Node<'_>>) -> Result<Scale> {
        let scaling = node.and_then(|n| n.child("scaling"));
        let get = |k| scaling.and_then(|n| number(n.val(k)));
        let reversed = scaling.is_some_and(|n| n.val("orientation") == "maxMin");
        let lo = get("min");
        let hi = get("max");
        let base = get("logBase");
        let unit = node
            .and_then(|n| number(n.val("majorUnit")))
            .filter(|x| *x > 0.);
        let minor = node
            .and_then(|n| number(n.val("minorUnit")))
            .filter(|x| *x > 0.);
        let (a, b) = if self.lo == f64::INFINITY {
            (0., 1.)
        } else {
            (self.lo, self.hi)
        };
        if !a.is_finite() || !b.is_finite() || a > b {
            return Err(InvalidChart("axis data"));
        }
        let (min, max, major) = if let Some(base) = base {
            if !(2.0..=1000.).contains(&base) {
                return Err(InvalidChart("log base"));
            }
            let log = |v| math::log10(v) / math::log10(base);
            let pow = |n: f64| {
                if base == 10. {
                    math::pow10(n as i32)
                } else {
                    math::powf(base, n)
                }
            };
            let min = lo.unwrap_or_else(|| pow(floor(log(self.positive.unwrap_or(1.)))));
            let max = hi.unwrap_or_else(|| pow(-floor(-log(b.max(min * base)))));
            if min <= 0. {
                return Err(InvalidChart("log domain"));
            }
            (min, max, unit.unwrap_or(1.))
        } else if node.is_some_and(|n| n.name() == "dateAx") {
            let min = lo.unwrap_or(a);
            let max = hi.unwrap_or_else(|| b.max(min + 1.));
            (min, max, unit.unwrap_or(1.))
        } else {
            let delta = if b > a { b - a } else { a.abs().max(1.) };
            let mut l = lo.unwrap_or(a - delta * 0.05);
            let mut h = hi.unwrap_or(b + delta * 0.05);
            if self.zero {
                if lo.is_none() && a >= 0. {
                    l = 0.
                }
                if hi.is_none() && b <= 0. && a < 0. {
                    h = 0.
                }
            }
            if self.percent {
                if hi.is_none() && (b > 0. || a == 0.) {
                    h = 1.
                }
                if lo.is_none() && a < 0. {
                    l = -1.
                }
            }
            if h <= l && hi.is_none() {
                h = l + delta
            }
            if l >= h && lo.is_none() {
                l = h - delta
            }
            let step = unit.unwrap_or_else(|| nice(((h - l) / 5.).max(1e-290)));
            if lo.is_none() {
                l = floor(l / step) * step
            }
            if hi.is_none() {
                h = -floor(-h / step) * step
            }
            (l, h, step)
        };
        if min >= max || !min.is_finite() || !max.is_finite() || !major.is_finite() || major <= 0. {
            return Err(InvalidChart("axis range"));
        }
        Ok(Scale {
            min,
            max,
            major,
            minor: minor.unwrap_or(major / 5.),
            log_base: base,
            reversed,
        })
    }
}
type Ticks = BoundedVec<(f64, String)>;
pub(super) struct Axis<'a> {
    pub id: &'a str,
    pub node: Option<Node<'a>>,
    pub side: &'a str,
    pub scale: Scale,
    pub ticks: Ticks,
    pub outer: BoundedVec<Ticks>,
    calendar: Option<dates::Calendar>,
    pub cross: &'a str,
    pub rotation: i32,
    pub hidden: bool,
    pub category: bool,
    pub between: bool,
}
impl Axis<'_> {
    pub fn vertical(&self) -> bool {
        matches!(self.side, "l" | "r")
    }
    pub fn at(&self, v: f64, plot: Rect) -> i64 {
        let [x, y, w, h] = plot;
        let t = self.scale.fraction(v);
        if self.vertical() {
            y + round(h as f64 * (1. - t))
        } else {
            x + round(w as f64 * t)
        }
    }
    pub fn crossing(&self, other: &Axis<'_>, plot: Rect) -> i64 {
        let n = self.node;
        let v = if let Some(v) = n.and_then(|n| number(n.val("crossesAt"))) {
            if other.category { v - 1. } else { v }
        } else {
            match n.map_or("", |n| n.val("crosses")) {
                "max" => other.scale.max,
                "min" => other.scale.min,
                "autoZero" => 0.,
                _ if self.side == "r" || self.side == "t" => other.scale.max,
                _ if other.category => other.scale.min,
                _ => 0.,
            }
        };
        other.at(v, plot)
    }
}
fn tick_value(scale: Scale, factor: f64, calendar: Option<dates::Calendar>, minor: bool) -> f64 {
    if let Some(dates) = calendar {
        return dates.at(scale.min, factor, minor);
    }
    match scale.log_base {
        Some(10.) if factor == floor(factor) => scale.min * math::pow10(factor as i32),
        Some(b) => scale.min * math::powf(b, factor),
        None => scale.min + factor,
    }
}
impl Layout<'_> {
    pub(super) fn tick_marks(&mut self, a: &Axis<'_>, origin: i64, f: &mut Fuel) -> Result<()> {
        let Some(node) = a.node else { return Ok(()) };
        for (key, unit, len) in [
            ("majorTickMark", a.scale.major, 25400),
            ("minorTickMark", a.scale.minor, 12700),
        ] {
            let sign = if matches!(a.side, "l" | "t") { -1 } else { 1 };
            let (from, to) = match node.val(key) {
                "in" => (0, -sign * len),
                "out" => (0, sign * len),
                "cross" => (-len, len),
                _ => continue,
            };
            for i in 0..=MAX_SERIES_POINTS {
                f.step(1)?;
                let factor = i as f64 * unit;
                let minor = key == "minorTickMark";
                let v = tick_value(a.scale, factor, a.calendar, minor);
                if v > a.scale.max + a.scale.max.abs() * 1e-12 || !v.is_finite() {
                    break;
                }
                if i == MAX_SERIES_POINTS {
                    return Err(InvalidChart("tick limit"));
                }
                if minor && a.ticks.binary_search_by(|(x, _)| x.total_cmp(&v)).is_ok() {
                    continue;
                }
                let pos = a.at(v, self.plot);
                let point = |d| {
                    if a.vertical() {
                        (origin + d, pos)
                    } else {
                        (pos, origin + d)
                    }
                };
                self.line(point(from), point(to), Color::BLACK, f)?;
            }
        }
        Ok(())
    }
}
fn ticks(
    scale: Scale,
    calendar: Option<dates::Calendar>,
    percent: bool,
    f: &mut Fuel,
) -> Result<Ticks> {
    let mut result = BoundedVec::new();
    for i in 0..=MAX_SERIES_POINTS {
        f.step(1)?;
        let factor = i as f64 * scale.major;
        let mut v = tick_value(scale, factor, calendar, false);
        if v > scale.max + scale.max.abs() * 1e-12 || !v.is_finite() {
            break;
        }
        if i == MAX_SERIES_POINTS {
            return Err(InvalidChart("tick limit"));
        }
        if v.abs() < scale.major * 1e-12 && scale.log_base.is_none() {
            v = 0.
        }
        f.reserve(384)?;
        let text = if percent {
            format!("{}%", round(100. * v))
        } else if v.abs() > 1e12 || (v != 0. && v.abs() < 1e-6) {
            format!("{v:e}")
        } else {
            let mut s = format!("{v:.10}");
            s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
            s
        };
        result.push((v, text), f)?;
    }
    Ok(result)
}
fn inherit_categories<'a>(
    group: &Group<'a>,
    shared: &mut BoundedVec<Option<&'a str>>,
    f: &mut Fuel,
) -> Result<()> {
    for series in group.series.iter() {
        f.step(1 + series.categories.len())?;
        for (i, &cat) in series.categories.iter().enumerate() {
            if shared.len() == i {
                shared.push(None, f)?;
            }
            if shared[i].is_none() {
                shared[i] = cat.filter(|s| !s.is_empty());
            }
        }
    }
    Ok(())
}

fn prepare_axes<'a>(area: Node<'a>, groups: &mut [Group<'a>], f: &mut Fuel) -> Result<()> {
    let mut axes = BoundedVec::new();
    for node in area
        .children()
        .filter(|n| matches!(n.name(), "catAx" | "valAx" | "dateAx"))
    {
        if axes.len() >= 64 {
            return Err(InvalidChart("axis limit"));
        }
        axes.push((node.val("axId"), node), f)?;
    }
    for &(id, node) in axes.iter() {
        let date = node.name() == "dateAx";
        let category = node.name() == "catAx";
        let logarithmic = node
            .child("scaling")
            .is_some_and(|n| n.child("logBase").is_some());
        if !date && !category && !logarithmic {
            continue;
        }
        let mut shared = BoundedVec::new();
        f.step(groups.len() * 2)?;
        if date || category {
            for group in groups
                .iter()
                .filter(|g| g.axis[0] == id && !g.kind.numeric_x())
            {
                inherit_categories(group, &mut shared, f)?;
            }
        }
        if date && shared.iter().all(Option::is_none) {
            for g in groups
                .iter()
                .filter(|g| !g.kind.numeric_x() && !g.kind.round() && g.axis[0] != id)
            {
                f.step(axes.len() + 1)?;
                if axes
                    .iter()
                    .any(|&(other, axis)| other == g.axis[0] && axis.name() == "dateAx")
                {
                    inherit_categories(g, &mut shared, f)?;
                    if shared.iter().any(Option::is_some) {
                        break;
                    }
                }
            }
        }
        for g in groups
            .iter_mut()
            .filter(|g| g.axis.contains(&id) && !g.kind.round())
        {
            for s in g.series.iter_mut() {
                f.step(1 + s.points.len())?;
                if g.axis[0] == id && (date || category) {
                    for p in &mut s.points {
                        if p.category.is_empty() || (category && g.kind.numeric_x()) {
                            p.category = shared.get(p.i).copied().flatten().unwrap_or("");
                        }
                        if category {
                            p.x = p.i as f64;
                        } else {
                            f.step(p.category.len())?;
                            p.x = number(p.category).ok_or(InvalidChart("missing date"))?;
                        }
                    }
                }
                if logarithmic {
                    s.points.retain(|p| {
                        if g.axis[0] == id {
                            p.x > 0.
                        } else {
                            p.y > 0. && p.raw > 0.
                        }
                    });
                }
            }
        }
    }
    Ok(())
}

fn outer_levels(node: Node<'_>, count: usize, f: &mut Fuel) -> Result<BoundedVec<Ticks>> {
    let mut levels = BoundedVec::new();
    for level in node.children().filter(|n| n.name() == "lvl").skip(1) {
        let values = cache(Some(level), f)?;
        let mut ticks = Ticks::new();
        let mut end = count;
        for (i, entry) in values.iter().take(count).enumerate().rev() {
            f.step(1)?;
            if let Some(text) = entry {
                ticks.push(((i + end - 1) as f64 / 2., string(text, f)?), f)?;
                end = i;
            }
        }
        ticks.reverse();
        if !ticks.is_empty() {
            levels.push(ticks, f)?
        }
    }
    Ok(levels)
}
pub(super) fn solve<'a>(
    area: Node<'a>,
    groups: &mut [Group<'a>],
    date1904: bool,
    f: &mut Fuel,
) -> Result<BoundedVec<Axis<'a>>> {
    prepare_axes(area, groups, f)?;
    let mut axes: BoundedVec<Axis<'a>> = BoundedVec::new();
    for g in groups.iter().filter(|g| !g.kind.round()) {
        for dim in 0..2 {
            f.step(axes.len() + 1)?;
            let id = g.axis[dim];
            if axes.iter().any(|a| a.id == id) {
                continue;
            }
            if axes.len() >= 64 {
                return Err(InvalidChart("axis limit"));
            }
            let node = area
                .children()
                .find(|n| matches!(n.name(), "catAx" | "valAx" | "dateAx") && n.val("axId") == id);
            let vertical = (dim == 1) != g.horizontal;
            let side = match node.map_or("", |n| n.val("axPos")) {
                s @ ("l" | "r" | "b" | "t") => s,
                _ if vertical => "l",
                _ => "b",
            };
            let category = node.map_or(dim == 0 && !g.kind.numeric_x(), |n| n.name() == "catAx");
            let mut levels = None;
            let mut calendar = None;
            let mut outer = BoundedVec::new();
            let mut range = Range {
                lo: f64::INFINITY,
                hi: f64::NEG_INFINITY,
                ..Range::default()
            };
            let mut cats = BoundedVec::new();
            let mut between = false;
            for group in groups.iter() {
                f.step(1)?;
                if group.axis[dim] != id || group.kind.round() {
                    continue;
                }
                range.zero |=
                    dim == 1 && (group.percent || matches!(group.kind, Kind::Bar | Kind::Area));
                range.percent |= dim == 1 && group.percent;
                between |= group.kind == Kind::Bar;
                if category {
                    while cats.len() < group.count {
                        f.step(1)?;
                        cats.push("", f)?
                    }
                }
                for series in group.series.iter() {
                    if category {
                        if group.kind.numeric_x() {
                            continue;
                        }
                        if levels.is_none() {
                            levels = series
                                .node
                                .child("cat")
                                .and_then(|n| n.find("multiLvlStrCache"));
                        }
                        for (slot, entry) in cats.iter_mut().zip(series.categories.iter()) {
                            f.step(1)?;
                            if slot.is_empty() {
                                *slot = entry.unwrap_or("")
                            }
                        }
                    } else {
                        for p in series.points.iter() {
                            f.step(1)?;
                            range.add(if dim == 0 { p.x } else { p.y })
                        }
                    }
                }
            }
            let cross = node
                .map(|n| n.val("crossAx"))
                .filter(|v| !v.is_empty())
                .unwrap_or(g.axis[1 - dim]);
            let cross_between = area
                .children()
                .find(|n| n.val("axId") == cross)
                .map_or("", |n| n.val("crossBetween"));
            if !cross_between.is_empty() {
                between = cross_between == "between"
            }
            let (scale, ticks) = if category {
                between |= cats.len() <= 1;
                let margin = if between { 0.5 } else { 0. };
                let mut scale = Scale {
                    min: -margin,
                    max: cats.len().max(1) as f64 - 1. + margin,
                    major: node.map_or(1., |n| integer(n, "tickMarkSkip", 1).max(1) as f64),
                    minor: 1.,
                    log_base: None,
                    reversed: false,
                };
                scale.reversed = node
                    .and_then(|n| n.child("scaling"))
                    .is_some_and(|n| n.val("orientation") == "maxMin");
                let mut ticks = BoundedVec::new();
                let skip = node.map_or(1, |n| integer(n, "tickLblSkip", 1).max(1));
                for (i, &cat) in cats.iter().enumerate().step_by(skip) {
                    f.step(1)?;
                    let label = if cat.is_empty() {
                        f.reserve(24)?;
                        (i + 1).to_string()
                    } else {
                        string(cat, f)?
                    };
                    ticks.push((i as f64, label), f)?;
                }
                if let Some(levels) =
                    levels.filter(|_| !node.is_some_and(|n| n.flag("noMultiLvlLbl")))
                {
                    outer = outer_levels(levels, cats.len(), f)?;
                }
                (scale, ticks)
            } else {
                let mut scale = range.scale(node)?;
                if let Some(date) = node.filter(|n| n.name() == "dateAx") {
                    calendar = Some(dates::Calendar::new(date, &mut scale, date1904)?);
                }
                (scale, ticks(scale, calendar, range.percent, f)?)
            };
            let rotation = node
                .and_then(|n| n.child("txPr"))
                .and_then(|n| n.find("bodyPr"))
                .map_or(Ok(0), |n| n.geometry_int("rot"))?
                .clamp(-21600000, 21600000) as i32;
            let hidden = node.is_some_and(|n| n.flag("delete"))
                || (node.is_none()
                    && area
                        .children()
                        .any(|n| matches!(n.name(), "catAx" | "valAx" | "dateAx")));
            axes.push(
                Axis {
                    id,
                    node,
                    side,
                    scale,
                    ticks,
                    calendar,
                    outer,
                    cross,
                    rotation,
                    hidden,
                    category,
                    between,
                },
                f,
            )?;
        }
    }
    Ok(axes)
}
