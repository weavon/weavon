//! Typst math output.

use crate::{
    render::{Unsupported, accent_char, has_limits, prime_count},
    tree::{Aligns, Class, Exp, Row},
};

pub(crate) fn render(items: &[Exp], display: bool) -> Result<String, Unsupported> {
    Ok(Typst { display }.list(items))
}

struct Typst {
    display: bool,
}

impl Typst {
    fn list(&self, items: &[Exp]) -> String {
        let mut output = String::new();
        let mut previous = None;
        let mut previous_is_tight = false;
        for item in items {
            if matches!(item, Exp::Space(space) if space.width == "0.333em") {
                continue;
            }
            let override_base = match (item, previous) {
                (Exp::Scripts { base, .. }, Some(previous)) if base.is_empty_base() => {
                    Some(if ends_in_prime(previous) { "\"\"" } else { "" })
                }
                _ => None,
            };
            let value = match (item, override_base) {
                (
                    Exp::Scripts {
                        base,
                        sub,
                        sup,
                        limits,
                    },
                    Some(base_text),
                ) => self.scripts(
                    base,
                    sub.as_deref(),
                    sup.as_deref(),
                    *limits,
                    Some(base_text),
                ),
                _ => self.expression(item),
            };
            // An empty item, as `{}` gives, keeps its space after `\(` too.
            if previous.is_some()
                && override_base != Some("")
                && !starts_tight(&value)
                && (!previous_is_tight || value.is_empty())
            {
                output.push(' ');
            }
            output.push_str(&value);
            previous_is_tight = ends_tight(&value)
                && !(matches!(item, Exp::Fenced { .. }) && value.ends_with([')', ']']));
            previous = Some(item);
        }
        output
    }

    fn expression(&self, exp: &Exp) -> String {
        match exp {
            Exp::Num(text) => text.to_string(),
            Exp::Sym(Class::Text, text) => weavon_ast::join_text!("upright(", quote(text), ")"),
            Exp::Sym(Class::Func | Class::FuncLimits, name) if !builtin_function(name) => {
                quote(name)
            }
            Exp::Sym(_, text) => symbol(text),
            Exp::Group(items) | Exp::PaddedText(items) => self.list(items),
            Exp::Scripts {
                base,
                sub,
                sup,
                limits,
            } => self.scripts(base, sub.as_deref(), sup.as_deref(), *limits, None),
            Exp::Frac {
                num,
                den,
                line: true,
            } => {
                let short = !compound(num) && !compound(den);
                let (num, den) = (self.expression(num), self.expression(den));
                if short {
                    weavon_ast::join_text!(num, " / ", den)
                } else {
                    weavon_ast::join_text!("frac(", num, ", ", den, ")")
                }
            }
            Exp::Frac {
                num,
                den,
                line: false,
            } => weavon_ast::join_text!(
                "mat(delim: #none, ",
                self.expression(num),
                "; ",
                self.expression(den),
                ")"
            ),
            Exp::Sqrt(body) => weavon_ast::join_text!("sqrt(", self.expression(body), ")"),
            Exp::Root(body, index) => weavon_ast::join_text!(
                "root(",
                self.expression(index),
                ", ",
                self.expression(body),
                ")"
            ),
            Exp::Fenced { open, body, close } => {
                self.fenced(open.as_deref(), body, close.as_deref())
            }
            Exp::Middle(text) => {
                let delimiter = if matches!(text.as_str(), "|" | "∣") {
                    "bar.v".into()
                } else {
                    symbol(text)
                };
                weavon_ast::join_text!("mid(", delimiter, ")")
            }
            Exp::Accent { body, mark } => self.accent(body, mark.mathml),
            Exp::Stack { base, under, over } => {
                self.scripts(base, under.as_deref(), over.as_deref(), Some(true), None)
            }
            Exp::Space(space) => weavon_ast::match_name! { space.width.as_str(),
                "0.167em" => "thin".into(),
                "0.222em" => "med".into(),
                "0.278em" => "thick".into(),
                "0.333em" => String::new(),
                "0.5em" => "#h(0.500em)".into(),
                "1.0em" => "quad".into(),
                "2.0em" => "#h(2em)".into(),
                width => weavon_ast::join_text!("#h(", width, ")"),
            },
            Exp::Text(style, text) => {
                let text = quote(text);
                style.map_or_else(
                    || weavon_ast::join_text!("upright(", text, ")"),
                    |style| styled(style.other(), &text),
                )
            }
            Exp::Styled(style, items) => {
                let body = self.list(items);
                styled(style.other(), &body)
            }
            Exp::Limits(body) | Exp::Display(_, body) => self.expression(body),
            Exp::Sized(size, body) => [
                "#scale(x: ",
                size,
                ", y: ",
                size,
                ")[$",
                &self.expression(body),
                "$]",
            ]
            .concat(),
            Exp::Enclose(notation, body) => {
                let body = self.expression(body);
                let (open, close) = weavon_ast::match_name! { *notation,
                    "box" => ("#box(stroke: black, inset: 3pt, [$ ", " $])"),
                    "updiagonalstrike" => ("cancel(", ")"),
                    "downdiagonalstrike" => ("cancel(", ", inverted: #true)"),
                    _ => ("cancel(", ", cross: #true)"),
                };
                [open, &body, close].concat()
            }
            Exp::Phantom(body) => weavon_ast::join_text!("#hide[$", self.expression(body), "$]"),
            Exp::Table { rows, .. } => self.table_rows(rows, " & ", "\\\n"),
        }
    }

