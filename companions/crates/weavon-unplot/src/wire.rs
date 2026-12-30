//! RFC 2 uses decimal integers. Quantize shared stack edges once before subtraction.
use crate::{Axis, ChartExtraction, ChartKind, Coordinate, Estimate, Rect, Series, Unit};
use std::{collections::BTreeMap, fmt::Write};

/// Document identity and page coordinate system supplied by the host.
#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    /// File name without a locator fragment.
    pub id: &'a str,
    /// Lowercase hexadecimal SHA-256 digest of the source document.
    pub digest: &'a str,
    /// One-based page number.
    pub page: u32,
    /// Page width in points.
    pub width: f64,
    /// Page height in points.
    pub height: f64,
}

/// Conversion failed before the writer could produce a valid graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    /// The document identity or page is invalid.
    InvalidSource,
    /// A value is outside the range of the decimal representation.
    OutOfRange,
    /// The supplied chart has inconsistent data.
    InvalidChart,
    /// The graph exceeds the output limit.
    BudgetExceeded,
}
use WireError::{InvalidChart, OutOfRange};

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x00'..='\x1f' => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}
fn unit(u: Unit) -> String {
    match u {
        Unit::Plain => r#"{"kind":"dimensionless"}"#.into(),
        Unit::Date => r#"{"kind":"other","label":"days since 1970-01-01"}"#.into(),
        Unit::Percent => r#"{"kind":"percent"}"#.into(),
        Unit::Currency(c) => format!(
            r#"{{"kind":"currency_symbol","symbol":{}}}"#,
            quote(&c.to_string())
        ),
    }
}
fn scale(e: Estimate) -> Result<i32, WireError> {
    let radius = e.uncertainty();
    if !e.valid() {
        return Err(InvalidChart);
    }
    if !radius.is_finite() || radius <= 0. {
        return Err(OutOfRange);
    }
    let exponent = radius.log10().floor() as i32;
    if !(-30..=30).contains(&exponent) {
        return Err(OutOfRange);
    }
    Ok(exponent)
}
fn decimal(value: f64, power: i32) -> Result<i128, WireError> {
    let units = (value / 10f64.powi(power)).round();
    if !units.is_finite() || units.abs() >= 1e38 {
        return Err(OutOfRange);
    }
    Ok(units as i128)
}

