//! Eqn math output for the ms writer.

use std::fmt::Write as _;

use crate::{
    eqn_symbols::{builtin_function, name},
    render::{Unsupported, accent_char, has_limits, prime_count},
    tree::{Aligns, Class, Exp, Row},
};

pub(crate) fn render(items: &[Exp], display: bool) -> Result<String, Unsupported> {
    Ok(Eqn { display }.list(items))
}

struct Eqn {
    display: bool,
}

impl Eqn {
    fn list(&self, items: &[Exp]) -> String {
        let mut output = String::new();
        for (index, item) in items.iter().enumerate() {
            if matches!(item, Exp::Space(space) if space.width == "0.333em") {
                continue;
            }
            if index > 0 && !output.is_empty() {
                output.push(' ');
            }
            output.push_str(&self.expression(item));
        }
        output
    }

    fn expression(&self, exp: &Exp) -> String {
        match exp {
            Exp::Num(text) => symbol(text),
            Exp::Sym(Class::Func | Class::FuncLimits, text) if !builtin_function(text) => {
                quote(text)
            }
            Exp::Sym(Class::Text, text) => weavon_ast::join_text!("roman ", quote(text)),
            Exp::Sym(Class::Op, text) if operator_text(text) => {
                format!("roman{{{}}}", quote(&format!("{text} ")))
            }
            Exp::Sym(_, text) => symbol(text),
            Exp::Group(items) => group(&self.list(items)),
            Exp::PaddedText(items) => self.list(items),
            Exp::Scripts {
                base,
                sub,
                sup,
                limits,
            } => {
                let stacked = limits.unwrap_or_else(|| {
                    matches!(base.as_ref(), Exp::Accent { mark, .. } if matches!(mark.mathml, "⏞" | "⏟"))
                        || (self.display && has_limits(base))
                });
                self.scripts(base, sub.as_deref(), sup.as_deref(), stacked)
            }
            Exp::Stack { base, under, over } => {
                self.scripts(base, under.as_deref(), over.as_deref(), true)
            }
            Exp::Frac { num, den, line } => {
                let operator = if *line { "over" } else { "/" };
                [&*self.argument(num), operator, &*self.argument(den)].join(" ")
            }
            Exp::Sqrt(body) => weavon_ast::join_text!("sqrt ", self.argument(body)),
            Exp::Root(body, index) => weavon_ast::join_text!(
                "\"\" sup ",
                self.argument(index),
                " sqrt ",
                self.argument(body)
            ),
            Exp::Fenced { open, body, close } => {
                let open = open.as_deref().unwrap_or("\"\"");
                let close = close.as_deref().unwrap_or("\"\"");
                ["left", open, &*self.list(body), "right", close].join(" ")
            }
            Exp::Middle(text) => quote(text),
            Exp::Accent { body, mark } => {
                let named = weavon_ast::match_name! { mark.mathml,
                    "\u{0302}" => Some("hat"),
                    "\u{0303}" => Some("tilde"),
                    "‾" | "¯" => Some("bar"),
                    "→" | "\u{20d7}" => Some("vec"),
                    "\u{0307}" => Some("dot"),
                    "\u{0308}" => Some("dotdot"),
                    "_" => Some("under"),
                    "\u{20e1}" => Some("dyad"),
                    _ => None,
                };
                if let Some(name) = named {
                    [&*self.argument(body), name].join(" ")
                } else {
                    let operator = if mark.under { "from" } else { "to" };
                    [
                        &*self.argument(body),
                        operator,
                        &*symbol(accent_char(mark.mathml)),
                    ]
                    .join(" ")
                }
            }
            Exp::Space(space) => weavon_ast::match_name! { space.width.as_str(),
                "0.167em" => "^".into(),
                "0.222em" | "0.278em" => "~".into(),
                "-0.167em" => "back 16".into(),
                "0.333em" => String::new(),
                width => {
                    let em = width
                        .trim_end_matches("em")
                        .parse::<f64>()
                        .unwrap_or_default();
                    weavon_ast::join_text!("fwd ", (em * 100.0).trunc())
                }
            },
            Exp::Text(style, text) => {
                let text = quote(text);
                match style.map(|style| style.other()) {
                    None | Some("normal") => weavon_ast::join_text!("roman ", text),
                    Some("bold") => weavon_ast::join_text!("bold ", text),
                    _ => text,
                }
            }
            Exp::Styled(style, items) => {
                let body = group(&self.list(items));
                let (open, close) = weavon_ast::match_name! { style.other(),
                    "bold" => ("bold ", ""),
                    "italic" => ("italic ", ""),
                    "bold-italic" => ("bold italic ", ""),
                    "normal" => ("roman ", ""),
                    _ => return body,
                };
                [open, &body, close].concat()
            }
            Exp::Limits(body)
            | Exp::Sized(_, body)
            | Exp::Display(_, body)
            | Exp::Enclose(_, body) => self.expression(body),
            Exp::Phantom(body) => weavon_ast::join_text!("hphantom ", self.argument(body)),
            Exp::Table { aligns, rows, .. } => self.table(aligns, rows),
        }
    }

