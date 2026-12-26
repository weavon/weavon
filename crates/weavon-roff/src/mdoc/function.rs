//! The `.Fo`, `.Fa` and `.Fc` macros, which give one function on several lines.

use std::borrow::Cow;

use weavon_ast::Inline;

use super::{
    InlineTokens, Parser, attach, callable, code, delimiter, diagnostic, line_args, request,
};
use crate::CrateResult as Result;
use crate::escape::{Arg, Line, decode, push_str};

/// Gives `name(a, b)`.
pub(super) fn call(name: String, arguments: impl IntoIterator<Item = Vec<Inline>>) -> Vec<Inline> {
    let mut out = vec![code("Fn", name)];
    push_str(&mut out, "(");
    for (index, argument) in arguments.into_iter().enumerate() {
        if index > 0 {
            push_str(&mut out, ",");
            out.push(Inline::Space);
        }
        attach(&mut out, argument, false);
    }
    push_str(&mut out, ")");
    out
}

fn marker(name: &'static str) -> Arg<'static> {
    Arg {
        text: name,
        quoted: false,
        offset: 0,
    }
}

fn is_marker(token: &Arg<'_>, name: &str) -> bool {
    !token.quoted && token.text == name
}

fn literal(text: &str) -> String {
    let kind = match text {
        "(" | "[" => "Delim Open ",
        "|" => "Delim Middle ",
        _ if delimiter(text) => "Delim Close ",
        _ => "Lit ",
    };
    weavon_data::prefix_debug_str(kind, text)
}

impl<'a> Parser<'a> {
    /// Adds the name, the `.Fa` lines and the `.Fc` of a function to `out`.
    ///
    /// `rest` has the tokens after `Fo` on its line. Returns the tokens after `Fc` on its line.
    /// At other text Pandoc stops with an error, and native mode ends the function.
    pub(super) fn function(
        &mut self,
        mut rest: std::vec::IntoIter<Arg<'a>>,
        out: &mut Vec<Arg<'a>>,
    ) -> Result<Vec<Arg<'a>>> {
        let lines = self.lines;
        let opening = lines.get(self.i.saturating_sub(1));
        let name = rest.next();
        if self.compat
            && let Some(line) = opening
        {
            let Some(name) = name else {
                return Err(diagnostic(line, line.text.len(), "Eol", "").into());
            };
            let is_delimiter = delimiter(name.text) || matches!(name.text, "(" | "[" | "|");
            let extra = if is_delimiter {
                Some(name)
            } else {
                rest.next()
            };
            if let Some(extra) = extra {
                return Err(diagnostic(line, extra.offset, &literal(extra.text), "").into());
            }
        }
        out.push(Arg {
            quoted: true,
            ..name.unwrap_or(marker(""))
        });
        if rest.len() > 0 {
            out.push(marker("Fa"));
            out.extend(rest);
        }
        while let Some(line) = lines.get(self.i) {
            let (mac, text) = request(line);
            match mac {
                "Fa" => {
                    out.push(marker("Fa"));
                    let arguments = line_args(line, text);
                    let mut macros = arguments
                        .iter()
                        .filter(|arg| !arg.quoted && (callable(arg.text) || arg.text == "Fc"));
                    if self.compat
                        && let Some(arg) = macros.next()
                    {
                        let token = weavon_data::prefix_debug_str("Macro ", arg.text);
                        let expected = "expecting end of input\n";
                        return Err(diagnostic(line, arg.offset, &token, expected).into());
                    }
                    out.extend(arguments);
                }
                "Fc" => {
                    self.i += 1;
                    out.push(marker("Fc"));
                    return Ok(line_args(line, text));
                }
                "" if line.text == "." => {}
                _ if !self.compat => break,
                "" if line.text.is_empty() => {
                    return Err(diagnostic(line, 0, "Blank", "").into());
                }
                "" => {
                    let token = weavon_data::prefix_debug_str("Str ", &line.text);
                    return Err(diagnostic(line, 0, &token, "").into());
                }
                _ => return Err(super::macro_error(line, 1, mac).into()),
            }
            self.i += 1;
        }
        if self.compat
            && let Some(last) = lines.last()
        {
            let end = Line {
                text: Cow::Borrowed(""),
                number: last.number.saturating_add(1),
                ..last.clone()
            };
            return Err(diagnostic(&end, 0, "Blank", "").into());
        }
        out.push(marker("Fc"));
        Ok(Vec::new())
    }

    /// Gives the text of the tokens that [`Parser::function`] added. Each `Fa` is one argument.
    pub(super) fn function_text(
        &mut self,
        line: &InlineTokens<'_, '_>,
        index: &mut usize,
        end: usize,
        level: usize,
    ) -> Result<Vec<Inline>> {
        let tokens = line.tokens.get(..end).unwrap_or_default();
        let name = tokens.get(*index).map_or("", |name| name.text);
        *index = end.min(*index + 1);
        let mut arguments = Vec::new();
        while tokens
            .get(*index)
            .is_some_and(|token| is_marker(token, "Fa"))
        {
            let rest = tokens.get(*index + 1..).unwrap_or_default();
            let length = rest
                .iter()
                .position(|token| is_marker(token, "Fa") || is_marker(token, "Fc"));
            let next = length.map_or(end, |length| *index + 1 + length);
            arguments.push(self.inline_range(line, index, next, level + 1)?);
        }
        *index = end.min(*index + 1);
        Ok(call(decode(name, false), arguments))
    }
}
