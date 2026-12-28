//! The text form and the type of values, and the functions of `calc`.

use weavon_ast::json::{show_double, show_string};

use super::{Dictionary, Scope, Value};

impl<'a> Value<'a> {
    /// Appends the text of `repr`. Returns `None` when `out` is longer than `limit`.
    pub(super) fn repr(&self, out: &mut String, limit: usize) -> Option<()> {
        match self {
            Self::None => out.push_str("none"),
            Self::Text(text) => out.push_str(&show_string(text)),
            Self::Number(number, "%") => {
                out.push_str(&weavon_ast::join_text!(number.round_ties_even(), "%"));
            }
            Self::Number(number, unit) if !unit.is_empty() => {
                out.push_str(&weavon_data::concat2(&show_double(*number), unit));
            }
            Self::Array(items) => {
                out.push('(');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    item.repr(out, limit)?;
                }
                out.push(')');
            }
            Self::Dict(items) => {
                out.push('(');
                for (index, key) in items.order.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(key);
                    out.push_str(": ");
                    items.get(key)?.repr(out, limit)?;
                }
                out.push(')');
            }
            value => out.push_str(&value.text()),
        }
        (out.len() <= limit).then_some(())
    }

    /// The text of `type`.
    pub(super) fn type_name(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Bool(_) => "boolean",
            Self::Number(_, "") => "int",
            Self::Number(_, "%") => "ratio",
            Self::Number(_, "fr") => "fraction",
            Self::Number(_, "deg" | "rad") => "angle",
            Self::Number(..) => "length",
            Self::Float(_) => "float",
            Self::Text(_) => "string",
            Self::Label(_) => "label",
            Self::Array(_) => "array",
            Self::Dict(_) => "dictionary",
            Self::Builtin(name) if name == "auto" => "auto",
            Self::Function(_) | Self::Builtin(_) => "function",
            Self::Content(_) | Self::Element(_) => "content",
        }
    }

    pub(super) fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

impl<'a> Dictionary<'a> {
    pub(super) fn insert(&mut self, key: &str, value: Value<'a>) {
        if self.items.insert(key.into(), value).is_none() {
            self.order.push(key.into());
        }
    }
}

/// Applies a function of `calc` to numbers. Returns `None` for wrong arguments.
pub(super) fn calc<'a>(name: &str, values: &[Value<'a>], named: &Scope<'a>) -> Option<Value<'a>> {
    let (a, unit, float) = values.first()?.numeric()?;
    let second = values.get(1).and_then(Value::numeric);
    let (b, float_b) = second.map_or((None, false), |(b, _, float)| (Some(b), float));
    let number = |value: f64, float: bool| {
        Some(if float {
            Value::Float(value)
        } else {
            Value::Number(value, "")
        })
    };
    if weavon_ast::is_name!(name, "min" | "max") {
        let mut best = (a, values.first()?);
        for value in values {
            let number = value.number()?;
            if if name == "min" {
                number < best.0
            } else {
                number >= best.0
            } {
                best = (number, value);
            }
        }
        return Some(best.1.clone());
    }
    if !unit.is_empty() {
        return None;
    }
    weavon_ast::match_name! { name,
        "abs" => number(a.abs(), float),
        "floor" => number(a.floor(), false),
        "ceil" => number(a.ceil(), false),
        "trunc" => number(a.trunc(), false),
        "round" => match named.get("digits").and_then(Value::number) {
            Some(digits) if digits > 0. => {
                let scale = 10f64.powi(digits as i32);
                number((a * scale).round_ties_even() / scale, true)
            }
            _ => number(a.round_ties_even(), false),
        },
        "even" | "odd" => Some(Value::Bool((a % 2. == 0.) == (name == "even"))),
        "clamp" => {
            let (low, high) = (b?, values.get(2)?.number()?);
            values.get(usize::from(a < low) + 2 * usize::from(a > high && a >= low)).cloned()
        },
        // Pandoc drops the fraction of the exponent.
        "pow" => number(a.powf(b?.trunc()), float || float_b || b? < 0.),
        "sqrt" => (a >= 0.).then(|| Value::Float(a.sqrt())),
        "quo" => (b? != 0.).then(|| Value::Number((a / b.unwrap_or(1.)).trunc(), "")),
        "rem" => (b? != 0.).then(|| number(a % b.unwrap_or(1.), float || float_b)).flatten(),
        _ => None,
    }
}