    fn argument(&self, exp: &Exp) -> String {
        if let Exp::Limits(body) | Exp::Sized(_, body) | Exp::Display(_, body) = exp {
            return self.argument(body);
        }
        let value = self.expression(exp);
        match exp {
            Exp::Sym(Class::Op, text) if operator_text(text) => group(&value),
            Exp::Sym(..) | Exp::Num(..) | Exp::Space(..) if !value.is_empty() => value,
            Exp::Group(..) => value,
            Exp::Enclose(_, body) => match body.as_ref() {
                Exp::Sym(Class::Op, text) if operator_text(text) => group(&value),
                Exp::Sym(..) | Exp::Num(..) | Exp::Space(..) if !value.is_empty() => value,
                _ => group(&value),
            },
            Exp::Styled(style, items)
                if !weavon_ast::is_name!(
                    style.other(),
                    "normal" | "bold" | "italic" | "bold-italic"
                ) && empty_or_one_atom(items) =>
            {
                value
            }
            _ => group(&value),
        }
    }

    fn scripts(
        &self,
        base: &Exp,
        sub: Option<&Exp>,
        mut sup: Option<&Exp>,
        stacked: bool,
    ) -> String {
        let mut output = if base.is_empty_base() {
            String::new()
        } else {
            self.argument(base)
        };
        let primes = match sup {
            Some(Exp::Sym(_, text)) => prime_count(text),
            _ => 0,
        };
        if primes > 0 {
            sup = None;
        }
        let (lower, upper) = if stacked {
            (" from ", " to ")
        } else {
            (" sub ", " sup ")
        };
        for (operator, value) in [(lower, sub), (upper, sup)] {
            if let Some(exp) = value {
                output.push_str(operator);
                output.push_str(&self.argument(exp));
            }
        }
        output.push_str(&"'".repeat(primes));
        output
    }

    fn table(&self, aligns: &Aligns, rows: &[Row]) -> String {
        let count = rows.iter().map(Vec::len).max().unwrap_or_default();
        let mut output = String::from("matrix{\n");
        for column in 0..count {
            let align = match super::render::column_alignment(aligns, column, rows) {
                "left" => "lcol{ ",
                "right" => "rcol{ ",
                _ => "ccol{ ",
            };
            output.push_str(align);
            for (index, row) in rows.iter().enumerate() {
                if index > 0 {
                    output.push_str(" above ");
                }
                match row.get(column).map(Vec::as_slice).unwrap_or_default() {
                    [item] => output.push_str(&self.argument(item)),
                    items => output.push_str(&group(&self.list(items))),
                }
            }
            output.push_str(" }\n");
        }
        output.push('}');
        output
    }
}

fn empty_or_one_atom(items: &[Exp]) -> bool {
    match items {
        [] | [Exp::Num(_)] => true,
        [Exp::Sym(class, _)] => *class != Class::Text,
        _ => false,
    }
}

fn group(text: &str) -> String {
    if text.is_empty() {
        "{\"\"}".into()
    } else {
        weavon_ast::join_text!("{", text, "}")
    }
}

fn quote(text: &str) -> String {
    weavon_ast::join_text!(
        "\"",
        text.replace('\\', "\\[rs]").replace('"', "\\\""),
        "\""
    )
}

fn symbol(text: &str) -> String {
    if text == "\\" {
        return "\"\\[rs]\"".into();
    }
    if text == "^" {
        return "\"^\"".into();
    }
    if let Some(spelling) = name(text) {
        return spelling.into();
    }
    let mut output = String::new();
    for c in text.chars() {
        if c.is_ascii() {
            output.push(c);
        } else {
            let _ = write!(output, "\\[u{:04X}]", u32::from(c));
        }
    }
    output
}

fn operator_text(text: &str) -> bool {
    text.len() > 1 && text.is_ascii() && text.chars().any(|c| c.is_ascii_alphanumeric())
}
