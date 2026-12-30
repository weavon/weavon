//! The macros of a line and their inline output.

use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Inline, QuoteType, Target};
use weavon_core::Error;
use weavon_core::shared::stringify;

use super::{
    Parser, attach, code, diagnostic, function, line_args, remove_seams, request, standard_name,
};
use crate::CrateResult as Result;
use crate::escape::{Arg, Line, attr, decode, depth, push_str, words};

pub(super) fn opening(s: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(weavon_ast::match_name! { s,
        "Ao" => ("Ac", "⟨", "⟩"),
        "Bo" => ("Bc", "[", "]"),
        "Bro" => ("Brc", "{", "}"),
        "Oo" => ("Oc", "[", "]"),
        "Po" => ("Pc", "(", ")"),
        "Qo" => ("Qc", "\"", "\""),
        "So" => ("Sc", "‘", "’"),
        "Do" => ("Dc", "“", "”"),
        "Eo" => ("Ec", "", ""),
        "Xo" => ("Xc", "", ""),
        _ => return None,
    })
}

pub(super) fn callable(s: &str) -> bool {
    // Most tokens are words that do not have the shape of a macro name.
    matches!(s.as_bytes(), [b'A'..=b'Z', _] | [b'A'..=b'Z', _, _])
        && (s == "Fo"
            || opening(s).is_some()
            || weavon_data::cold::contains_line(weavon_data::cold::ROFF_MDOC_CALLABLE, s))
}

/// The number of arguments that the macro `name` takes. The arguments after
/// them are text.
fn argument_limit(name: &str) -> usize {
    weavon_ast::match_name! { name,
        "Ux" | "Ox" | "Fx" | "Nx" | "Dx" | "At" => 0,
        "In" | "Lb" => 1,
        "Xr" => 2,
        _ => usize::MAX,
    }
}

/// Whether the macro `name` puts marks around the rest of its line.
pub(super) fn encloses_line(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "Op" | "Aq" | "Bq" | "Brq" | "Pq" | "Dq" | "Sq" | "Qq" | "Ql"
    )
}

pub(super) fn delimiter(s: &str) -> bool {
    weavon_ast::is_name!(s, "." | "," | ":" | ";" | "!" | "?" | ")" | "]")
}

/// Whether `arg` is punctuation that a macro prints as plain text before or
/// between its arguments.
fn opens_or_joins(arg: &Arg<'_>) -> bool {
    weavon_ast::is_name!(arg.text, "(" | "[" | "|")
}

/// Whether the arguments after the first punctuation are plain text and not
/// further arguments of the macro `name`.
fn takes_one_group(name: &str) -> bool {
    weavon_ast::is_name!(name, "Fn" | "Nm" | "Bx" | "In" | "Lb" | "Xr" | "Lk")
}

pub(super) fn is_macro(arg: &Arg<'_>) -> bool {
    // `Sm` and `Fd` are macros only at the start of a line.
    !arg.quoted
        && match arg.text {
            "Sm" | "Fd" => starts_line(arg),
            name => callable(name),
        }
}

/// Tells if the last macro in the text of an enclosure reads the delimiters after it.
fn keeps_delimiters(tokens: &[Arg<'_>]) -> bool {
    const OTHERS: &str = "Pf Ns Ap Fc Ac Bc Brc Oc Pc Qc Sc Dc Ec Xc";
    let other = |token: &Arg<'_>| {
        encloses_line(token.text) || OTHERS.split(' ').any(|name| name == token.text)
    };
    let last = tokens
        .iter()
        .rfind(|token| is_macro(token) || !token.quoted && other(token));
    last.is_some_and(|token| !other(token))
}

/// Whether `arg` is the macro name at the start of a line. Each argument of
/// the macro has a larger offset.
fn starts_line(arg: &Arg<'_>) -> bool {
    !arg.quoted && arg.offset <= 1
}

