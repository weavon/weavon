use std::rc::Rc;

use crate::engine::{Cmd, Engine, Frame, Meaning, Paragraph, Run, Scanning};
use crate::error::{Halt, Limit, Problem};
use crate::expand::Place;
use crate::primitives::{Expand, Primitive};
use crate::token::{Cat, Macro, Op, Prefixes, Token, Word};

/// A parameter in a replacement text. `at` is its index in
/// [`Engine::scratch`].
pub(crate) struct Parameter {
    at: usize,
    number: usize,
}

enum End {
    Brace,
    /// A parameter character and a left brace, which both texts keep.
    HashBrace(Token),
    RightBrace,
    Input,
}

impl Engine<'_> {
    pub(crate) fn scan_macro(
        &mut self,
        name: Token,
        prefixes: Prefixes,
        expand: bool,
    ) -> Run<Macro> {
        let outer = std::mem::replace(&mut self.scanning, Scanning::Defining(name));
        let mut code = Vec::new();
        let (parameters, end) = self.scan_parameters(&mut code)?;
        let replacement_start = code.len();
        match end {
            End::Brace | End::HashBrace(_) => {
                let base = self.scratch.len();
                let mut arguments = Vec::new();
                self.absorb(expand, Some((parameters, &mut arguments)))?;
                let mut arguments = arguments.into_iter().peekable();
                for (index, token) in self.scratch.drain(base..).enumerate() {
                    let op = match arguments.next_if(|parameter| parameter.at == base + index) {
                        Some(parameter) => Op::Argument(parameter.number),
                        None => Op::Token(token),
                    };
                    code.push(Word::new(op));
                }
                if let End::HashBrace(brace) = end {
                    code.push(Word::new(Op::Token(brace)));
                }
            }
            End::RightBrace => {
                self.report(Problem::MissingLeftBrace, "")?;
                self.align_state = self.align_state.wrapping_add(1);
            }
            End::Input => self.report_token(Problem::EndInScan, Some(name))?,
        }
        self.scanning = outer;
        Macro::new(prefixes, replacement_start, code, &self.meter)
    }

    fn scan_parameters(&mut self, code: &mut Vec<Word>) -> Run<(u8, End)> {
        let mut parameters = 0;
        let mut sign = '#';
        let mut open = None;
        loop {
            let Some(token) = self.fetch()?.map(Token::plain) else {
                return Ok((parameters, End::Input));
            };
            if token.is(Cat::BeginGroup) {
                return Ok((parameters, End::Brace));
            }
            if token.is(Cat::EndGroup) {
                return Ok((parameters, End::RightBrace));
            }
            match self.cmd(token) {
                Cmd::Char(ch, Cat::Parameter) => {
                    let Some(next) = self.fetch()?.map(Token::plain) else {
                        return Ok((parameters, End::Input));
                    };
                    if next.is(Cat::BeginGroup) {
                        self.add_delimiter(code, open, next)?;
                        return Ok((parameters, End::HashBrace(next)));
                    }
                    let expected = Token::other(char::from(b'1' + parameters));
                    if parameters == 9 || next != expected {
                        self.report_token(Problem::ParameterOrder, Some(next))?;
                        if parameters == 9 {
                            continue;
                        }
                        self.back(next)?;
                    }
                    if ch != sign {
                        sign = ch;
                        code.push(Word::new(Op::Sign(ch)));
                    }
                    parameters += 1;
                    open = Some(code.len());
                    code.push(Word::new(Op::Undelimited));
                }
                _ => self.add_delimiter(code, open, token)?,
            }
        }
    }

    fn add_delimiter(
        &mut self,
        code: &mut Vec<Word>,
        open: Option<usize>,
        token: Token,
    ) -> Run<()> {
        self.check_pending(code.len())?;
        code.push(Word::new(Op::Token(token)));
        if let Some(open) = open {
            let count = code.len() - open - 1;
            if count > Word::MAX_DELIMITER {
                return Err(Halt::Limit(Limit::PendingTokens));
            }
            code[open] = Word::new(Op::Delimited(count));
        }
        Ok(())
    }

    pub(crate) fn absorb(
        &mut self,
        expand: bool,
        mut parameters: Option<(u8, &mut Vec<Parameter>)>,
    ) -> Run<()> {
        let mut depth = 0;
        loop {
            let Some(mut token) = self.fetch()? else {
                self.report(Problem::EndInScan, "")?;
                break;
            };
            if token.is(Cat::BeginGroup) {
                depth += 1;
            } else if token.is(Cat::EndGroup) {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            } else if let Some((count, arguments)) = &mut parameters
                && self.is_parameter(token)
            {
                let next = if expand {
                    self.next_expanded()?
                } else {
                    self.fetch()?
                };
                let Some(next) = next.map(Token::plain) else {
                    continue;
                };
                if self.is_parameter(next) {
                    token = next;
                } else if let Some((digit @ '1'..='9', Cat::Other)) = next.as_char()
                    && digit as u8 - b'0' <= *count
                {
                    arguments.push(Parameter {
                        at: self.scratch.len(),
                        number: usize::from(digit as u8 - b'1'),
                    });
                } else {
                    self.report_token(Problem::ParameterNumber, Some(next))?;
                    self.back(next)?;
                }
            } else if expand && self.expand_in_text(token)? {
                continue;
            }
            self.push_scratch(token.plain())?;
        }
        Ok(())
    }

    fn is_parameter(&self, token: Token) -> bool {
        matches!(self.cmd(token), Cmd::Char(_, Cat::Parameter))
    }

    /// Expands `token` for a text that stays expanded, for example the text of
    /// `\edef`. Returns `false` when the token goes into the text as it is.
    /// The tokens of `\the` and its family go into the text with no more
    /// expansion.
    fn expand_in_text(&mut self, token: Token) -> Run<bool> {
        match self.cmd(token) {
            Cmd::Macro => {
                if matches!(self.macro_of(token), Some(code) if code.prefixes.protected) {
                    return Ok(false);
                }
            }
            Cmd::Primitive(Primitive::Expand(
                code @ (Expand::The | Expand::Unexpanded | Expand::Detokenize),
            )) => {
                self.nested(|engine| engine.copy_text(code, Place::Text))?;
                return Ok(true);
            }
            _ if self.is_expandable(token) => {}
            _ => return Ok(false),
        }
        self.expand(token)?;
        Ok(true)
    }

    pub(crate) fn call_macro(&mut self, name: Token, code: Rc<Macro>) -> Run<()> {
        let base = self.scratch.len();
        let mut ends = [0; 9];
        if code.replacement_start > 0 {
            let paragraph = if code.prefixes.long {
                Paragraph::Allowed
            } else {
                Paragraph::Problem
            };
            let outer = std::mem::replace(&mut self.scanning, Scanning::Matching(name, paragraph));
            let complete = self.match_arguments(name, &code, base, &mut ends)?;
            self.scanning = outer;
            if !complete {
                self.scratch.truncate(base);
                return Ok(());
            }
        }
        let arguments = self.take_scratch(base)?;
        self.end_template();
        self.push_frame(Frame::Call {
            at: code.replacement_start,
            code,
            arguments,
            ends,
        })
    }

    fn match_arguments(
        &mut self,
        name: Token,
        code: &Macro,
        base: usize,
        ends: &mut [u32; 9],
    ) -> Run<bool> {
        let mut parameter = 0;
        let mut program = &code.code[..code.replacement_start];
        while let [word, rest @ ..] = program {
            program = rest;
            let complete = match word.op() {
                Op::Token(expected) => {
                    if self.fetch()?.map(Token::plain) != Some(expected) {
                        self.report_token(Problem::WrongUse, Some(name))?;
                        return Ok(false);
                    }
                    self.forget_brace(expected);
                    continue;
                }
                Op::Undelimited => self.undelimited_argument(name)?,
                Op::Delimited(count) => {
                    let (delimiter, rest) = program.split_at(count);
                    program = rest;
                    self.delimited_argument(name, delimiter)?
                }
                Op::Argument(_) | Op::Sign(_) => continue,
            };
            if !complete {
                return Ok(false);
            }
            ends[parameter] = (self.scratch.len() - base) as u32;
            parameter += 1;
        }
        Ok(true)
    }

    fn undelimited_argument(&mut self, name: Token) -> Run<bool> {
        let mut depth = 0;
        loop {
            let Some(token) = self.fetch()?.map(Token::plain) else {
                return Ok(false);
            };
            if self.ends_call(token) {
                return self.end_call(name, depth);
            }
            if token.is(Cat::BeginGroup) {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            } else if token.is(Cat::EndGroup) {
                if depth == 0 {
                    self.end_argument(name, token)?;
                    continue;
                }
                depth -= 1;
                if depth == 0 {
                    return Ok(true);
                }
            } else if depth == 0 && token == Token::SPACE {
                continue;
            }
            self.push_scratch(token)?;
            if depth == 0 {
                return Ok(true);
            }
        }
    }

    /// Reads tokens until the first `delimiter` that is outside each group.
    /// When the argument is one group, its braces go away.
    fn delimited_argument(&mut self, name: Token, delimiter: &[Word]) -> Run<bool> {
        let [before @ .., last] = delimiter else {
            return Ok(true);
        };
        let start = self.scratch.len();
        let mut depth = 0;
        let mut first_group = None;
        loop {
            let Some(token) = self.fetch()?.map(Token::plain) else {
                return Ok(false);
            };
            if depth == 0 && last.op() == Op::Token(token) {
                let argument = &self.scratch[start..];
                if let Some(tail) = argument.len().checked_sub(before.len()) {
                    let same = argument[tail..]
                        .iter()
                        .zip(before)
                        .rev()
                        .take_while(|(found, word)| word.op() == Op::Token(**found))
                        .count();
                    self.charge(same)?;
                    if same == before.len() {
                        self.forget_brace(token);
                        self.scratch.truncate(start + tail);
                        if tail >= 2 && first_group == Some(start + tail) {
                            self.scratch.pop();
                            self.scratch.remove(start);
                        }
                        return Ok(true);
                    }
                }
            }
            if self.ends_call(token) {
                return self.end_call(name, depth);
            }
            if token.is(Cat::BeginGroup) {
                depth += 1;
            } else if token.is(Cat::EndGroup) {
                if depth == 0 {
                    self.end_argument(name, token)?;
                    continue;
                }
                depth -= 1;
            }
            self.push_scratch(token)?;
            if depth == 0 && first_group.is_none() && self.scratch[start].is(Cat::BeginGroup) {
                first_group = Some(self.scratch.len());
            }
        }
    }

    fn ends_call(&self, token: Token) -> bool {
        token == self.par_token()
            && !matches!(self.scanning, Scanning::Matching(_, Paragraph::Allowed))
    }

    /// A left brace at the end of the parameters comes again at the end of the
    /// replacement text, so it does not count twice.
    fn forget_brace(&mut self, delimiter: Token) {
        if delimiter.is(Cat::BeginGroup) {
            self.align_state = self.align_state.wrapping_sub(1);
        }
    }

    /// Stops a call at a `\par`. The open braces of the argument are lost.
    fn end_call(&mut self, name: Token, open_braces: i32) -> Run<bool> {
        self.align_state = self.align_state.wrapping_sub(open_braces);
        if self.scanning != Scanning::Matching(name, Paragraph::Inserted) {
            self.report_token(Problem::ParagraphInArgument, Some(name))?;
            self.back(self.par_token())?;
        }
        Ok(false)
    }

    /// Reports a right brace that no left brace of the argument needs. TeX
    /// puts a `\par` before the brace, and the `\par` ends the call or the
    /// argument.
    fn end_argument(&mut self, name: Token, brace: Token) -> Run<()> {
        self.report_token(Problem::ArgumentBrace, Some(name))?;
        self.scanning = Scanning::Matching(name, Paragraph::Problem);
        self.back(brace)?;
        self.align_state = self.align_state.wrapping_add(1);
        self.back(self.par_token())
    }

    pub(crate) fn same_meaning(&mut self, left: Token, right: Token) -> Run<bool> {
        Ok(match (self.meaning(left), self.meaning(right)) {
            (Meaning::Macro(left), Meaning::Macro(right)) => {
                if !Rc::ptr_eq(&left, &right) && left.code.len() == right.code.len() {
                    self.charge(left.code.len())?;
                }
                Rc::ptr_eq(&left, &right) || left == right
            }
            (Meaning::Cmd(left), Meaning::Cmd(right)) => left == right,
            _ => false,
        })
    }
}
