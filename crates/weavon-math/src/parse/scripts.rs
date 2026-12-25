//! The subscripts, the superscripts and the prime marks after a base.

use super::commands::sym;
use super::failure::{Expect, Parsed};
use super::{Parser, is_stray, primes, quoted};
use crate::tree::{Class, Exp};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ScriptSide {
    Sub,
    Sup,
}

impl ScriptSide {
    fn apply(self, base: Exp, arg: Exp, other: Option<Exp>, limits: Option<bool>) -> Exp {
        let (sub, sup) = match self {
            Self::Sub => (Some(arg), other),
            Self::Sup => (other, Some(arg)),
        };
        Exp::Scripts {
            base: Box::new(base),
            sub: sub.map(Box::new),
            sup: sup.map(Box::new),
            limits,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ScriptMarker {
    Argument(ScriptSide),
    Prime,
}

impl ScriptMarker {
    fn side(self) -> ScriptSide {
        match self {
            Self::Argument(side) => side,
            Self::Prime => ScriptSide::Sup,
        }
    }
}

impl Parser<'_> {
    pub(super) fn scripts_on(&mut self, base: Exp) -> Parsed<Exp> {
        self.scripts_with(base, Self::read_script)
    }

    /// The scripts after `base`, each read with `read`.
    pub(super) fn scripts_with(
        &mut self,
        base: Exp,
        read: fn(&mut Self, ScriptMarker) -> Parsed<Exp>,
    ) -> Parsed<Exp> {
        let mut limits = None;
        self.skip_space()?;
        if self.peek() == Some('\\')
            && matches!(self.peek_at(1), Some('l' | 'n'))
            && (self.at_word("limits") || self.at_word("nolimits"))
        {
            let on = self.at_word("limits");
            self.pos += if on { 7 } else { 9 };
            limits = Some(on);
            self.skip_space()?;
        }
        let Some(marker) = self.script_marker() else {
            return Ok(base);
        };
        let arg = read(self, marker)?;
        self.skip_space()?;
        let other = self
            .script_marker()
            .filter(|other| other.side() != marker.side())
            .map(|other| read(self, other))
            .transpose()?;
        Ok(marker.side().apply(base, arg, other, limits))
    }

    fn script_marker(&self) -> Option<ScriptMarker> {
        match self.peek()? {
            '^' => Some(ScriptMarker::Argument(ScriptSide::Sup)),
            '_' => Some(ScriptMarker::Argument(ScriptSide::Sub)),
            '\'' => Some(ScriptMarker::Prime),
            _ => None,
        }
    }

    fn read_script(&mut self, marker: ScriptMarker) -> Parsed<Exp> {
        match marker {
            ScriptMarker::Argument(_) => {
                self.pos += 1;
                self.script_argument()
            }
            ScriptMarker::Prime => Ok(self.prime_marks()),
        }
    }

    /// The prime marks at the cursor, as the superscript that they make.
    fn prime_marks(&mut self) -> Exp {
        let start = self.pos;
        while self.peek() == Some('\'') {
            self.pos += 1;
        }
        Exp::Sym(Class::Op, primes(self.pos - start))
    }

    /// A script takes one argument. Braces keep a sequence of tokens together.
    /// A style command is not an argument: the oracle reports it after the
    /// white space that follows it.
    fn script_argument(&mut self) -> Parsed<Exp> {
        self.skip_space()?;
        if let Some(len) = self.style_command() {
            let name: String = self
                .chars
                .get(self.pos + 1..self.pos + len)
                .unwrap_or_default()
                .iter()
                .collect();
            self.pos += len;
            self.skip_space()?;
            return self.fail_expect(
                &weavon_ast::join_text!("unexpected control sequence \\", name),
                Expect::Space,
            );
        }
        match self.peek() {
            None => self.fail_expect("unexpected eof", Expect::Script),
            Some(c) if is_stray(c) => self.fail_expect(
                &weavon_ast::join_text!("unexpected ", quoted(c)),
                Expect::Script,
            ),
            Some('^' | '_') => {
                self.enter()?;
                let result = self.scripts_on(sym(Class::Ord, ""));
                self.depth -= 1;
                result
            }
            _ => self.expression(),
        }
    }

    /// A script in a table cell after `&`.
    pub(super) fn cell_script(&mut self, marker: ScriptMarker) -> Parsed<Exp> {
        let start = self.pos;
        self.read_script(marker)
            .or_else(|failure| self.cell_end_at(start, failure))
    }
}
