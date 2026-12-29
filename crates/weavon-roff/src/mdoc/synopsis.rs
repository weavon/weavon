//! The line blocks of the SYNOPSIS section.

use weavon_ast::{Block, Inline};

use super::{Parser, callable, diagnostic, encloses_line, is_macro, opening, request};
use crate::CrateResult as Result;
use crate::escape::{Arg, Line, push_str};

/// The lines before the current line, as far as they have an effect on a SYNOPSIS section.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Before {
    Heading,
    Block,
    Macro,
    Text,
}

impl Before {
    pub(super) fn after(self, line: &Line<'_>, mac: &str) -> Self {
        if mac.is_empty() {
            return if line.text == "." {
                self
            } else if line.text.trim().is_empty() {
                Self::Block
            } else {
                Self::Text
            };
        }
        weavon_ast::match_name! { mac,
            "Sh" | "Ss" => Self::Heading,
            "Pp" | "sp" | "Bl" | "Bd" | "Dl" | "D1" | "Rs" => Self::Block,
            "Fd" | "br" | "Bk" | "Ek" => if self == Self::Text { self } else { Self::Macro },
            _ => if self != Self::Text && callable(mac) { Self::Macro } else { self },
        }
    }

    /// Returns what Pandoc expects in place of `.Ss`.
    pub(super) fn expected(self) -> &'static str {
        match self {
            Self::Text => "expecting text lines or inline macros or end of input\n",
            Self::Macro => "expecting inline macro, text lines or inline macros or end of input\n",
            _ => "expecting end of input or text lines or inline macros\n",
        }
    }
}

/// Tells if a token starts a new line block, or a new line for `Nm`.
fn starts_line(token: &Arg<'_>) -> bool {
    !token.quoted
        && weavon_ast::is_name!(token.text, "Nm" | "In" | "Fd" | "Vt" | "Ft" | "Fn" | "Fo")
}

struct Tokens<'a> {
    items: Vec<Arg<'a>>,
    pos: usize,
}

impl<'a> Tokens<'a> {
    fn from_vec(items: Vec<Arg<'a>>) -> Self {
        Self { items, pos: 0 }
    }

    fn front(&self) -> Option<&Arg<'a>> {
        self.items.get(self.pos)
    }

    fn is_empty(&self) -> bool {
        self.pos >= self.items.len()
    }

    fn pop_front(&mut self) -> Option<Arg<'a>> {
        let token = *self.items.get(self.pos)?;
        self.pos += 1;
        Some(token)
    }

    fn drain_rest(&mut self) -> &[Arg<'a>] {
        let rest = self.items.get(self.pos..).unwrap_or_default();
        self.pos = self.items.len();
        rest
    }

    fn into_vec(mut self) -> Vec<Arg<'a>> {
        self.items.split_off(self.pos.min(self.items.len()))
    }
}

fn is_first(tokens: &Tokens<'_>, name: &str) -> bool {
    let first = tokens.front();
    first.is_some_and(|token| !token.quoted && token.text == name)
}