    fn scripts(
        &self,
        base: &Exp,
        mut sub: Option<&Exp>,
        mut sup: Option<&Exp>,
        limits: Option<bool>,
        base_text: Option<&str>,
    ) -> String {
        if let Exp::Accent { body, mark } = base {
            let script = match mark.mathml {
                "⏞" if sub.is_none() => sup.take().map(|exp| ("overbrace", exp)),
                "⏟" if sup.is_none() => sub.take().map(|exp| ("underbrace", exp)),
                _ => None,
            };
            if let Some((name, label)) = script {
                return [
                    name,
                    "(",
                    &self.expression(body),
                    ", ",
                    &self.expression(label),
                    ")",
                ]
                .concat();
            }
        }
        let stacked = limits.unwrap_or_else(|| {
            matches!(base, Exp::Accent { mark, .. } if matches!(mark.mathml, "⏞" | "⏟" | "⎴" | "⎵"))
                || (self.display && has_limits(base))
        });
        let raw_base = base_text.map_or_else(|| self.script_base(base), str::to_owned);
        let mut output = if stacked && !has_typst_limits(base) {
            weavon_ast::join_text!("limits(", raw_base, ")")
        } else {
            raw_base
        };
        if base_text.is_none() && output.is_empty() {
            output.push_str("zws");
        }
        let mut primes = 0;
        if let Some(Exp::Sym(_, text)) = sup {
            primes = prime_count(text);
            if primes > 0 {
                sup = None;
            }
        }
        if !stacked
            && base_text.is_none()
            && (sub.is_some() || sup.is_some())
            && is_multi_group(base)
        {
            let mut attached = weavon_ast::join_text!("attach(", output);
            if let Some(sub) = sub {
                attached.push_str(", b: ");
                attached.push_str(&self.expression(sub));
            }
            if let Some(sup) = sup {
                attached.push_str(", t: ");
                attached.push_str(&self.expression(sup));
            }
            attached.push(')');
            if primes > 0 {
                attached.push_str(&"'".repeat(primes));
            }
            return attached;
        }
        if primes > 0 {
            output.push_str(&"'".repeat(primes));
        }
        for (operator, script) in [('_', sub), ('^', sup)] {
            if let Some(script) = script {
                let value = self.expression(script);
                output.push(operator);
                if matches!(script, Exp::Num(..))
                    || matches!(script, Exp::Sym(..) if value.chars().all(|c| c.is_alphanumeric() || c == '.') && value != ".")
                {
                    output.push_str(&value);
                } else {
                    output.push('(');
                    output.push_str(&value);
                    output.push(')');
                }
            }
        }
        output
    }

    fn script_base(&self, exp: &Exp) -> String {
        if let Exp::Frac {
            num,
            den,
            line: true,
        } = unwrap_single(exp)
        {
            return weavon_ast::join_text!(
                "frac(",
                self.expression(num),
                ", ",
                self.expression(den),
                ")"
            );
        }
        self.expression(exp)
    }

