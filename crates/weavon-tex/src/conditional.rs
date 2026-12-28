use crate::engine::{Cmd, Engine, Run, Scanning};
use crate::error::{Halt, Limit, Problem};
use crate::list::Mode;
use crate::node::BoxKind;
use crate::primitives::{Expand, Primitive, Test};
use crate::token::{Cat, Token};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Branch {
    Test,
    Then,
    Case,
    Else,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Cond {
    pub(crate) test: Test,
    pub(crate) negated: bool,
    pub(crate) branch: Branch,
}

impl Test {
    pub(crate) fn is_boolean(self) -> bool {
        self != Test::IfCase
    }
}

impl Engine<'_> {
    pub(crate) fn run_conditional(&mut self, test: Test, negated: bool) -> Run<()> {
        if self.conds.len() >= self.config.limits.open_blocks {
            return Err(Halt::Limit(Limit::OpenBlocks));
        }
        let own = self.conds.len();
        self.conds.push(Cond {
            test,
            negated,
            branch: Branch::Test,
        });
        if test == Test::IfCase {
            let case = self.scan_int()?;
            return self.select_case(own, case);
        }
        if self.evaluate(test)? != negated {
            self.set_branch(own, Branch::Then);
            return Ok(());
        }
        loop {
            let end = self.skip_branch(own)?;
            match end {
                Some(Expand::Or) => self.report(Problem::ExtraElse, "or")?,
                Some(Expand::Else) => {
                    self.set_branch(own, Branch::Else);
                    return Ok(());
                }
                _ => {
                    self.conds.truncate(own);
                    return Ok(());
                }
            }
        }
    }

    fn set_branch(&mut self, own: usize, branch: Branch) {
        if let Some(cond) = self.conds.get_mut(own) {
            cond.branch = branch;
        }
    }

    fn select_case(&mut self, own: usize, case: i32) -> Run<()> {
        let mut left = case;
        while left != 0 {
            match self.skip_branch(own)? {
                // A negative number skips each case.
                Some(Expand::Or) => left = left.saturating_sub(1),
                Some(Expand::Else) => {
                    self.set_branch(own, Branch::Else);
                    return Ok(());
                }
                _ => {
                    self.conds.truncate(own);
                    return Ok(());
                }
            }
        }
        self.set_branch(own, Branch::Case);
        Ok(())
    }

    /// A conditional that opened in the test, after `own`, ends on the way.
    fn skip_branch(&mut self, own: usize) -> Run<Option<Expand>> {
        loop {
            let end = self.skip_text()?;
            if self.conds.len() <= own + 1 {
                return Ok(end);
            }
            match end {
                None => return Ok(None),
                Some(Expand::Fi) => {
                    self.conds.pop();
                }
                Some(_) => {}
            }
        }
    }

    fn skip_text(&mut self) -> Run<Option<Expand>> {
        let test = self.conds.last().map_or(Test::IfFalse, |cond| cond.test);
        let outer = std::mem::replace(&mut self.scanning, Scanning::Skipping(test));
        let mut depth = 0;
        let end = loop {
            let Some(token) = self.fetch()? else {
                break None;
            };
            match self.cmd(token) {
                Cmd::Primitive(Primitive::Test(_)) => depth += 1,
                Cmd::Primitive(Primitive::Expand(
                    code @ (Expand::Fi | Expand::Else | Expand::Or),
                )) => {
                    if depth == 0 {
                        break Some(code);
                    }
                    if code == Expand::Fi {
                        depth -= 1;
                    }
                }
                _ => {}
            }
        };
        self.scanning = outer;
        Ok(end)
    }

    pub(crate) fn end_branch(&mut self, token: Token, code: Expand) -> Run<()> {
        let Some(cond) = self.conds.last().copied() else {
            return self.report(Problem::ExtraElse, code.name());
        };
        let own = self.conds.len() - 1;
        let expected = match (cond.branch, code) {
            (Branch::Test, _) => {
                // The test is not complete. A `\relax` ends the number or the
                // text that the test reads.
                self.back(token)?;
                return self.back(Token::RELAX);
            }
            (_, Expand::Fi) => {
                self.conds.pop();
                return Ok(());
            }
            (Branch::Then, Expand::Else) | (Branch::Case, _) => true,
            _ => false,
        };
        if !expected {
            return self.report(Problem::ExtraElse, code.name());
        }
        while !matches!(self.skip_branch(own)?, Some(Expand::Fi) | None) {}
        self.conds.truncate(own);
        Ok(())
    }

    fn evaluate(&mut self, test: Test) -> Run<bool> {
        Ok(match test {
            Test::If | Test::IfCat => {
                let left = self.next_character()?;
                let right = self.next_character()?;
                if test == Test::If {
                    left.map(|(ch, _)| ch) == right.map(|(ch, _)| ch)
                } else {
                    left.map(|(_, cat)| cat) == right.map(|(_, cat)| cat)
                }
            }
            Test::IfNum | Test::IfDim | Test::IfAbsNum | Test::IfAbsDim => {
                let left = self.scan_operand(test)?;
                let relation = self.scan_relation()?;
                let right = self.scan_operand(test)?;
                let is_absolute = matches!(test, Test::IfAbsNum | Test::IfAbsDim);
                let size = |value: i32| match is_absolute {
                    true => i64::from(value).abs(),
                    false => i64::from(value),
                };
                size(left).cmp(&size(right)) == relation
            }
            Test::IfOdd => self.scan_int()? % 2 != 0,
            Test::IfVMode => self.list.mode.is_vertical(),
            Test::IfHMode => self.list.mode.is_horizontal(),
            Test::IfMMode => self.list.mode.is_math(),
            Test::IfInner => matches!(
                self.list.mode,
                Mode::InternalVertical | Mode::RestrictedHorizontal | Mode::Math
            ),
            Test::IfVoid => self.scan_box_kind()?.is_none(),
            Test::IfHBox => self.scan_box_kind()? == Some(BoxKind::Horizontal),
            Test::IfVBox => self.scan_box_kind()? == Some(BoxKind::Vertical),
            Test::IfX => {
                let outer = std::mem::replace(&mut self.scanning, Scanning::Normal);
                let left = self.fetch()?;
                let right = self.fetch()?;
                self.scanning = outer;
                match (left, right) {
                    (Some(left), Some(right)) => self.same_meaning(left, right)?,
                    _ => false,
                }
            }
            Test::IfEof => {
                let stream = self.scan_int()?;
                self.at_end_of_stream(stream)
            }
            Test::IfTrue => true,
            Test::IfFalse | Test::IfCase => false,
            Test::IfDefined => {
                let outer = std::mem::replace(&mut self.scanning, Scanning::Normal);
                let token = self.fetch()?;
                self.scanning = outer;
                token.is_some_and(|token| self.cmd(token) != Cmd::Undefined)
            }
            Test::IfCsName => {
                let base = self.scratch.len();
                self.scan_csname()?;
                let text = self.take_text(base);
                self.names
                    .find(&text)
                    .is_some_and(|name| self.cmd(Token::name(name)) != Cmd::Undefined)
            }
            Test::IfFontChar => self.scan_font_char()?.is_some(),
            Test::IfInCsName => self.in_csname > 0,
            Test::IfPrimitive => {
                let outer = std::mem::replace(&mut self.scanning, Scanning::Normal);
                let token = self.fetch()?;
                self.scanning = outer;
                match token {
                    Some(token) => self.is_primitive(token)?,
                    None => false,
                }
            }
        })
    }

    fn scan_operand(&mut self, test: Test) -> Run<i32> {
        if matches!(test, Test::IfNum | Test::IfAbsNum) {
            self.scan_int()
        } else {
            self.scan_dimen()
        }
    }

    fn scan_relation(&mut self) -> Run<std::cmp::Ordering> {
        let token = self.next_nonblank()?;
        Ok(match token.and_then(Token::as_char) {
            Some(('<', Cat::Other)) => std::cmp::Ordering::Less,
            Some(('=', Cat::Other)) => std::cmp::Ordering::Equal,
            Some(('>', Cat::Other)) => std::cmp::Ordering::Greater,
            _ => {
                self.report_token(Problem::MissingRelation, token)?;
                self.back_some(token)?;
                std::cmp::Ordering::Equal
            }
        })
    }

    fn scan_box_kind(&mut self) -> Run<Option<BoxKind>> {
        let register = self.scan_register()?;
        Ok(self.vars.boxed(register).map(|boxed| boxed.kind))
    }
}