/// Removes the first token and the tokens after it, up to the next token that `ends` accepts. A
/// token inside an enclosure does not end them.
fn take<'a>(tokens: &mut Tokens<'a>, ends: fn(&Arg<'a>) -> bool) -> Vec<Arg<'a>> {
    let mut closes = Vec::new();
    let mut taken = Vec::new();
    while let Some(token) = tokens.pop_front() {
        taken.push(token);
        if !token.quoted {
            if let Some((close, _, _)) = opening(token.text) {
                closes.push(close);
            } else if token.text == "Fo" {
                closes.push("Fc");
            } else if closes.last() == Some(&token.text) {
                closes.pop();
            } else if encloses_line(token.text) {
                taken.extend_from_slice(tokens.drain_rest());
            }
        }
        if closes.is_empty() && tokens.front().is_some_and(ends) {
            break;
        }
    }
    taken
}

impl<'a> Parser<'a> {
    /// Adds the line blocks that start with `tokens`. Returns the tokens of the paragraph after
    /// them on the last line read.
    pub(super) fn synopsis(
        &mut self,
        tokens: Vec<Arg<'a>>,
        out: &mut Vec<Block>,
        level: usize,
    ) -> Result<Vec<Arg<'a>>> {
        let mut tokens = Tokens::from_vec(tokens);
        while let Some(first) = tokens.front().filter(|first| starts_line(first)) {
            let mac = first.text;
            let mut lines = Vec::new();
            match mac {
                "In" | "Fd" | "Vt" => {
                    while is_first(&tokens, mac) {
                        lines.push(self.inlines(&take(&mut tokens, is_macro), level)?);
                        self.next_macro(&mut tokens, level)?;
                    }
                }
                "Ft" => {
                    let result = self.inlines(&take(&mut tokens, is_macro), level)?;
                    self.next_macro(&mut tokens, level)?;
                    let function = if is_first(&tokens, "Fn") {
                        take(&mut tokens, is_macro)
                    } else if is_first(&tokens, "Fo") {
                        // The delimiters after `Fc` are not a part of the function.
                        take(&mut tokens, |_| true)
                    } else {
                        Vec::new()
                    };
                    if function.is_empty() {
                        lines.push(self.synopsis_text(result, &mut tokens, level)?);
                    } else {
                        let mut function = self.inlines(&function, level)?;
                        push_str(&mut function, ";");
                        lines.extend([result, function]);
                        self.next_macro(&mut tokens, level)?;
                    }
                }
                "Nm" => {
                    while is_first(&tokens, "Nm") {
                        let name = self.inlines(&take(&mut tokens, starts_line), level)?;
                        lines.push(self.synopsis_text(name, &mut tokens, level)?);
                    }
                }
                _ => break,
            }
            out.push(Block::LineBlock(lines));
        }
        Ok(tokens.into_vec())
    }

    /// Adds the text and the macros that follow `line`, up to the start of the next line.
    fn synopsis_text(
        &mut self,
        mut line: Vec<Inline>,
        tokens: &mut Tokens<'a>,
        level: usize,
    ) -> Result<Vec<Inline>> {
        self.after_text = false;
        loop {
            while tokens.front().is_some_and(|token| !starts_line(token)) {
                self.append(&mut line, &take(tokens, starts_line), false, level)?;
            }
            if !tokens.is_empty() {
                break;
            }
            let Some(source) = self.lines.get(self.i) else {
                break;
            };
            let (mac, text) = request(source);
            match mac {
                "Bk" | "Ek" => {}
                "br" => line.push(Inline::LineBreak),
                "" if source.text == "." => {}
                "" if !text.trim().is_empty() => self.append_text(&mut line, text, false),
                "Ss" => {
                    let expected =
                        "expecting synopsis inlines, end of input or text lines or inline macros\n";
                    return Err(diagnostic(source, 1, "Macro \"Ss\"", expected).into());
                }
                _ => {
                    self.next_macro(tokens, level)?;
                    if tokens.is_empty() {
                        break;
                    }
                    continue;
                }
            }
            self.i += 1;
        }
        self.close_seams(&mut line);
        self.after_text = false;
        Ok(line)
    }

    /// If there are no `tokens`, reads those of the next line when it starts with an inline macro.
    fn next_macro(&mut self, tokens: &mut Tokens<'a>, level: usize) -> Result<()> {
        if !tokens.is_empty() {
            return Ok(());
        }
        let lines = self.lines;
        while lines.get(self.i).is_some_and(|line| line.text == ".") {
            self.i += 1;
        }
        if let Some(line) = lines.get(self.i)
            && let (mac, text) = request(line)
            && (callable(mac) || mac == "Fd")
        {
            self.i += 1;
            *tokens = Tokens::from_vec(self.macro_tokens(line, mac, text, level)?);
        }
        Ok(())
    }
}
