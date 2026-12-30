mod bars;
mod error_bars;
mod lines;
pub(crate) mod scatter;

use crate::{
    ChartExtraction, ChartKind, Coordinate, DataPoint, Marker, Path, Point, Rect, RefusalReason,
    Scale, Series, classify::Plot, geometry::EPS,
};
use RefusalReason::{AmbiguousMarks, NotChart, UncalibratedAxis};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key {
    pub color: [u8; 3],
    pub dash: Vec<u64>,
    pub marker: Option<Marker>,
    size: i64,
}
impl Key {
    pub fn stroke(p: &Path) -> Option<Self> {
        Some(Self {
            color: p.stroke?.rgb().ok()?,
            dash: p.dash.iter().map(|n| n.to_bits()).collect(),
            marker: None,
            size: 0,
        })
    }
    pub fn paint(p: &Path, marker: Option<Marker>, size: f64) -> Option<Self> {
        Some(Self {
            color: p.fill.or(p.stroke)?.rgb().ok()?,
            dash: vec![],
            marker,
            size: (size * 10.).round() as i64,
        })
    }
}
#[derive(Default)]
struct Table {
    keys: BTreeMap<Key, usize>,
    series: Vec<Series>,
    count: usize,
}
impl Table {
    fn insert(&mut self, plot: &Plot, key: Key, point: DataPoint) -> Result<(), RefusalReason> {
        self.count += 1;
        if self.count > 32768 || self.keys.len() > 256 {
            return Err(RefusalReason::BudgetExceeded);
        }
        let idx = if let Some(&i) = self.keys.get(&key) {
            i
        } else {
            let name = plot.legend.name(&key)?;
            if name.is_some() && self.series.iter().any(|s| s.name == name) {
                return Err(RefusalReason::AmbiguousLegend);
            }
            self.series.push(Series {
                name,
                color: key.color,
                dash: key.dash.iter().map(|d| f64::from_bits(*d)).collect(),
                marker: key.marker,
                points: Vec::new(),
            });
            self.keys.insert(key, self.series.len() - 1);
            self.series.len() - 1
        };
        self.series[idx].points.push(point);
        Ok(())
    }
}

fn sample(plot: &Plot, position: Point, bounds: Rect) -> Result<DataPoint, RefusalReason> {
    let x = plot.x.to_data(position.x).ok_or(UncalibratedAxis)?;
    let y = plot.y.to_data(position.y).ok_or(UncalibratedAxis)?;
    Ok(DataPoint {
        x,
        y,
        bounds,
        position,
        x_error: None,
        y_error: None,
        clipped: false,
        stack: None,
    })
}

