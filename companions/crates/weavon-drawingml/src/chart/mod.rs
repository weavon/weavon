pub mod axes;
mod dates;
mod labels;
mod plot;
use crate::{
    BoundedVec, ChartBox, ChartBoxRole as Role, Color,
    DrawingError::InvalidChart,
    EvaluatedDrawing, EvaluatedLabel, EvaluatedPath, Fuel, LabelMeasurer, MAX_SERIES_POINTS,
    PathOp, Result, ThemePalette, nested, string,
    units::{LIMIT, Point, Rect, frame, round},
    xml::{Document, Node},
};
use alloc::{
    format,
    string::{String, ToString},
};
use weavon_base::math;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bar,
    Line,
    Area,
    Scatter,
    Bubble,
    Pie,
    Doughnut,
}
impl Kind {
    fn round(self) -> bool {
        matches!(self, Self::Pie | Self::Doughnut)
    }
    fn numeric_x(self) -> bool {
        matches!(self, Self::Scatter | Self::Bubble)
    }
}
fn number(v: &str) -> Option<f64> {
    v.trim()
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite() && x.abs() <= 1e100)
}
fn value(n: Node<'_>, key: &str, default: f64) -> f64 {
    number(n.val(key)).unwrap_or(default)
}
fn percentage(n: Node<'_>, key: &str, default: f64) -> f64 {
    let raw = n.val(key);
    number(raw.strip_suffix('%').unwrap_or(raw)).unwrap_or(default)
}
fn integer(n: Node<'_>, key: &str, default: usize) -> usize {
    n.val(key).parse::<u32>().map_or(default, |v| v as usize)
}
fn cache<'a>(n: Option<Node<'a>>, f: &mut Fuel) -> Result<BoundedVec<Option<&'a str>>> {
    let mut points = BoundedVec::new();
    if let Some(n) = n {
        let cache = n
            .all()
            .find(|e| {
                matches!(
                    e.name(),
                    "numCache" | "strCache" | "strLit" | "numLit" | "lvl"
                )
            })
            .unwrap_or(n);
        let index = |raw: &str| {
            raw.parse::<u32>()
                .map(|n| n as usize)
                .map_err(|_| InvalidChart("point limit"))
        };
        let size = cache
            .child("ptCount")
            .map_or(Ok(0), |e| index(e.get("val")))?;
        if size > MAX_SERIES_POINTS {
            return Err(InvalidChart("point limit"));
        }
        points.try_reserve_exact(size, f)?;
        let mut supplied = 0;
        for p in cache.children().filter(|c| c.name() == "pt") {
            f.step(1)?;
            supplied += 1;
            if supplied > MAX_SERIES_POINTS {
                return Err(InvalidChart("point limit"));
            }
            let i = p.attr("idx").map_or(Ok(points.len()), index)?;
            if i >= MAX_SERIES_POINTS {
                return Err(InvalidChart("point limit"));
            }
            while points.len() <= i {
                f.step(1)?;
                points.push(None, f)?
            }
            points[i] = p.child("v").map(Node::text);
        }
        while points.len() < size {
            f.step(1)?;
            points.push(None, f)?
        }
    }
    Ok(points)
}
struct Datum<'a> {
    i: usize,
    category: &'a str,
    x: f64,
    y: f64,
    base: f64,
    raw: f64,
    bubble: f64,
}
struct Series<'a> {
    node: Node<'a>,
    name: String,
    points: alloc::vec::Vec<Datum<'a>>,
    categories: BoundedVec<Option<&'a str>>,
    order: (usize, usize, usize),
    color: Color,
}
struct Group<'a> {
    node: Node<'a>,
    kind: Kind,
    series: BoundedVec<Series<'a>>,
    count: usize,
    axis: [&'a str; 2],
    horizontal: bool,
    stack: bool,
    percent: bool,
    span_blanks: bool,
}
impl<'a> Group<'a> {
    fn parse(
        node: Node<'a>,
        kind: Kind,
        blanks: &str,
        total: &mut usize,
        theme: &ThemePalette,
        f: &mut Fuel,
    ) -> Result<Self> {
        let percent = node.val("grouping") == "percentStacked";
        let stack = percent || node.val("grouping") == "stacked";
        let mut ids = node
            .children()
            .filter(|c| c.name() == "axId")
            .map(|c| c.get("val"));
        let axis = [ids.next().unwrap_or("x"), ids.next().unwrap_or("y")];
        let mut series = BoundedVec::new();
        let mut count = 0;
        for s in node.children().filter(|c| c.name() == "ser") {
            f.step(1)?;
            let y = cache(s.child("val").or_else(|| s.child("yVal")), f)?;
            let x = cache(s.child(if kind.numeric_x() { "xVal" } else { "cat" }), f)?;
            let sizes = cache(s.child("bubbleSize"), f)?;
            let len = y.len().max(x.len()).max(sizes.len());
            *total += len.max(1);
            if *total > MAX_SERIES_POINTS {
                return Err(InvalidChart("point limit"));
            }
            count = count.max(len);
            let mut points = BoundedVec::new();
            for i in 0..len {
                let raw = y.get(i).copied().flatten().unwrap_or("").trim();
                f.step(1)?;
                let Some(v) =
                    number(raw).or_else(|| (blanks == "zero" && raw.is_empty()).then_some(0.))
                else {
                    continue;
                };
                let cat = x.get(i).copied().flatten().unwrap_or("");
                let xx = if kind.numeric_x() {
                    let Some(x) = number(cat) else { continue };
                    x
                } else {
                    i as f64
                };
                let bubble = sizes
                    .get(i)
                    .copied()
                    .flatten()
                    .and_then(number)
                    .unwrap_or(1.);
                points.push(
                    Datum {
                        i,
                        category: cat,
                        x: xx,
                        y: v,
                        base: 0.,
                        raw: v,
                        bubble,
                    },
                    f,
                )?;
            }
            let mut name = if let Some(tx) = s.child("tx") {
                tx.words(f)?
            } else {
                String::new()
            };
            if name.is_empty() {
                f.reserve(32)?;
                name = format!("Series {}", series.len() + 1)
            }
            let idx = integer(s, "idx", series.len());
            let color = if let Some(fill) = s.child("spPr").and_then(Node::fill) {
                theme.paint(fill, f)?
            } else {
                None
            }
            .unwrap_or(theme.colors[4 + idx % 6]);
            series.push(
                Series {
                    node: s,
                    name,
                    points: points.into_vec(),
                    categories: x,
                    order: (integer(s, "order", series.len()), idx, series.len()),
                    color,
                },
                f,
            )?;
        }
        f.step(series.len().saturating_mul(13))?;
        series.sort_unstable_by_key(|s| s.order);
        if stack {
            let mut sums = BoundedVec::new();
            for _ in 0..count {
                f.step(1)?;
                sums.push([0.; 3], f)?
            }
            for s in series.iter() {
                for pt in s.points.iter() {
                    f.step(1)?;
                    sums[pt.i][2] += pt.raw.abs()
                }
            }
            for s in series.iter_mut() {
                for pt in s.points.iter_mut() {
                    f.step(1)?;
                    let sum = &mut sums[pt.i];
                    let slot = usize::from(kind != Kind::Line && pt.raw < 0.);
                    pt.base = sum[slot];
                    let v = if percent && sum[2] > 0. {
                        pt.raw / sum[2]
                    } else {
                        pt.raw
                    };
                    sum[slot] += v;
                    pt.y = sum[slot];
                }
            }
        }
        Ok(Self {
            node,
            kind,
            series,
            count,
            axis,
            horizontal: node.val("barDir") == "bar",
            stack,
            percent,
            span_blanks: blanks == "span",
        })
    }
}
struct Layout<'a> {
    out: EvaluatedDrawing,
    measurer: &'a mut dyn LabelMeasurer,
    theme: &'a ThemePalette,
    frame: Rect,
    plot: Rect,
    occupied: BoundedVec<Rect>,
}
impl Layout<'_> {
    fn record(
        &mut self,
        role: Role,
        id: &str,
        rect_emu: Rect,
        label: Option<&str>,
        rotation: i32,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(1)?;
        let text = if let Some(s) = label {
            self.out.labels.push(
                EvaluatedLabel {
                    text: string(s, f)?,
                    rect_emu,
                    size_hundredths_pt: labels::font_size(role),
                    rotation_60k: rotation,
                },
                f,
            )?;
            Some(string(s, f)?)
        } else {
            None
        };
        self.out.chart_boxes.push(
            ChartBox {
                role,
                id: string(id, f)?,
                rect_emu,
                text,
            },
            f,
        )?;
        Ok(())
    }
    fn line(&mut self, a: Point, b: Point, color: Color, f: &mut Fuel) -> Result<()> {
        let mut path = EvaluatedPath::new(None, Some(color));
        path.push(PathOp::MoveTo(a.0, a.1), f)?;
        path.push(PathOp::LineTo(b.0, b.1), f)?;
        self.out.paths.push(path, f)?;
        Ok(())
    }
}
pub fn evaluate_chart_xml(
    chart_xml: &str,
    frame_emu: Point,
    theme: &ThemePalette,
    measurer: &mut dyn LabelMeasurer,
    fuel: &mut Fuel,
) -> Result<EvaluatedDrawing> {
    nested(fuel, |f| {
        let doc = Document::parse(chart_xml, f)?;
        let chart = doc.root().find("chart").unwrap_or(doc.root());
        let area = chart
            .find("plotArea")
            .ok_or(InvalidChart("missing plot area"))?;
        let frame = frame(frame_emu)?;
        let mut l = Layout {
            out: EvaluatedDrawing::new(frame),
            measurer,
            theme,
            frame,
            plot: frame,
            occupied: BoundedVec::new(),
        };
        l.record(Role::ChartArea, "chart", frame, None, 0, f)?;
        let mut groups = BoundedVec::new();
        let mut total = 0;
        let blanks = chart.val("dispBlanksAs");
        for n in area.children() {
            f.step(1)?;
            let kind = match n.name() {
                "barChart" | "bar3DChart" => Kind::Bar,
                "lineChart" | "line3DChart" => Kind::Line,
                "areaChart" | "area3DChart" => Kind::Area,
                "scatterChart" => Kind::Scatter,
                "bubbleChart" => Kind::Bubble,
                "pieChart" | "pie3DChart" => Kind::Pie,
                "doughnutChart" => Kind::Doughnut,
                _ => continue,
            };
            if groups.len() >= MAX_SERIES_POINTS {
                return Err(InvalidChart("group limit"));
            }
            groups.push(Group::parse(n, kind, blanks, &mut total, theme, f)?, f)?;
        }
        if groups.is_empty() {
            return Err(InvalidChart("missing series group"));
        }
        let axes = axes::solve(area, &mut groups, doc.root().flag("date1904"), f)?;
        l.allocate(chart, area, &groups, &axes, f)?;
        l.record(Role::PlotArea, "plot", l.plot, None, 0, f)?;
        l.draw_axes(&axes, f)?;
        for (i, g) in groups.iter().enumerate() {
            f.step(1)?;
            l.plot_group(i, g, &axes, f)?;
        }
        l.out.finish(f)
    })
}