    fn accent(&self, body: &Exp, mark: &str) -> String {
        if matches!(mark, "⏜" | "⏝") {
            let suffix = if mark == "⏜" {
                "^paren.t"
            } else {
                "_paren.b"
            };
            return weavon_ast::join_text!("limits(", self.expression(body), ")", suffix);
        }
        let name = weavon_ast::map_name! { mark,
            "\u{0300}" => "grave",
            "\u{0301}" => "acute",
            "\u{0302}" => "hat",
            "\u{0303}" => "tilde",
            "\u{0306}" => "breve",
            "\u{0307}" => "dot",
            "\u{0308}" => "dot.double",
            "\u{030a}" => "circle",
            "\u{030c}" => "caron",
            "‾" => "macron",
            "→" => "arrow",
            "\u{20d6}" => "arrow.l",
            "\u{20e1}" => "arrow.l.r",
            "¯" => "overline",
            "_" => "underline",
            "⏞" => "overbrace",
            "⏟" => "underbrace",
            "⎴" => "overbracket",
            "⎵" => "underbracket",
        };
        let value = self.expression(body);
        match name {
            Some(name) => weavon_ast::join_text!(name, "(", value, ")"),
            None => format!("accent({value}, {})", accent_char(mark)),
        }
    }

    fn table_rows(&self, rows: &[Row], cell_sep: &str, row_sep: &str) -> String {
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|cell| self.list(cell))
                    .collect::<Vec<_>>()
                    .join(cell_sep)
            })
            .collect::<Vec<_>>()
            .join(row_sep)
    }

    fn fenced(&self, open: Option<&str>, body: &[Exp], close: Option<&str>) -> String {
        let pair = (open.unwrap_or_default(), close.unwrap_or_default());
        let matrix_delim = match pair {
            ("(", ")") => Some("("),
            ("[", "]") => Some("["),
            ("{", "}") => Some("{"),
            ("|", "|") => Some("|"),
            ("∣", "∣") | ("∥", "∥") | ("‖", "‖") => Some("||"),
            _ => None,
        };
        if let [Exp::Table { rows, aligns, .. }] = body {
            if pair == ("{", "")
                && matches!(aligns, Aligns::FirstRow(_))
                && rows.first().is_some_and(|row| row.len() > 1)
            {
                return format!(
                    "cases(delim: \"{{\", {})",
                    self.table_rows(rows, " & ", ", ")
                );
            }
            if let Some(delim) = matrix_delim {
                return format!(
                    "mat(delim: \"{delim}\", {})",
                    self.table_rows(rows, ", ", "; ")
                );
            }
        }
        if let [
            Exp::Frac {
                num,
                den,
                line: false,
            },
        ] = body
            && pair == ("(", ")")
        {
            return weavon_ast::join_text!(
                "binom(",
                self.expression(num),
                ", ",
                self.expression(den),
                ")"
            );
        }
        let value = self.list(body);
        let (open, close): (std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>) = match pair {
            ("(", ")")
            | ("[", "]")
            | ("{", "}")
            | ("⟨", "⟩")
            | ("⌊", "⌋")
            | ("⌈", "⌉")
            | ("∥", "∥") => (pair.0.into(), pair.1.into()),
            (left, right) => {
                if let (Some(left), Some(right)) = (
                    stretchable_delim(left, true),
                    stretchable_delim(right, false),
                ) {
                    (
                        weavon_ast::join_text!("lr(", left).into(),
                        weavon_ast::join_text!(right, ")").into(),
                    )
                } else {
                    (
                        unpaired_delimiter(left).into(),
                        unpaired_delimiter(right).into(),
                    )
                }
            }
        };
        [&*open, &value, &*close].concat()
    }
}

fn stretchable_delim(text: &str, is_open: bool) -> Option<&'static str> {
    match text {
        "(" => Some("("),
        ")" => Some(")"),
        "[" => Some("["),
        "]" => Some("]"),
        "{" => Some("{"),
        "}" => Some("}"),
        "|" | "∣" => Some("|"),
        "‖" => Some(if is_open {
            "bar.v.double "
        } else {
            " bar.v.double"
        }),
        _ => None,
    }
}