/// Whether the token at `index` is on the source line of the token before it.
fn continues_line(tokens: &[Arg<'_>], index: usize) -> bool {
    // A macro name has the offset 1, and its arguments come after it.
    let before = index.checked_sub(1).and_then(|before| tokens.get(before));
    before
        .zip(tokens.get(index))
        .is_some_and(|(before, token)| token.offset > before.offset.max(1))
}

// Index closing macros and trailing punctuation in one pass.
pub(super) struct InlineTokens<'a, 'text> {
    pub(super) tokens: &'a [Arg<'text>],
    closes: Vec<usize>,
    content_ends: Vec<usize>,
    /// For each token, the index after the last token of its line. The lines of an enclosure are a
    /// part of the line that opens it.
    line_ends: Vec<usize>,
    /// The index of each `Sm off` and of the `Sm on` that ends it in the same
    /// enclosure.
    unspaced: Vec<(usize, usize)>,
}

/// An open enclosure, or the whole range of tokens.
#[derive(Default)]
struct Level {
    /// The index of the macro that opens the enclosure.
    open: usize,
    close: &'static str,
    /// The slot in `InlineTokens::unspaced` for an open `Sm off` without `Sm on` yet.
    off: Option<usize>,
    /// The tokens of the current line that are not in an inner enclosure.
    line: Vec<usize>,
}

impl<'a, 'text> InlineTokens<'a, 'text> {
    fn new(tokens: &'a [Arg<'text>]) -> Self {
        let mut unspaced = Vec::new();
        let mut closes = vec![tokens.len(); tokens.len()];
        let mut line_ends = closes.clone();
        let mut content_ends = Vec::with_capacity(tokens.len().saturating_add(1));
        content_ends.push(0);
        let mut content_end = 0;
        let mut level = Level::default();
        let mut outer = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            if !delimiter(token.text) {
                content_end = index + 1;
            }
            content_ends.push(content_end);
            let closing = !token.quoted && !outer.is_empty() && token.text == level.close;
            if closing || !continues_line(tokens, index) {
                for place in level.line.drain(..) {
                    *line_ends.at_mut(place) = index;
                }
            }
            if closing && let Some(next) = outer.pop() {
                *closes.at_mut(level.open) = index;
                level = next;
            }
            level.line.push(index);
            if token.quoted {
                continue;
            }
            let close = if token.text == "Fo" {
                Some("Fc")
            } else {
                opening(token.text).map(|(close, _, _)| close)
            };
            if let Some(close) = close {
                let inner = Level {
                    open: index,
                    close,
                    ..Level::default()
                };
                outer.push(std::mem::replace(&mut level, inner));
            } else if token.text == "Sm" && starts_line(token) {
                match tokens.get(index + 1).map(|arg| arg.text) {
                    Some("off") => {
                        if level.off.is_none() {
                            level.off = Some(unspaced.len());
                            unspaced.push((index, usize::MAX));
                        }
                    }
                    Some("on") => {
                        if let Some(slot) = level.off.take() {
                            unspaced.at_mut(slot).1 = index;
                        }
                    }
                    _ => {}
                }
            }
        }
        Self {
            tokens,
            closes,
            content_ends,
            line_ends,
            unspaced,
        }
    }

    /// Returns the end of the contents of an enclosure of one line that starts
    /// at `start`. The punctuation at the end of the line comes after the
    /// enclosure, unless it follows the arguments of a macro.
    fn enclosed(&self, start: usize, end: usize) -> usize {
        let content = start.max(self.content_ends[end]);
        if keeps_delimiters(self.tokens.at(start..content)) {
            end
        } else {
            content
        }
    }
}

