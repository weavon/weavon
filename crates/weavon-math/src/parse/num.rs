//! The `\num` command of the siunitx package, as the oracle reads it: signed
//! numbers, `,` as a decimal mark, `e` before an exponent, `x` for a
//! product and `i` for the imaginary unit.

use weavon_ast::Text;

use super::failure::{Expect, Follow, NumberPart, Parsed};
use super::{Parser, Stop, single};
use crate::tree::{Class, Exp};

impl Parser<'_> {
    /// `\num[OPTION]{NUMBER}`. The oracle reads each option as math and drops
    /// it.
    pub(super) fn num_command(&mut self, _name: &str) -> Parsed<Option<Exp>> {
        self.skip_space()?;
        if !matches!(self.peek(), Some('[' | '{')) {
            return self.fail_expect(
                "unexpected control sequence \\num",
                Expect::Follow {
                    letter: false,
                    next: Follow::OptionOrBrace,
                },
            );
        }
        while self.peek() == Some('[') {
            self.pos += 1;
            self.list(Stop::Bracket)?;
            self.skip_space()?;
            if !matches!(self.peek(), Some('[' | '{')) {
                return self.fail_at_cursor(Expect::Bare(r#""[" or "{""#));
            }
        }
        self.pos += 1;
        let start = self.pos;
        self.skip_plain_space();
        let mut part = if self.pos > start {
            NumberPart::SpacedStart
        } else {
            NumberPart::Start
        };
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Some(' ') => self.pos += 1,
                Some('+') if self.peek_at(1) == Some('-') => {
                    self.pos += 2;
                    items.push(Exp::Text(None, Text::const_new("\u{a0}\u{b1}\u{a0}")));
                }
                Some(',') => {
                    self.pos += 1;
                    items.push(Exp::Num(Text::const_new(".")));
                }
                Some('i') => {
                    self.pos += 1;
                    items.push(Exp::Sym(Class::Ident, Text::const_new("i")));
                }
                Some('x') => {
                    self.pos += 1;
                    items.push(times());
                }
                Some('e' | 'E') => {
                    self.pos += 1;
                    let Some(exponent) = self.signed_digits()? else {
                        return self.fail_at_cursor(Expect::Bare(r#""+" or "-""#));
                    };
                    items.push(times());
                    items.push(Exp::Scripts {
                        base: Box::new(Exp::Num(Text::const_new("10"))),
                        sub: None,
                        sup: Some(Box::new(Exp::Num(exponent))),
                        limits: None,
                    });
                }
                _ => match self.signed_digits()? {
                    Some(number) => items.push(Exp::Num(number)),
                    None => break,
                },
            }
            part = NumberPart::After;
        }
        let before = self.pos;
        self.skip_plain_space();
        if self.peek() != Some('}') {
            if self.pos > before {
                part = NumberPart::Spaced;
            }
            return self.fail_at_cursor(Expect::Number(part));
        }
        self.pos += 1;
        Ok(Some(single(items)))
    }

    /// A sign and the digits and points after it, with `−` for `-`. `None`:
    /// no sign and no digit. After a sign a digit or a point must follow.
    fn signed_digits(&mut self) -> Parsed<Option<Text>> {
        let mut number = String::new();
        let signed = matches!(self.peek(), Some('+' | '-'));
        if self.peek() == Some('-') {
            number.push('\u{2212}');
        }
        if signed {
            self.pos += 1;
        }
        let start = self.pos;
        while let Some(c) = self.peek().filter(|&c| c.is_ascii_digit() || c == '.') {
            number.push(c);
            self.pos += 1;
        }
        if self.pos > start {
            Ok(Some(number.into()))
        } else if signed {
            self.fail(self.found())
        } else {
            Ok(None)
        }
    }
}

/// The product sign of `x` and `e`.
fn times() -> Exp {
    Exp::Sym(Class::Rel, Text::const_new("\u{a0}\u{d7}\u{a0}"))
}