struct Graph<'a> {
    source: Source<'a>,
    revision: String,
    items: String,
    relations: Vec<String>,
    count: usize,
}
#[derive(Clone, Copy)]
struct Quantity<'a> {
    name: &'a str,
    column: &'a str,
    row: usize,
    bounds: Rect,
    amount: i128,
    exponent: i32,
    unit: Unit,
    estimate: Estimate,
    additive: bool,
    label: Option<&'a str>,
}
impl<'a> Graph<'a> {
    fn new(source: Source<'a>) -> Result<Self, WireError> {
        if source.id.is_empty()
            || source.id.len() > 1024
            || source.id.chars().any(|c| c.is_control() || c == '#')
            || source.digest.len() != 64
            || !source
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || source.page == 0
            || !source.width.is_finite()
            || !source.height.is_finite()
            || source.width <= 0.
            || source.height <= 0.
        {
            return Err(WireError::InvalidSource);
        }
        let revision = format!(
            r#"{{"source_id":{},"digest":"{}","analysis":{{"segmentation_version":"unplot-1"}}}}"#,
            quote(source.id),
            source.digest
        );
        Ok(Self {
            source,
            revision,
            items: String::new(),
            relations: Vec::new(),
            count: 0,
        })
    }
    fn relation(&mut self, inputs: &[String], out: String, evidence: Evidence) {
        let i = self.relations.len();
        let (rate, status) = match evidence {
            Evidence::Stack(rate) if rate <= 0.01 => (rate, r#""status":"proven""#),
            Evidence::Stack(rate) => (rate, r#""status":"candidate""#),
            Evidence::Label(rate) => (
                rate,
                r#""status":"refused","refusal_reason":"non_additive_column""#,
            ),
        };
        let inputs = inputs.join(",");
        self.relations.push(format!(r#"{{"id":"r{i}","kind":"sum","inputs":[{inputs}],"output":{out},"origin":"sum_check","tolerance":{{"basis":"exact","max_abs_error_i128":"0","scale_pow10":0}},"periods_tested":1,"periods_held":1,"chance_match_rate":{rate},{status}}}"#));
    }
    fn measurement(
        &mut self,
        q: Quantity<'_>,
        error: Option<crate::ErrorBar>,
    ) -> Result<String, WireError> {
        let id = self.quantity(q)?;
        if let Some(error) = error {
            if error.low.value > q.estimate.value || error.high.value < q.estimate.value {
                return Err(InvalidChart);
            }
            for (suffix, estimate) in [("lower", error.low), ("upper", error.high)] {
                let exponent = scale(estimate)?;
                self.quantity(Quantity {
                    column: &format!("{} {suffix}", q.column),
                    estimate,
                    exponent,
                    amount: decimal(estimate.value, exponent)?,
                    additive: false,
                    label: None,
                    ..q
                })?;
            }
        }
        Ok(id)
    }
    fn quantity(&mut self, q: Quantity) -> Result<String, WireError> {
        if self.items.len() > 48 * 1024 * 1024 || q.name.len() > 2048 || q.column.len() > 2048 {
            return Err(WireError::BudgetExceeded);
        }
        if q.name.is_empty()
            || q.column.is_empty()
            || q.label.is_some_and(str::is_empty)
            || !q.bounds.corners().iter().all(|p| p.valid())
            || q.bounds.width() < 0.
            || q.bounds.height() < 0.
            || !q.estimate.valid()
        {
            return Err(InvalidChart);
        }
        let id = format!("q{}", self.count);
        let s = self.source;
        let locator = quote(&format!("{}#p{}", s.id, s.page));
        let b = q.bounds;
        let raw = q
            .label
            .map_or_else(|| format!("{}e{}", q.amount, q.exponent), str::to_owned);
        let provenance = if q.label.is_some() {
            "printed total"
        } else {
            "vector estimate"
        };
        let interval = quote(&format!(
            "interval [{}, {}]",
            q.estimate.low, q.estimate.high
        ));
        let add = if q.additive { "additive" } else { "unknown" };
        if self.count != 0 {
            self.items.push(',')
        }
        self.count += 1;
        write!(self.items,concat!(
            r#"{{"id":"{}","selection":{{"locator":{},"revision":{},"bbox":[{},{},{},{}],"coord_origin":"bottom-left","page_width":{},"page_height":{}}},"#,
            r#""raw_text":{},"amount_i128":"{}","scale_pow10":{},"unit":{},"column_additivity":"{}","#,
            r#""display_rounding":{{"shown_decimals":{},"header_scale_pow10":{},"scale_source":"cell","rounding_mode":"unknown"}},"#,
            r#""sign_convention":"explicit_sign","label_path":{{"sheet_or_table":"Chart","row_path":[{}],"col_path":[{}],"occurrence_index":{}}},"#,
            r#""period":{{"kind":"unspecified"}},"source_kind":"chart_label","qualifiers":["{}",{}]}}"#),
            id,locator,self.revision,b.left,b.bottom,b.right,b.top,s.width,s.height,
            quote(&raw),q.amount,q.exponent,unit(q.unit),add,(-q.exponent).max(0),q.exponent.max(0),
            quote(q.name),quote(q.column),q.row,provenance,interval).map_err(|_|OutOfRange)?;
        Ok(format!(r#""{id}""#))
    }
}
enum Evidence {
    Stack(f64),
    Label(f64),
}
struct Sum {
    edges: Vec<(f64, usize, usize)>,
    inputs: Vec<String>,
    amount: i128,
    exponent: i32,
}
fn stack_amounts(
    chart: &ChartExtraction,
    axis: &Axis,
    sums: &mut [Sum],
) -> Result<BTreeMap<(usize, usize), i128>, WireError> {
    let mut amounts = BTreeMap::new();
    for (idx, series) in chart.series.iter().enumerate() {
        for (row, p) in series.points.iter().enumerate() {
            let Some(i) = p.stack else { continue };
            if p.x_error.is_some() || p.y_error.is_some() {
                return Err(InvalidChart);
            }
            let end = axis
                .estimate(p.position.at(chart.horizontal))
                .ok_or(InvalidChart)?
                .value;
            sums.get_mut(i)
                .ok_or(InvalidChart)?
                .edges
                .push((end, idx, row));
        }
    }
    for sum in sums {
        sum.edges.sort_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
        let (mut prior, mut prior_q) = (0., 0i128);
        for &(end, idx, row) in &sum.edges {
            let p = &chart.series[idx].points[row];
            let component = if chart.horizontal {
                p.x.number()
            } else {
                p.y.number()
            }
            .ok_or(InvalidChart)?;
            if component.value != end - prior {
                return Err(InvalidChart);
            }
            let edge = decimal(end, sum.exponent)?;
            amounts.insert((idx, row), edge.checked_sub(prior_q).ok_or(OutOfRange)?);
            prior = end;
            prior_q = edge;
        }
    }
    Ok(amounts)
}
fn chance(axis: &Axis, n: usize, exponent: i32) -> Result<f64, WireError> {
    let left = axis.estimate(axis.range.0).ok_or(InvalidChart)?;
    let right = axis.estimate(axis.range.1).ok_or(InvalidChart)?;
    let resolution = (left.uncertainty() * 2.).max(10f64.powi(exponent));
    let bins = ((left.value - right.value).abs() / resolution).floor();
    if !bins.is_finite() || bins < 1. {
        return Err(OutOfRange);
    }
    Ok(((n as f64 + 1.) / bins).min(1.))
}

fn labelled_total(
    chart: &ChartExtraction,
    series: &Series,
) -> Result<Option<(i32, f64)>, WireError> {
    if !matches!(chart.kind, ChartKind::Bar | ChartKind::GroupedBar) || series.points.len() < 3 {
        return Ok(None);
    }
    let (axis, categories) = if chart.horizontal {
        (&chart.x_axis, &chart.y_axis)
    } else {
        (&chart.y_axis, &chart.x_axis)
    };
    if matches!(axis.unit, Unit::Percent | Unit::Date)
        || categories.ticks.len() != series.points.len()
    {
        return Ok(None);
    }
    let mut inputs = Vec::new();
    for (p, tick) in series.points.iter().zip(&categories.ticks) {
        let (val, cat) = if chart.horizontal {
            (&p.x, &p.y)
        } else {
            (&p.y, &p.x)
        };
        if !matches!(cat,Coordinate::Category(label) if label==&tick.label) {
            return Ok(None);
        }
        inputs.push(val.number().ok_or(InvalidChart)?);
    }
    if !categories
        .ticks
        .last()
        .is_some_and(|t| t.label.trim().eq_ignore_ascii_case("total"))
    {
        return Ok(None);
    }
    let output = inputs.pop().ok_or(InvalidChart)?;
    let exponent = scale(output)?;
    let mut sum = 0i128;
    for n in inputs {
        sum = sum
            .checked_add(decimal(n.value, exponent)?)
            .ok_or(OutOfRange)?
    }
    let digits = (output.value.abs().max(1.).log10().floor() + 1.) as i32;
    let n = series.points.len() as f64;
    let rate = ((n * (n + 1.) / 2. + 1.) / 10f64.powi(digits)).min(1.);
    Ok((sum == decimal(output.value, exponent)?).then_some((exponent, rate)))
}

/// Write a NumberGraph with an RFC 1 source selection for each quantity.
///
/// The label path retains categories. Qualifiers identify inferred values and
/// their closed intervals. A stack relation describes the drawing only.
/// Its chance bound uses one uniformly displaced endpoint across the axis
/// and one rounded bin per component and total.
pub fn to_number_graph_json(
    chart: &ChartExtraction,
    source: Source<'_>,
) -> Result<String, WireError> {
    let mut g = Graph::new(source)?;
    let axis = if chart.horizontal {
        &chart.x_axis
    } else {
        &chart.y_axis
    };
    let mut sums = chart
        .stacks
        .iter()
        .map(|s| {
            Ok(Sum {
                edges: Vec::new(),
                inputs: Vec::new(),
                amount: 0,
                exponent: scale(s.total)?,
            })
        })
        .collect::<Result<Vec<_>, WireError>>()?;
    let amounts = stack_amounts(chart, axis, &mut sums)?;
    for (idx, series) in chart.series.iter().enumerate() {
        let total = labelled_total(chart, series)?;
        let mut column_ids = Vec::new();
        let name = series
            .name
            .clone()
            .unwrap_or_else(|| format!("Series {}", idx + 1));
        for (row, p) in series.points.iter().enumerate() {
            let category = match (&p.x, &p.y) {
                (Coordinate::Category(c), _) | (_, Coordinate::Category(c)) => Some(c.as_str()),
                _ => None,
            };
            for (x, c, a, err) in [
                (true, &p.x, &chart.x_axis, p.x_error),
                (false, &p.y, &chart.y_axis, p.y_error),
            ] {
                let Some(e) = c.number() else { continue };
                let column = category.unwrap_or(if x { "X" } else { "Y" });
                let mut sum = match p.stack {
                    Some(i) if x == chart.horizontal => Some(sums.get_mut(i).ok_or(InvalidChart)?),
                    _ => None,
                };
                let (amount, exponent) = if let Some(acc) = sum.as_mut() {
                    (*amounts.get(&(idx, row)).ok_or(InvalidChart)?, acc.exponent)
                } else if let Some((power, _)) = total {
                    (decimal(e.value, power)?, power)
                } else {
                    let power = scale(e)?;
                    (decimal(e.value, power)?, power)
                };
                let id = g.measurement(
                    Quantity {
                        name: &name,
                        column,
                        row,
                        bounds: p.bounds,
                        amount,
                        exponent,
                        unit: a.unit,
                        estimate: e,
                        additive: sum.is_some(),
                        label: None,
                    },
                    err,
                )?;
                if let Some(acc) = sum {
                    acc.amount = acc.amount.checked_add(amount).ok_or(OutOfRange)?;
                    acc.inputs.push(id);
                } else if total.is_some() {
                    column_ids.push(id)
                }
            }
        }
        if let Some((_, rate)) = total {
            let out = column_ids.pop().ok_or(InvalidChart)?;
            g.relation(&column_ids, out, Evidence::Label(rate));
        }
    }
    for (i, (stack, acc)) in chart.stacks.iter().zip(sums).enumerate() {
        if let Some(label) = &stack.label {
            let (v, unit) = crate::axes::parse_tick(label).ok_or(InvalidChart)?;
            if !(stack.total.low..=stack.total.high).contains(&v)
                || unit != axis.unit && unit != Unit::Plain
            {
                return Err(InvalidChart);
            }
        }
        let amount = decimal(stack.total.value, acc.exponent)?;
        if acc.inputs.len() < 2 || acc.amount != amount {
            return Err(InvalidChart);
        }
        let rate = chance(axis, acc.inputs.len(), acc.exponent)?;
        let out = g.measurement(
            Quantity {
                name: "Stack",
                column: "Total",
                row: i,
                bounds: stack.bounds,
                amount,
                exponent: acc.exponent,
                unit: axis.unit,
                estimate: stack.total,
                additive: true,
                label: stack.label.as_deref(),
            },
            stack.error,
        )?;
        g.relation(&acc.inputs, out, Evidence::Stack(rate));
    }
    if g.count == 0 {
        return Err(InvalidChart);
    }
    Ok(format!(
        r#"{{"schema":"weavon.number_graph","schema_version":"1.0","revisions":[{}],"quantities":[{}],"relations":[{}],"findings":[]}}"#,
        g.revision,
        g.items,
        g.relations.join(",")
    ))
}
impl ChartExtraction {
    /// Serialize the chart with the supplied source identity.
    pub fn to_number_graph_json(&self, source: Source<'_>) -> Result<String, WireError> {
        to_number_graph_json(self, source)
    }
}