impl<'a> Parser<'a> {
    pub(super) fn macro_tokens(
        &mut self,
        line: &'a Line<'a>,
        mac: &'a str,
        text: &'a str,
        level: usize,
    ) -> Result<Vec<Arg<'a>>> {
        let mut tokens = vec![Arg {
            text: mac,
            quoted: false,
            offset: 1,
        }];
        tokens.extend(line_args(line, text));
        if mac == "Fd" {
            for token in tokens.iter_mut().skip(1) {
                token.quoted |= callable(token.text);
            }
        }
        self.enclosure(tokens, level)
    }

    pub(super) fn enclosure(&mut self, tokens: Vec<Arg<'a>>, level: usize) -> Result<Vec<Arg<'a>>> {
        let mut result = Vec::new();
        let mut pending = tokens.into_iter();
        let mut ends = Vec::new();
        let mut empty = false;
        loop {
            while let Some(token) = pending.next() {
                // The first argument of `Eo` is its mark and not its contents.
                empty &= result
                    .last()
                    .is_some_and(|last: &Arg<'_>| last.text == "Eo");
                if !token.quoted {
                    if token.text == "Fo" {
                        result.push(token);
                        pending = self.function(pending, &mut result)?.into_iter();
                        continue;
                    }
                    if let Some((end, _, _)) = opening(token.text) {
                        ends.push(end);
                        empty = true;
                        depth(level + ends.len(), self.limit)?;
                    } else if ends.last() == Some(&token.text) {
                        ends.pop();
                    }
                }
                result.push(token);
            }
            if ends.is_empty() {
                return Ok(result);
            }
            let Some(line) = self.lines.get(self.i) else {
                if ends.iter().all(|&end| end == "Xc") {
                    return Ok(result);
                }
                return Err(crate::BoxError::from(Error::Parse(
                    weavon_core::shared::text_from("The mdoc enclosure has no closing macro."),
                )));
            };
            self.i += 1;
            let (mac, text) = request(line);
            let mut tokens = Vec::new();
            if !mac.is_empty() {
                tokens.push(Arg {
                    text: mac,
                    quoted: false,
                    offset: 1,
                });
            }
            if self.compat && empty && ends.last() == Some(&mac) {
                return Err(crate::BoxError::from(diagnostic(
                    line,
                    1,
                    &weavon_data::prefix_debug_str("Macro ", mac),
                    "expecting text lines or inline macros\n",
                )));
            }
            empty = false;
            tokens.extend(line_args(line, text));
            if mac.is_empty() {
                for token in &mut tokens {
                    token.quoted = true;
                }
            }
            pending = tokens.into_iter();
        }
    }

    pub(super) fn inlines(&mut self, tokens: &[Arg<'_>], level: usize) -> Result<Vec<Inline>> {
        let mut index = 0;
        self.inline_range(&InlineTokens::new(tokens), &mut index, tokens.len(), level)
    }

    pub(super) fn inline_range(
        &mut self,
        line: &InlineTokens<'_, '_>,
        index: &mut usize,
        end: usize,
        level: usize,
    ) -> Result<Vec<Inline>> {
        depth(level, self.limit)?;
        let tokens = line.tokens.get(..end).unwrap_or_default();
        let mut out = Vec::new();
        let mut glue = false;
        let mut seams = Vec::new();
        let mut text_line = None;
        let mut after_function = false;
        while let Some(token) = tokens.get(*index) {
            let name = token.text;
            let mut seam = false;
            if token.offset <= 1 {
                seam = text_line.replace(token.quoted) == Some(!token.quoted);
            }
            *index += 1;
            let line_end = line.line_ends[*index - 1].min(end);
            // Pandoc puts a space between `.Fc` and a delimiter.
            let mut joint = !token.quoted && delimiter(name) && !after_function;
            after_function = false;
            let value = if !is_macro(token) {
                vec![Inline::Str(weavon_core::shared::text_owned(decode(
                    name, false,
                )))]
            } else if let Some((_, left, right)) = opening(name) {
                let close = line.closes[*index - 1].min(end);
                let (mut left, mut right) = (left.to_owned(), right.to_owned());
                if name == "Eo"
                    && *index < close
                    && continues_line(tokens, *index)
                    && !is_macro(&tokens[*index])
                {
                    left = decode(tokens[*index].text, false);
                    *index += 1;
                }
                let value = self.inline_range(line, index, close, level + 1)?;
                if close < end {
                    *index += 1;
                    let line_end = line.line_ends[close].min(end);
                    if name == "Eo" && *index < line_end && !is_macro(&tokens[*index]) {
                        right = decode(tokens[*index].text, false);
                        *index += 1;
                    }
                }
                surround(&left, value, &right)
            } else {
                weavon_ast::match_name! { name,
                    "Ns" => {
                        glue = true;
                        continue;
                    },
                    "Sm" => {
                        let start = *index - 1;
                        let argument = tokens.get(*index).filter(|_| *index < line_end);
                        *index = line_end;
                        let off = !self.spaces_after(argument.map_or("", |arg| arg.text));
                        if off && !self.spacing && self.compat {
                            out.push(repeated_sm_off());
                        }
                        let on = line
                            .unspaced
                            .binary_search_by_key(&start, |&(s, _)| s)
                            .ok()
                            .and_then(|i| line.unspaced.get(i))
                            .map(|&(_, on)| on)
                            .filter(|&on| self.spacing && on < end);
                        self.spacing = !off;
                        if let Some(on) = on {
                            if !matches!(out.last(), Some(Inline::Space | Inline::LineBreak)) {
                                out.push(Inline::Space);
                            }
                            let value = self.inline_range(line, index, on, level + 1)?;
                            attach(&mut out, value, false);
                            glue = false;
                        }
                        continue;
                    },
                    "Ap" => {
                        joint = true;
                        vec![Inline::Str(weavon_core::shared::text_from("’"))]
                    },
                    "Op" | "Aq" | "Bq" | "Brq" | "Pq" | "Dq" | "Sq" | "Qq" | "Pf" | "Ql" => {
                        while name != "Pf"
                            && let Some(arg) = tokens.get(*index).filter(|arg| opens_or_joins(arg))
                        {
                            let text = weavon_core::shared::text_from(arg.text);
                            attach(&mut out, vec![Inline::Str(text)], self.spacing && !glue);
                            glue = arg.text != "|";
                            *index += 1;
                        }
                        let start = *index;
                        let content = if name == "Pf" {
                            end.min(start + 1)
                        } else {
                            line.enclosed(start, line_end.max(start))
                        };
                        let value = self.inline_range(line, index, content, level + 1)?;
                        weavon_ast::match_name! { name,
                            "Op" | "Bq" => surround("[", value, "]"),
                            "Pq" => surround("(", value, ")"),
                            "Aq" => surround("⟨", value, "⟩"),
                            "Brq" => surround("{", value, "}"),
                            "Sq" => vec![Inline::Quoted(QuoteType::SingleQuote, value)],
                            "Qq" => surround("\"", value, "\""),
                            "Pf" => value,
                            "Ql" => vec![code(name, stringify(&value).into_string())],
                            _ => vec![Inline::Quoted(QuoteType::DoubleQuote, value)],
                        }
                    },
                    "Fo" => {
                        after_function = true;
                        self.function_text(line, index, end, level)?
                    },
                    _ => self.arguments_for(name, &tokens[..line_end], index),
                }
            };
            let split = matches!(value.first(), Some(Inline::Space | Inline::LineBreak));
            let seam = seam.then_some(out.len());
            attach(&mut out, value, self.spacing && !joint && !glue && !split);
            seams.extend(seam.filter(|&place| out.get(place) == Some(&Inline::Space)));
            glue = weavon_ast::is_name!(name, "Ap" | "Pf" | "(" | "[");
            // A bar that does not end the arguments of a macro has a space
            // after it, also at the end of the line.
            if name == "|"
                && !token.quoted
                && self.spacing
                && (*index)
                    .checked_sub(2)
                    .and_then(|before| line.tokens.get(before))
                    .is_none_or(|before| is_macro(before) || opens_or_joins(before))
            {
                out.push(Inline::Space);
            }
        }
        if self.compat && !self.spacing {
            remove_seams(&mut out, seams);
        }
        Ok(out)
    }

    fn arguments_for(&mut self, name: &str, tokens: &[Arg<'_>], index: &mut usize) -> Vec<Inline> {
        let whole = weavon_ast::is_name!(name, "St" | "Ex");
        let limit = argument_limit(name);
        let mut out = Vec::new();
        loop {
            let mut glue = false;
            while !whole
                && limit > 0
                && let Some(arg) = tokens.get(*index).filter(|arg| opens_or_joins(arg))
            {
                let bar = arg.text == "|";
                if bar && out.is_empty() && name == "Fl" {
                    out.push(code("Fl", "-".into()));
                }
                attach(
                    &mut out,
                    vec![Inline::Str(weavon_core::shared::text_from(arg.text))],
                    bar || !glue,
                );
                glue = !bar;
                *index += 1;
            }
            let start = *index;
            while let Some(arg) = tokens.get(*index).filter(|_| *index - start < limit) {
                if is_macro(arg)
                    || !(whole || name == "Lk" && *index > start)
                        && (name != "St" && delimiter(arg.text) || opens_or_joins(arg))
                {
                    break;
                }
                *index += 1;
            }
            if name == "Lk" {
                while *index > start + 1
                    && tokens
                        .get(*index - 1)
                        .is_some_and(|arg| delimiter(arg.text))
                {
                    *index -= 1;
                }
            }
            let parameters = tokens
                .get(start..*index)
                .unwrap_or_default()
                .iter()
                .map(|arg| decode(arg.text, false))
                .collect::<Vec<_>>();
            if parameters.is_empty()
                && tokens
                    .get(*index)
                    .is_some_and(|arg| !arg.quoted && arg.text == "Xo")
            {
                break;
            }
            if !parameters.is_empty() || out.is_empty() {
                let value = self.inline_macro(name, &parameters);
                attach(&mut out, value, self.spacing && !glue);
            }
            if whole || limit == 0 || takes_one_group(name) {
                break;
            }
            let punctuation = *index;
            while let Some(arg) = tokens.get(*index) {
                if !delimiter(arg.text) {
                    break;
                }
                *index += 1;
            }
            let next = tokens
                .get(*index..)
                .unwrap_or_default()
                .iter()
                .find(|arg| !opens_or_joins(arg));
            if next.is_none_or(is_macro) {
                *index = punctuation;
                break;
            }
            for arg in tokens.get(punctuation..*index).unwrap_or_default() {
                push_str(&mut out, arg.text);
            }
        }
        out
    }

    fn inline_macro(&mut self, name: &str, values: &[String]) -> Vec<Inline> {
        let arg = values.first().map_or("", String::as_str);
        let text = values.join(if self.spacing { " " } else { "" });
        // Each argument is one string, also when it has spaces. Without spacing, they are one
        // string together.
        let strings = |values: &[String]| {
            let mut out = Vec::new();
            for (index, value) in values.iter().enumerate() {
                if index > 0 && !self.spacing {
                    push_str(&mut out, value);
                    continue;
                }
                if index > 0 {
                    out.push(Inline::Space);
                }
                out.push(Inline::Str(weavon_core::shared::text_from(value)));
            }
            out
        };
        weavon_ast::match_name! { name,
            "Nm" => {
                if self.section == "NAME" && self.name.is_empty() {
                    self.name.clone_from(&text);
                }
                vec![code(
                    if self.section == "NAME" { "" } else { "Nm" },
                    if values.is_empty() {
                        self.name.clone()
                    } else {
                        text
                    },
                )]
            },
            "Nd" => {
                if self.section == "NAME" {
                    words(&weavon_data::concat2("— ", &text))
                } else {
                    Vec::new()
                }
            },
            "Fl" => {
                if values.is_empty() {
                    vec![code("Fl", "-".into())]
                } else {
                    let mut out = Vec::with_capacity(values.len().saturating_mul(2));
                    for v in values {
                        if !out.is_empty() {
                            out.push(Inline::Space);
                        }
                        out.push(code("Fl", weavon_data::concat2("-", v)));
                    }
                    out
                }
            },
            "Ar" | "Fa" | "Ft" | "Va" | "Vt" => {
                if values.is_empty() {
                    Vec::new()
                } else {
                    vec![code("variable", text)]
                }
            },
            "Fd" => {
                if values.is_empty() {
                    Vec::new()
                } else {
                    vec![code(name, text)]
                }
            },
            "Cm" | "Ic" | "Ev" | "Li" | "Dv" | "Er" | "Cd" => vec![code(name, text)],
            "In" => vec![code(name, weavon_data::concat3("<", &text, ">"))],
            "Fn" => {
                let arguments = values.iter().skip(1);
                function::call(
                    arg.into(),
                    arguments.map(|value| vec![code("variable", value.clone())]),
                )
            },
            "St" => {
                let mut standard = words(standard_name(arg));
                for value in values.iter().skip(1) {
                    attach(&mut standard, words(value), self.spacing);
                }
                standard
            },
            "Em" => vec![Inline::Emph(strings(values))],
            "Sy" => vec![Inline::Strong(strings(values))],
            "An" => {
                if arg.starts_with('-') {
                    self.author_split = arg == "-split";
                    Vec::new()
                } else {
                    let mut out = Vec::new();
                    if self.author_split {
                        out.push(Inline::LineBreak);
                    }
                    out.push(Inline::span(attr(name), strings(values)));
                    out
                }
            },
            "Pa" => {
                if values.is_empty() {
                    Vec::new()
                } else {
                    vec![Inline::span(attr(name), strings(values))]
                }
            },
            "Sx" | "Ad" | "Ms" => vec![Inline::span(attr(name), strings(values))],
            "Xr" => {
                let label = values
                    .get(1)
                    .map_or_else(|| arg.into(), |s| weavon_data::concat4(arg, "(", s, ")"));
                vec![Inline::span(attr(name), vec![Inline::Str(label.into())])]
            },
            "Lk" | "Mt" => {
                let (label, url) = if name == "Mt" {
                    (values, weavon_data::concat2("mailto:", &text))
                } else if values.len() > 1 {
                    (&values[1..], arg.into())
                } else {
                    (values, arg.into())
                };
                vec![Inline::link(
                    Attr::default(),
                    strings(label),
                    Target::new(url, ""),
                )]
            },
            "Ux" | "Ox" | "Fx" | "Nx" | "Dx" | "Bx" | "At" => {
                let system = weavon_ast::match_name! { name,
                    "Ux" => "UNIX",
                    "Ox" => "OpenBSD",
                    "Fx" => "FreeBSD",
                    "Nx" => "NetBSD",
                    "Dx" => "DragonFly BSD",
                    "At" => "AT&T UNIX",
                    _ => "BSD",
                };
                if name == "Bx" && !text.is_empty() {
                    words(&weavon_data::concat2(&text, "BSD"))
                } else {
                    words(&weavon_data::concat3(system, " ", &text))
                }
            },
            "Ex" => {
                let mut out = if let Some(utility) = values.get(1) {
                    vec![
                        Inline::Str(weavon_core::shared::text_from("The")),
                        Inline::Space,
                        code("Nm", utility.clone()),
                        Inline::Space,
                        Inline::Str(weavon_core::shared::text_from("utility")),
                    ]
                } else {
                    words("The utility")
                };
                attach(
                    &mut out,
                    words("exits 0 on success, and >0 if an error occurs."),
                    true,
                );
                out
            },
            "Lb" => vec![
                Inline::Str(weavon_core::shared::text_from("library")),
                Inline::Space,
                Inline::Quoted(QuoteType::DoubleQuote, strings(values)),
            ],
            _ => strings(values),
        }
    }
}

/// Pandoc keeps `Sm off` as raw text when the mode is already off.
pub(super) fn repeated_sm_off() -> Inline {
    let raw = (weavon_ast::Format("mdoc".into()), "Sm off".into());
    Inline::RawInline(Box::new(raw))
}

fn surround(left: &str, value: Vec<Inline>, right: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    if !left.is_empty() {
        push_str(&mut out, left);
    }
    attach(&mut out, value, false);
    if !right.is_empty() {
        push_str(&mut out, right);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_listed_macro_is_callable() {
        let list = weavon_data::cold::get(weavon_data::cold::ROFF_MDOC_CALLABLE);
        assert!(list.lines().count() > 50);
        for name in list.lines() {
            assert!(callable(name), "{name}");
        }
    }

    #[test]
    fn nested_sm_off_pairs_stay_sorted_for_binary_search() {
        let arg = |text, offset| Arg {
            text,
            quoted: false,
            offset,
        };
        let tokens = [
            arg("Sm", 1),
            arg("off", 4),
            arg("Bo", 1),
            arg("Sm", 1),
            arg("off", 4),
            arg("Sm", 1),
            arg("on", 4),
            arg("Bc", 1),
            arg("Sm", 1),
            arg("on", 4),
        ];
        let indexed = InlineTokens::new(&tokens);
        assert_eq!(indexed.unspaced, vec![(0, 8), (3, 5)]);
    }
}