fn unwrap_single(mut exp: &Exp) -> &Exp {
    loop {
        match exp {
            Exp::Limits(body) | Exp::Display(_, body) => exp = body,
            Exp::Group(items) => match items.as_slice() {
                [item] => exp = item,
                _ => return exp,
            },
            _ => return exp,
        }
    }
}

fn is_multi_group(mut exp: &Exp) -> bool {
    loop {
        match exp {
            Exp::Limits(body) | Exp::Display(_, body) => exp = body,
            Exp::Group(items) => return items.len() > 1,
            _ => return false,
        }
    }
}

fn has_typst_limits(exp: &Exp) -> bool {
    match unwrap_single(exp) {
        Exp::Sym(Class::Rel | Class::Op, _) => true,
        Exp::Sym(Class::FuncLimits, name) => weavon_ast::is_name!(
            name.as_str(),
            "det" | "gcd" | "inf" | "lim" | "liminf" | "limsup" | "max" | "min" | "Pr" | "sup"
        ),
        _ => false,
    }
}

fn starts_tight(value: &str) -> bool {
    value.starts_with('\'') || value.strip_prefix('\\').is_some_and(escaped_tight)
}

fn ends_tight(value: &str) -> bool {
    let mut chars = value.chars().rev();
    matches!(chars.next(), Some(c) if "()[]|,;/$#_^\\&".contains(c)) && chars.next() == Some('\\')
}

fn escaped_tight(value: &str) -> bool {
    value.starts_with(|c| "()[]|,;/$#_^\\&".contains(c))
}

fn ends_in_prime(item: &Exp) -> bool {
    match item {
        Exp::Scripts {
            sup: Some(prime),
            sub: None,
            ..
        } => ends_in_prime(prime),
        Exp::Sym(_, text) => prime_count(text) > 0,
        _ => false,
    }
}

fn compound(exp: &Exp) -> bool {
    match exp {
        Exp::Group(items) => match items.as_slice() {
            [item] => compound(item),
            _ => true,
        },
        Exp::Limits(body) | Exp::Display(_, body) => compound(body),
        Exp::Frac { .. } | Exp::Fenced { .. } | Exp::Table { .. } => true,
        _ => false,
    }
}

fn unpaired_delimiter(text: &str) -> String {
    weavon_ast::match_name! { text,
        "(" | ")" | "[" | "]" | "|" => weavon_ast::join_text!("\\", text),
        _ => text.into(),
    }
}

fn styled(style: &str, body: &str) -> String {
    let Some(pair) = weavon_ast::map_name!(
        style,
        "normal" => "upright(|)",
        "bold" => "bold(|)",
        "italic" => "italic(|)",
        "bold-italic" => "bold(italic(|))",
        "double-struck" => "bb(|)",
        "script" => "cal(|)",
        "bold-script" => "bold(cal(|))",
        "fraktur" => "frak(|)",
        "bold-fraktur" => "bold(frak(|))",
        "sans-serif" => "sans(|)",
        "sans-serif-italic" => "italic(sans(|))",
        "bold-sans-serif" => "bold(sans(|))",
        "sans-serif-bold-italic" => "bold(italic(sans(|)))",
        "monospace" => "mono(|)",
    ) else {
        return body.into();
    };
    let (open, close) = pair.split_once('|').unwrap_or(("", ""));
    [open, body, close].concat()
}

fn quote(text: &str) -> String {
    weavon_ast::join_text!(
        "\"",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t"),
        "\""
    )
}

fn symbol(text: &str) -> String {
    let primes = prime_count(text);
    if primes > 0 {
        return "'".repeat(primes);
    }
    weavon_ast::match_name! { text,
        "(" | ")" | "[" | "]" | "|" | "," | ";" | "/" | "$" | "#" | "_" | "^" | "\\" | "&" => {
            weavon_ast::join_text!("\\", text)
        },
        _ => crate::typst_symbols::name(text).unwrap_or(text).into(),
    }
}

fn builtin_function(name: &str) -> bool {
    name == "mod"
        || crate::symbols::symbol(name) == Some((Class::Func, name))
        || crate::symbols::symbols().any(|(_, class, text, _)| class == Class::Func && text == name)
}