fn guide(r: Rect, f: Rect) -> bool {
    for x in [true, false] {
        let (lo, hi) = r.range(x);
        let (base, far) = f.range(x);
        let (a, b) = r.range(!x);
        if b - a > 1e-6 {
            continue;
        }
        if ((lo - base).abs() <= EPS && (hi - far).abs() <= EPS)
            || (hi - lo <= 16.
                && [base, far]
                    .iter()
                    .any(|v| (lo - v).abs() <= EPS || (hi - v).abs() <= EPS))
        {
            return true;
        }
    }
    false
}
pub(crate) fn chart(plot: Plot) -> Result<ChartExtraction, RefusalReason> {
    let f = plot.frame;
    let mut rectangles = Vec::new();
    let mut symbols = Vec::new();
    let mut curves = Vec::new();
    let mut whiskers = Vec::new();
    for (i, p) in plot.fig.paths.iter().enumerate() {
        if plot.legend.skip.contains(&i) {
            continue;
        }
        let b = p.bounds().ok_or(NotChart)?;
        if b.right < f.left - EPS
            || b.top < f.bottom - EPS
            || b.left > f.right + EPS
            || b.bottom > f.top + EPS
        {
            continue;
        }
        if p.clip.is_some_and(|clip| {
            clip.intersection(f).is_none()
                || b.right < clip.left
                || b.top < clip.bottom
                || b.left > clip.right
                || b.bottom > clip.top
        }) {
            continue;
        }
        if let Some(r) = p.rectangle() {
            if r.same(f) || r.intersection(f) == Some(f) {
                continue;
            }
            if !f.contains(r.center()) {
                continue;
            }
            rectangles.push((p, r));
            continue;
        }
        let flat_line = if b.height() < 1e-6
            && b.width() > EPS
            && p.stroke.is_some()
            && (b.width() > 16. || (b.bottom > f.bottom + EPS && b.top < f.top - EPS))
        {
            let key = Key::stroke(p).ok_or(NotChart)?;
            let [red, green, blue] = key.color;
            p.commands.len() > 2
                || !p.dash.is_empty()
                || plot.legend.name(&key)?.is_some()
                || red != green
                || green != blue
                || (p.clip.is_some_and(|clip| clip.same(f)) && b.width() >= f.width() - EPS)
        } else {
            false
        };
        if guide(b, f) && !flat_line {
            continue;
        }
        if let Some((m, c, size)) = scatter::marker(p) {
            if f.contains(c) {
                if p.clip.is_some_and(|clip| !clip.contains(c)) {
                    return Err(AmbiguousMarks);
                }
                symbols.push((p, m, c, size))
            }
            continue;
        }
        if p.stroke.is_some() && (b.width() < 1e-6 || b.height() < 1e-6) && !flat_line {
            whiskers.push(b);
            continue;
        }
        if p.stroke.is_some() && p.fill.is_none() && !p.commands.contains(&crate::Command::Close) {
            if let [
                crate::Command::MoveTo(a),
                crate::Command::LineTo(tip),
                crate::Command::LineTo(b),
            ] = p.commands.as_slice()
            {
                let dot = (a.x - tip.x) * (b.x - tip.x) + (a.y - tip.y) * (b.y - tip.y);
                if dot >= 0.
                    && (a.x - tip.x).hypot(a.y - tip.y) <= 16.
                    && (b.x - tip.x).hypot(b.y - tip.y) <= 16.
                {
                    return Err(NotChart);
                }
            }
            if !flat_line
                && p.commands.len() > 2
                && p.segments()
                    .iter()
                    .all(|(a, b)| guide(Rect::from_points(*a, *b), f))
                && !p
                    .commands
                    .iter()
                    .any(|c| matches!(c, crate::Command::CurveTo(..)))
                && p.clip.is_none()
            {
                continue;
            }
            curves.push(p)
        } else if f.contains(b.center()) {
            return Err(NotChart);
        }
    }
    let mut table = Table::default();
    let mut horizontal = false;
    let mut stacks = Vec::new();
    let kind = if !rectangles.is_empty() && bars::supported(&plot, &rectangles) {
        if !curves.is_empty() || !symbols.is_empty() {
            return Err(AmbiguousMarks);
        }
        let result = bars::read(&plot, rectangles, &mut table)?;
        horizontal = result.1;
        stacks = result.2;
        result.0
    } else {
        if rectangles.len().saturating_mul(whiskers.len()) > 4_000_000 {
            return Err(RefusalReason::BudgetExceeded);
        }
        for (p, r) in rectangles {
            scatter::check_box(p, r, &whiskers)?;
            let (m, c, size) = scatter::marker(p).ok_or(NotChart)?;
            symbols.push((p, m, c, size))
        }
        if !curves.is_empty() {
            for p in curves {
                lines::read(&plot, p, &mut table)?
            }
            if symbols.len().saturating_mul(table.count) > 4_000_000 {
                return Err(RefusalReason::BudgetExceeded);
            }
            for (path, marker, c, _) in symbols {
                let color = path.fill.or(path.stroke).ok_or(NotChart)?.rgb()?;
                let center = if marker == Marker::Triangle {
                    path.bounds().ok_or(NotChart)?.center()
                } else {
                    c
                };
                let mut hits = table.series.iter_mut().filter(|s| {
                    s.color == color && s.points.iter().any(|p| p.position.near(center))
                });
                let series = hits.next().ok_or(AmbiguousMarks)?;
                if hits.next().is_some() || series.marker.is_some_and(|old| old != marker) {
                    return Err(AmbiguousMarks);
                }
                series.marker = Some(marker);
            }
            ChartKind::Line
        } else {
            if symbols.is_empty()
                || plot.x.scale == Scale::Categorical
                || plot.y.scale == Scale::Categorical
            {
                return Err(NotChart);
            }
            for (p, m, c, size) in symbols {
                let key = Key::paint(p, Some(m), size).ok_or(NotChart)?;
                table.insert(&plot, key, sample(&plot, c, p.bounds().ok_or(NotChart)?)?)?
            }
            if table
                .series
                .iter()
                .any(|s| s.points.len() < 2 && s.name.is_none())
            {
                return Err(AmbiguousMarks);
            }
            ChartKind::Scatter
        }
    };
    if table.count == 0 {
        return Err(NotChart);
    }
    error_bars::pair(&plot, &mut table, &mut stacks, horizontal, &whiskers)?;
    Ok(ChartExtraction {
        kind,
        horizontal,
        frame: f,
        x_axis: plot.x,
        y_axis: plot.y,
        series: table.series,
        stacks,
    })
}
