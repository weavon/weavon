//! Bins, quartiles and slices, derived from the series of a chart.

use super::scale::{RANGE_ERROR, format_value};
use super::{category_count, has_slot_numbers, slot};
use crate::charts::{ChartKind, ResolvedChart};

/// What a chart draws in its plot, derived from its series.
pub(super) enum Marks {
    /// Bars, lines, points, or areas at the values of the series.
    Plain,
    /// One bar per category, with the series stacked in it.
    Stacked,
    Bins(Bins),
    /// The minimum, quartiles, and maximum of each series, or `None` for a
    /// series with no values.
    Boxes(Vec<Option<[f64; 5]>>),
    Slices(Vec<Slice>),
}

/// Equal-width histogram bins and the count of each series in each bin.
pub(super) struct Bins {
    pub(super) lo: f64,
    pub(super) width: f64,
    pub(super) count: usize,
    pub(super) counts: Vec<Vec<usize>>,
}

pub(super) struct Slice {
    pub(super) label: String,
    pub(super) value: f64,
}

/// The most bins a histogram gets without `bins`.
const MAX_DEFAULT_BINS: usize = 50;

/// The most slices of one pie chart, which keeps its legend readable.
const MAX_SLICES: usize = 32;

impl Marks {
    pub(super) fn new(chart: &ResolvedChart) -> crate::StrResult<Self> {
        let one_axis = chart.stacked
            || matches!(
                chart.kind,
                ChartKind::Pie | ChartKind::Histogram | ChartKind::Box
            );
        if one_axis && chart.series.iter().any(|s| s.right) {
            return Err("this chart type cannot use the right axis".into());
        }
        Ok(match chart.kind {
            ChartKind::Bar if chart.stacked => Self::Stacked,
            ChartKind::Bar | ChartKind::Line | ChartKind::Scatter | ChartKind::Area => Self::Plain,
            ChartKind::Histogram => Self::Bins(bin_values(chart)?),
            ChartKind::Box => Self::Boxes(
                chart
                    .series
                    .iter()
                    .map(|s| five_numbers(&s.points))
                    .collect(),
            ),
            ChartKind::Pie => Self::Slices(pie_slices(chart)?),
        })
    }
}

fn bin_values(chart: &ResolvedChart) -> crate::StrResult<Bins> {
    let (mut lo, mut hi, n) = chart
        .series
        .iter()
        .flat_map(|s| s.points.iter().map(|&(_, y)| y))
        .filter(|y| y.is_finite())
        .fold(
            (f64::INFINITY, f64::NEG_INFINITY, 0usize),
            |(lo, hi, n), y| (lo.min(y), hi.max(y), n + 1),
        );
    if n == 0 {
        return Err("the histogram has no finite values".into());
    }
    if hi <= lo {
        let delta = if lo.abs() < 1e-12 {
            0.5
        } else {
            lo.abs() * 0.1
        };
        lo -= delta;
        hi += delta;
    }
    let count = chart
        .bins
        .unwrap_or_else(|| ((n as f64).log2().ceil() as usize + 1).min(MAX_DEFAULT_BINS));
    let width = (hi - lo) / count as f64;
    if !width.is_finite() || width <= 0.0 {
        return Err(RANGE_ERROR.into());
    }
    let counts = chart
        .series
        .iter()
        .map(|s| {
            let mut bins = vec![0; count];
            for &(_, y) in &s.points {
                if y.is_finite() {
                    bins[(((y - lo) / width) as usize).min(count - 1)] += 1;
                }
            }
            bins
        })
        .collect();
    Ok(Bins {
        lo,
        width,
        count,
        counts,
    })
}

/// Returns the minimum, the quartiles with linear interpolation, and the
/// maximum of the finite values.
fn five_numbers(points: &[(f64, f64)]) -> Option<[f64; 5]> {
    let mut values: Vec<f64> = points
        .iter()
        .map(|&(_, y)| y)
        .filter(|y| y.is_finite())
        .collect();
    values.sort_by(f64::total_cmp);
    let (&min, &max) = (values.first()?, values.last()?);
    let quantile = |p: f64| {
        let pos = p * (values.len() - 1) as f64;
        let i = pos.floor() as usize;
        let t = pos - i as f64;
        let low = values[i];
        let high = values.get(i + 1).copied().unwrap_or(low);
        low * (1.0 - t) + high * t
    };
    Some([min, quantile(0.25), quantile(0.5), quantile(0.75), max])
}

fn pie_slices(chart: &ResolvedChart) -> crate::StrResult<Vec<Slice>> {
    let [series] = chart.series.as_slice() else {
        return Err("a pie chart takes one series".into());
    };
    let cat_count = category_count(chart);
    let use_slot_x = has_slot_numbers(series, cat_count);
    let mut slices = Vec::new();
    for (pt_idx, &(x, value)) in series.points.iter().enumerate() {
        if value < 0.0 {
            return Err(weavon_ast::join_text!(
                "a pie chart cannot show the negative value ",
                format_value(value)
            )
            .into());
        }
        if value > 0.0 && value.is_finite() {
            let i = slot(use_slot_x, x, pt_idx, cat_count);
            let label = chart.labels.get(i).cloned();
            slices.push(Slice {
                label: label.unwrap_or_else(|| (i + 1).to_string()),
                value,
            });
        }
    }
    if slices.is_empty() {
        return Err("the pie chart values add up to zero".into());
    }
    if slices.len() > MAX_SLICES {
        return Err(weavon_ast::join_text!(
            "the pie chart has more than ",
            MAX_SLICES,
            " slices (the slice limit)"
        )
        .into());
    }
    if !slices.iter().map(|s| s.value).sum::<f64>().is_finite() {
        return Err(RANGE_ERROR.into());
    }
    Ok(slices)
}

/// Returns a copy of a box plot whose categories are its series.
pub(super) fn box_categories(chart: &ResolvedChart) -> ResolvedChart {
    let mut boxed = chart.clone();
    boxed.labels = chart.series.iter().map(|s| s.name.clone()).collect();
    for series in &mut boxed.series {
        series.points.clear();
    }
    boxed
}
