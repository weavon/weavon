use std::fmt::Write;

use crate::command::{Operand, Texts};
use crate::engine::{Cmd, Engine, Run, Scanning};
use crate::error::{Halt, Problem};
use crate::expand::Place;
use crate::list::{BoxUse, GroupKind, Mode};
use crate::primitives::{Action, CodeTable, Command, Expand, Primitive, ToksParam};
use crate::store::{BoxKind, Boxed, Scalars};
use crate::token::{Cat, Spelling, Token};

/// One command that the engine gives to its caller.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A character with its category.
    Char(char, Cat),
    /// The start of a group.
    Begin(GroupKind),
    /// The end of a group.
    End(GroupKind),
    /// The start of a paragraph. The value is `true` for a paragraph with an
    /// indent.
    ParagraphStart(bool),
    /// The end of a paragraph.
    ParagraphEnd,
    /// A command that builds a box, a list or a page.
    Command(Command, Operand),
}

impl Engine<'_> {
    /// Runs the input up to the next command that builds a box, a list or a
    /// page. Returns `None` at the end of the input, at `\end` and at `\dump`.
    /// The caller then completes the last page and calls [`Engine::finish`].
    ///
    /// # Errors
    ///
    /// Returns an error when the run reaches a limit. The engine cannot
    /// continue after an error.
    pub fn next_event(&mut self) -> Result<Option<Event>, Halt> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Ok(Some(event));
            }
            if self.ended {
                return Ok(None);
            }
            match self.next_expanded()? {
                Some(token) => self.execute(token)?,
                None => self.ended = true,
            }
        }
    }

    /// Runs the input to its end and returns the characters of the
    /// [`Event::Char`] events.
    ///
    /// # Errors
    ///
    /// Returns an error when the run reaches a limit.
    pub fn run_text(&mut self) -> Result<String, Halt> {
        let mut text = String::new();
        while let Some(event) = self.next_event()? {
            if let Event::Char(ch, _) = event {
                self.add_output(ch.len_utf8())?;
                text.push(ch);
            }
        }
        self.finish()?;
        Ok(text)
    }

    /// The current mode.
    pub fn mode(&self) -> Mode {
        self.list.mode
    }

    /// Reports the groups and the conditionals that are still open, and
    /// forgets the input after `\end`.
    ///
    /// # Errors
    ///
    /// Returns an error when the run reaches [`Limits::problems`].
    ///
    /// [`Limits::problems`]: crate::Limits::problems
    pub fn finish(&mut self) -> Result<(), Halt> {
        if !self.groups.is_empty() {
            self.report(Problem::IncompleteGroup, "")?;
        }
        if let Some(cond) = self.conds.last() {
            let name = cond.test.name();
            self.report(Problem::IncompleteConditional, name)?;
        }
        self.conds.clear();
        self.frames.clear();
        self.pending.clear();
        Ok(())
    }

    fn execute(&mut self, token: Token) -> Run<()> {
        let cmd = self.cmd(token);
        if let Some(box_use) = self.box_use
            && !Self::starts_box(cmd, box_use)
        {
            self.box_use = None;
            self.report_token(Problem::MissingBox, Some(token))?;
            self.back(token)?;
            return self.finish_box_use(box_use);
        }
        self.list.accent &= Self::can_follow_accent(cmd);
        match cmd {
            Cmd::Frozen => Ok(()),
            Cmd::Char(ch, cat) => self.run_character(token, ch, cat),
            Cmd::CharDef(ch) => self.add_character(token, ch, Cat::Other),
            Cmd::MathCharDef(code) => {
                if self.start_missing_formula(token)? {
                    return Ok(());
                }
                self.emit(Command::MathChar, Operand::Int(code))
            }
            Cmd::Primitive(Primitive::Action(action)) => self.run_action(token, action),
            Cmd::Primitive(Primitive::Command(command)) => self.run_command(token, command),
            _ if Self::starts_assignment(cmd) => self.run_assignment(token),
            _ => self.report_token(Problem::NotAllowed, Some(token)),
        }
    }

    pub(crate) fn start_paragraph(&mut self, token: Option<Token>, indent: bool) -> Run<()> {
        self.list = self.list.start(Mode::Horizontal);
        self.events.push_back(Event::ParagraphStart(indent));
        self.back_some(token)?;
        self.push_list(self.vars.toks(ToksParam::EveryPar))
    }

    fn end_paragraph(&mut self) -> Run<()> {
        if self.list.mode == Mode::Horizontal {
            self.list = self.list.start(self.list.innermost_vertical);
            self.list.add_box(0);
            self.events.push_back(Event::ParagraphEnd);
        }
        self.reset_paragraph()
    }

    pub(crate) fn start_missing_formula(&mut self, token: Token) -> Run<bool> {
        if self.list.is_math() {
            return Ok(false);
        }
        self.insert_math_shift(token)?;
        Ok(true)
    }

    pub(crate) fn insert_math_shift(&mut self, token: Token) -> Run<()> {
        self.report_token(Problem::MissingMathShift, Some(token))?;
        self.back(token)?;
        self.back(Token::char('$', Cat::MathShift))
    }

    fn add_character(&mut self, token: Token, ch: char, cat: Cat) -> Run<()> {
        if self.list.is_vertical() {
            return self.start_paragraph(Some(token), true);
        }
        if let Some(active) = self.active_in_math(ch as u32)? {
            return self.back(active);
        }
        self.record_character(ch as u32);
        self.events.push_back(Event::Char(ch, cat));
        Ok(())
    }

    pub(crate) fn record_character(&mut self, code: u32) {
        let code = self.vars.scalar(Scalars::SpaceFactorCode, code);
        self.list.add_character(code);
    }

    fn run_character(&mut self, token: Token, ch: char, cat: Cat) -> Run<()> {
        match cat {
            Cat::BeginGroup => {
                if self.list.is_math() {
                    self.begin_list(GroupKind::Math, Mode::Math)
                } else {
                    self.begin_group(GroupKind::Simple)
                }
            }
            Cat::EndGroup => match self.groups.last() {
                Some(group) if group.kind.has_braces() => self.end(),
                _ => self.report_token(Problem::ExtraGroupEnd, Some(token)),
            },
            Cat::MathShift => self.run_math_shift(token),
            Cat::Space => {
                if self.list.is_horizontal() {
                    self.events.push_back(Event::Char(ch, cat));
                }
                Ok(())
            }
            Cat::Superscript | Cat::Subscript => {
                if self.start_missing_formula(token)? {
                    return Ok(());
                }
                self.events.push_back(Event::Char(ch, cat));
                self.begin_field()
            }
            Cat::AlignmentTab | Cat::Parameter => {
                if self.list.in_alignment {
                    self.events.push_back(Event::Char(ch, cat));
                    return Ok(());
                }
                self.report_token(Problem::NotAllowed, Some(token))
            }
            _ => self.add_character(token, ch, cat),
        }
    }

    pub(crate) fn begin_list(&mut self, kind: GroupKind, mode: Mode) -> Run<()> {
        self.begin_group(kind)?;
        self.list = self.list.start(mode);
        self.list.in_alignment |= kind == GroupKind::Align;
        Ok(())
    }

    fn begin_group(&mut self, kind: GroupKind) -> Run<()> {
        self.enter_group(kind)?;
        self.events.push_back(Event::Begin(kind));
        Ok(())
    }

    pub(crate) fn end(&mut self) -> Run<()> {
        if self
            .groups
            .last()
            .is_some_and(|group| group.kind.has_own_list())
            && self.list.mode == Mode::Horizontal
        {
            self.end_paragraph()?;
        }
        let mode = self.list.mode;
        let Some(group) = self.leave_group()? else {
            return Ok(());
        };
        self.events.push_back(Event::End(group.kind));
        match group.box_use {
            BoxUse::Register { register, global } => {
                let kind = if group.kind == GroupKind::HBox {
                    BoxKind::Horizontal
                } else {
                    BoxKind::Vertical
                };
                self.vars.set_box(register, Boxed::new(kind), global)?;
            }
            BoxUse::Append if group.kind.adds_box() => self.list.add_box(0),
            _ => {}
        }
        if group.more_texts > 0 {
            return self.begin_text(Texts {
                kind: group.kind,
                mode,
                more: group.more_texts - 1,
            });
        }
        Ok(())
    }

    /// Ends the innermost group when it does not agree with `token`, as the
    /// error recovery of TeX does, so that the engine can read `token` again.
    pub(crate) fn close_other_group(&mut self, token: Token) -> Run<()> {
        match self.groups.last().map(|group| group.kind) {
            Some(GroupKind::MathShift) => self.insert_math_shift(token),
            Some(_) => {
                self.report_token(Problem::ExtraGroupEnd, Some(token))?;
                self.back(token)?;
                self.end()
            }
            None => self.report_token(Problem::ExtraGroupEnd, Some(token)),
        }
    }

    fn run_math_shift(&mut self, token: Token) -> Run<()> {
        if self.list.is_vertical() {
            return self.start_paragraph(Some(token), true);
        }
        if !self.list.is_math() {
            let mut mode = Mode::Math;
            let mut every = ToksParam::EveryMath;
            let next = self.fetch()?;
            match next {
                Some(next)
                    if self.list.mode == Mode::Horizontal
                        && matches!(self.cmd(next), Cmd::Char(_, Cat::MathShift)) =>
                {
                    mode = Mode::DisplayMath;
                    every = ToksParam::EveryDisplay;
                }
                Some(next) => self.back(next)?,
                None => {}
            }
            self.begin_list(GroupKind::MathShift, mode)?;
            return self.push_list(self.vars.toks(every));
        }
        let around = match self.groups.last() {
            Some(group) if group.kind == GroupKind::MathShift => group.outer_list,
            _ => return self.close_other_group(token),
        };
        // The formula of `\eqno` ends together with the display around it.
        let is_equation_number = around.mode == Mode::DisplayMath;
        if self.list.mode == Mode::DisplayMath || is_equation_number {
            // The formula is complete before the engine reads the second math
            // shift character, and a display is not in its paragraph.
            self.list = if is_equation_number {
                around
            } else {
                around.start(around.innermost_vertical)
            };
            let next = self.next_expanded()?;
            if !matches!(
                next.map(|next| self.cmd(next)),
                Some(Cmd::Char(_, Cat::MathShift))
            ) {
                self.report_token(Problem::MissingMathShift, next)?;
                self.back_some(next)?;
            }
            if is_equation_number {
                self.end()?;
            }
            self.end()?;
            return self.skip_space();
        }
        self.end()
    }

    fn run_action(&mut self, token: Token, action: Action) -> Run<()> {
        match action {
            Action::Relax => {}
            Action::BeginGroup => self.begin_group(GroupKind::SemiSimple)?,
            Action::EndGroup => {
                if self.groups.last().map(|group| group.kind) != Some(GroupKind::SemiSimple) {
                    return self.close_other_group(token);
                }
                self.end()?;
            }
            Action::EndCsName => self.report_token(Problem::NotAllowed, Some(token))?,
            Action::AfterAssignment => self.after_assignment = self.fetch()?.map(Token::plain),
            Action::AfterGroup => {
                let next = self.fetch()?.map(Token::plain);
                if let Some(next) = next
                    && !self.groups.is_empty()
                {
                    self.check_pending(self.after_group.len())?;
                    self.after_group.push(next);
                }
            }
            Action::IgnoreSpaces => {
                if let Some(next) = self.next_nonblank()? {
                    self.back(next)?;
                }
            }
            Action::Message | Action::ErrMessage => {
                let list = self.scan_text(true)?;
                if action == Action::ErrMessage {
                    return self.report_message(list.tokens());
                }
                let text = self.output_text(list.tokens())?;
                self.add_message(text)?;
            }
            Action::UpperCase => self.change_case(CodeTable::Upper)?,
            Action::LowerCase => self.change_case(CodeTable::Lower)?,
            Action::OpenIn => self.open_input()?,
            Action::CloseIn => {
                let stream = self.scan_int()?;
                self.read_streams.remove(&stream);
            }
            Action::Immediate => {
                let next = self.next_expanded()?;
                match next.map(|next| self.cmd(next)) {
                    Some(Cmd::Primitive(Primitive::Command(
                        command @ (Command::Write | Command::OpenOut | Command::CloseOut),
                    ))) => {
                        let operand = self.scan_command_operand(command)?;
                        self.run_deferred(command, operand)?;
                    }
                    _ => {
                        self.back_some(next)?;
                    }
                }
            }
            Action::Par => match self.list.mode {
                Mode::Math | Mode::DisplayMath => self.insert_math_shift(token)?,
                Mode::RestrictedHorizontal | Mode::Write => {}
                _ => self.end_paragraph()?,
            },
            Action::End | Action::Dump => match self.list.mode {
                Mode::Vertical | Mode::Write => self.ended = true,
                Mode::Horizontal => {
                    self.back(token)?;
                    self.back(Token::PAR)?;
                }
                Mode::Math | Mode::DisplayMath => self.insert_math_shift(token)?,
                Mode::RestrictedHorizontal => self.close_other_group(token)?,
                Mode::InternalVertical => self.report_token(Problem::NotAllowed, Some(token))?,
            },
            Action::Show => {
                let outer = std::mem::replace(&mut self.scanning, Scanning::Normal);
                let next = self.fetch()?;
                self.scanning = outer;
                let Some(next) = next else { return Ok(()) };
                let mut text = self.empty_output();
                self.write_paid(&mut text, |engine, out| {
                    out.write_str("> ")?;
                    if let Some(name) = next.as_name() {
                        engine.write_name(out, name)?;
                        out.write_char('=')?;
                    }
                    Ok(())
                })?;
                self.write_meaning(&mut text, next)?;
                self.write_paid(&mut text, |_, out| out.write_char('.'))?;
                self.add_message(text.into_string())?;
            }
            Action::ShowThe | Action::ShowTokens => {
                let base = self.scratch.len();
                let code = if action == Action::ShowThe {
                    Expand::The
                } else {
                    Expand::Unexpanded
                };
                self.copy_text(code, Place::Text)?;
                let list = self.take_scratch(base)?;
                let mut text = self.empty_output();
                self.write_paid(&mut text, |_, out| out.write_str("> "))?;
                self.write_tokens(&mut text, list.tokens())?;
                self.write_paid(&mut text, |_, out| out.write_char('.'))?;
                self.add_message(text.into_string())?;
            }
            Action::ShowBox => {
                self.scan_register()?;
            }
            Action::ShowLists | Action::ShowGroups | Action::ShowIfs => {}
        }
        Ok(())
    }

    /// Runs `\uppercase` or `\lowercase`. A character with the code zero does
    /// not change, and a character keeps its category.
    fn change_case(&mut self, table: CodeTable) -> Run<()> {
        let base = self.scratch.len();
        self.scan_text_to_scratch(false)?;
        for index in base..self.scratch.len() {
            let token = self.scratch[index];
            let active = match token.as_name() {
                Some(name) => match self.spelling(name) {
                    Spelling::Active(ch) => Some(*ch),
                    Spelling::Control(_) => continue,
                },
                None => None,
            };
            let Some((ch, cat)) = active.map(|ch| (ch, Cat::Active)).or(token.as_char()) else {
                continue;
            };
            let code = self.vars.scalar(Scalars::from(table), ch as u32) as u32;
            let Some(changed) = char::from_u32(code).filter(|changed| *changed != '\0') else {
                continue;
            };
            self.scratch[index] = if cat == Cat::Active {
                Token::name(self.names.active(changed)?)
            } else {
                Token::char(changed, cat)
            };
        }
        let list = self.take_scratch(base)?;
        self.push_list(list)
    }

    /// Returns `true` for the character of an `\accent` and for each command
    /// that can come before it.
    fn can_follow_accent(cmd: Cmd) -> bool {
        matches!(
            cmd,
            Cmd::Char(_, Cat::Letter | Cat::Other | Cat::Space)
                | Cmd::CharDef(_)
                | Cmd::Primitive(Primitive::Command(Command::Char))
        ) || cmd.is_relax()
            || Self::starts_assignment(cmd)
    }
}
