use crate::{Axis, ChartExtraction, ChartKind, Coordinate, ErrorBar, Estimate, Scale, Unit};

/// One row for a screen reader or an accessible table.
#[derive(Clone, Debug, PartialEq)]
pub struct AltRow {
    /// Legend label or series number.
    pub series: String,
    /// Horizontal coordinate and optional error.
    pub x: String,
    /// Vertical coordinate and optional error.
    pub y: String,
    /// True for a line at a clip boundary.
    pub clipped: bool,
}

/// Accessible text and rows from the same chart table.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartDescription {
    /// Chart kind and series count.
    pub summary: String,
    /// Horizontal scale and tick range.
    pub x_axis: String,
    /// Vertical scale and tick range.
    pub y_axis: String,
    /// Trend or range for each series.
    pub trends: Vec<String>,
    /// Data in series order.
    pub rows: Vec<AltRow>,
}

fn axis_label(axis: &Axis, name: &str) -> String {
    let scale = match axis.scale {
        Scale::Linear => "linear",
        Scale::Log10 => "base 10 logarithmic",
        Scale::Categorical => "categorical",
    };
    let labels = axis
        .ticks
        .iter()
        .map(|t| t.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    format!("{name} axis, {scale}. Tick labels are {labels}.")
}
fn show(v: f64, step: f64) -> String {
    let digits = (-step.log10().floor()).clamp(0., 12.) as usize;
    if v != 0. && (v.abs() < 1e-10 || v.abs() >= 1e12) {
        return format!("{v:.5e}");
    }
    let s = format!("{v:.digits$}");
    let value = if digits == 0 {
        s.as_str()
    } else {
        s.trim_end_matches('0').trim_end_matches('.')
    };
    if value == "-0" {
        "0".into()
    } else {
        value.into()
    }
}
fn format_value(v: Estimate, unit: Unit) -> String {
    let value = show(v.value, v.uncertainty());
    match unit {
        Unit::Plain => value,
        Unit::Percent => format!("{value}%"),
        Unit::Currency(c) => format!("{c}{value}"),
        Unit::Date => format!("{value} days since 1970-01-01"),
    }
}
fn row(coord: &Coordinate, error: Option<ErrorBar>, unit: Unit) -> String {
    let v = match coord {
        Coordinate::Category(label) => return label.clone(),
        Coordinate::Number(n) => *n,
    };
    let mut value = format_value(v, unit);
    if let Some(e) = error {
        let minus = show(e.minus, e.low.uncertainty());
        let plus = show(e.plus, e.high.uncertainty());
        if minus == plus {
            value.push_str(&format!(", plus or minus {plus}"))
        } else {
            value.push_str(&format!(", minus {minus}, plus {plus}"))
        }
    }
    value
}

impl ChartExtraction {
    /// Describe the chart without inferring causes or ordering scatter points by time.
    pub fn describe(&self) -> ChartDescription {
        let kind = match self.kind {
            ChartKind::Bar => "Bar chart",
            ChartKind::GroupedBar => "Grouped bar chart",
            ChartKind::StackedBar => "Stacked bar chart",
            ChartKind::Line => "Line chart",
            ChartKind::Scatter => "Scatter plot",
        };
        let mut desc = ChartDescription {
            summary: format!(
                "{kind} with {} series. Values are estimates.",
                self.series.len()
            ),
            x_axis: axis_label(&self.x_axis, "X"),
            y_axis: axis_label(&self.y_axis, "Y"),
            trends: Vec::new(),
            rows: Vec::new(),
        };
        for (i, s) in self.series.iter().enumerate() {
            let name = s
                .name
                .clone()
                .unwrap_or_else(|| format!("Series {}", i + 1));
            let mut values = Vec::new();
            for p in &s.points {
                desc.rows.push(AltRow {
                    series: name.clone(),
                    x: row(&p.x, p.x_error, self.x_axis.unit),
                    y: row(&p.y, p.y_error, self.y_axis.unit),
                    clipped: p.clipped,
                });
                if let Some(n) = if self.horizontal {
                    p.x.number()
                } else {
                    p.y.number()
                } {
                    values.push(n)
                }
            }
            let unit = if self.horizontal {
                self.x_axis.unit
            } else {
                self.y_axis.unit
            };
            if let (Some(min), Some(max)) = (
                values.iter().min_by(|a, b| a.value.total_cmp(&b.value)),
                values.iter().max_by(|a, b| a.value.total_cmp(&b.value)),
            ) {
                let trend = if self.kind == ChartKind::Scatter || values.len() < 2 {
                    "has values"
                } else if values.windows(2).all(|v| v[0].high < v[1].low) {
                    "increases"
                } else if values.windows(2).all(|v| v[0].low > v[1].high) {
                    "decreases"
                } else if min.high >= max.low {
                    "is steady within the drawing resolution"
                } else {
                    "varies"
                };
                desc.trends.push(format!(
                    "{name} {trend}. The minimum is {}. The maximum is {}.",
                    format_value(*min, unit),
                    format_value(*max, unit)
                ));
            }
        }
        for stack in &self.stacks {
            let Some(error) = stack.error else { continue };
            let unit = if self.horizontal {
                self.x_axis.unit
            } else {
                self.y_axis.unit
            };
            let total = row(&Coordinate::Number(stack.total), Some(error), unit);
            let category = if self.horizontal {
                self.y_axis.to_data(stack.bounds.center().y)
            } else {
                self.x_axis.to_data(stack.bounds.center().x)
            }
            .map(|v| row(&v, None, Unit::Plain))
            .unwrap_or_default();
            let (x, y) = if self.horizontal {
                (total, category)
            } else {
                (category, total)
            };
            desc.rows.push(AltRow {
                series: "Stack total".into(),
                x,
                y,
                clipped: false,
            });
        }
        desc
    }
}
