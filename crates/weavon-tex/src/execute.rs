use std::fmt::Write;

use crate::engine::{Cmd, Engine, Run, Scanning};
use crate::error::{Halt, Problem};
use crate::expand::Place;
use crate::list::{GroupData, GroupKind, Mode, Part};
use crate::node::{Atom, Noad};
use crate::pdf::Random;
use crate::primitives::{Action, CodeTable, Expand, IntParam, Primitive};
use crate::ship::Page;
use crate::store::Scalars;
use crate::token::{Cat, Name, Spelling, Token};

impl Engine<'_> {
    /// Runs the input up to the next `\shipout`, and returns the page.
    /// Returns `None` after the last page. The end of the input acts as
    /// `\end`. Call [`Engine::finish`] after the last page.
    ///
    /// # Errors
    ///
    /// Returns an error when the run reaches a limit. The engine cannot
    /// continue after an error.
    pub fn next_page(&mut self) -> Result<Option<Page>, Halt> {
        loop {
            if let Some(page) = self.shipped.pop_front() {
                return Ok(Some(page));
            }
            if self.ended {
                return Ok(None);
            }
            let next = match self.next_expanded.take() {
                None => self.next_expanded()?,
                again => again,
            };
            match (next, self.list.mode) {
                (Some(token), _) => self.execute(token)?,
                (None, Mode::Vertical) => self.run_end(None)?,
                (None, Mode::Horizontal) => self.end_paragraph()?,
                (None, _) => self.ended = true,
            }
        }
    }

    /// Runs the input to its end and returns the characters that the program
    /// adds to paragraphs, boxes and formulas. The pages are lost.
    ///
    /// # Errors
    ///
    /// Returns an error when the run reaches a limit.
    pub fn run_text(&mut self) -> Result<String, Halt> {
        self.transcript = Some(String::new());
        while self.next_page()?.is_some() {}
        self.finish()?;
        Ok(self.transcript.take().unwrap_or_default())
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
        self.next_expanded = None;
        Ok(())
    }

    fn execute(&mut self, token: Token) -> Run<()> {
        match self.cmd(token) {
            Cmd::Frozen => Ok(()),
            Cmd::Char(_, cat) => self.run_character(token, cat),
            Cmd::CharDef(_) => self.add_character(token),
            Cmd::MathCharDef(code) => {
                if self.start_missing_formula(token)? {
                    return Ok(());
                }
                self.append_math_char(code)
            }
            Cmd::EndCell if self.list.mode.is_math() => self.insert_math_shift(token),
            Cmd::EndCell => self.end_cell(token),
            Cmd::Primitive(Primitive::Action(action)) => self.run_action(token, action),
            Cmd::Primitive(Primitive::Command(command)) => self.run_command(token, command),
            Cmd::Primitive(Primitive::PdfMode(command)) => self.run_pdf_command(token, command),
            cmd if Self::starts_assignment(cmd) => self.run_assignment(token),
            _ => self.report_token(Problem::NotAllowed, Some(token)),
        }
    }

    pub(crate) fn insert_math_shift(&mut self, token: Token) -> Run<()> {
        self.report_token(Problem::MissingMathShift, Some(token))?;
        self.back(token)?;
        self.back(Token::char('$', Cat::MathShift))
    }

    fn add_character(&mut self, token: Token) -> Run<()> {
        if self.list.mode.is_vertical() {
            return self.start_paragraph(Some(token), true);
        }
        match self.cmd(token) {
            Cmd::Char(ch, _) | Cmd::CharDef(ch) if self.list.mode.is_math() => {
                self.append_text_character(ch)
            }
            _ => self.run_word(token),
        }
    }

    fn run_character(&mut self, token: Token, cat: Cat) -> Run<()> {
        match cat {
            Cat::BeginGroup if self.list.mode.is_math() => {
                self.append_noad(Noad::new(Atom::Ord))?;
                let data = GroupData::Part(Part::Nucleus);
                self.push_formula(Mode::Math, GroupKind::Math, data)
            }
            Cat::BeginGroup => self.enter_group(GroupKind::Simple, GroupData::None),
            Cat::EndGroup => self.end_braces(token),
            Cat::MathShift => self.run_math_shift(token),
            Cat::Space if self.list.mode.is_horizontal() => self.append_space(true),
            Cat::Space => Ok(()),
            Cat::Superscript | Cat::Subscript => {
                if self.start_missing_formula(token)? {
                    return Ok(());
                }
                self.append_script(match cat {
                    Cat::Superscript => Part::Superscript,
                    _ => Part::Subscript,
                })
            }
            Cat::AlignmentTab => self.report_misplaced_tab(token),
            Cat::Parameter => self.report_token(Problem::NotAllowed, Some(token)),
            _ => self.add_character(token),
        }
    }

    fn end_braces(&mut self, token: Token) -> Run<()> {
        let Some(kind) = self.innermost() else {
            return self.report_token(Problem::ExtraGroupEnd, Some(token));
        };
        match kind {
            GroupKind::Simple => self.leave_group().map(drop),
            GroupKind::SemiSimple | GroupKind::MathShift | GroupKind::MathLeft => {
                self.align_state = self.align_state.wrapping_add(1);
                self.report_token(Problem::ExtraGroupEnd, Some(token))
            }
            GroupKind::HBox | GroupKind::AdjustedHBox => self.finish_box_group(kind),
            GroupKind::VBox
            | GroupKind::VTop
            | GroupKind::VCenter
            | GroupKind::Insert
            | GroupKind::NoAlign
            | GroupKind::Output
                if !self.ends_last_paragraph(kind, token)? =>
            {
                Ok(())
            }
            GroupKind::VBox | GroupKind::VTop => self.finish_box_group(kind),
            GroupKind::Insert => self.finish_insert_group(),
            GroupKind::VCenter => self.finish_vcenter_group(),
            GroupKind::NoAlign => {
                self.leave_group()?;
                self.start_row_or_end()
            }
            GroupKind::Align => {
                self.report_token(Problem::MissingRowEnd, Some(token))?;
                self.back(token)?;
                self.push_pending(Token::name(Name::FROZEN_CR))
            }
            GroupKind::Output => self.finish_output_group(),
            GroupKind::Discretionary => self.finish_discretionary_group(),
            GroupKind::Math => self.finish_math_group(),
            GroupKind::MathChoice => self.finish_choice_group(),
        }
    }

    /// Ends the paragraph that is open at the end of a group. With
    /// `\partokencontext`, the token of `\partokenname` has to end the paragraph.
    /// This function then puts that token before `token` and returns `false`.
    pub(crate) fn ends_last_paragraph(&mut self, kind: GroupKind, token: Token) -> Run<bool> {
        let least = match kind {
            GroupKind::VBox | GroupKind::VTop | GroupKind::VCenter => 1,
            _ => 2,
        };
        let context = self.vars.int(IntParam::ParTokenContext);
        if self.list.mode == Mode::Horizontal && context >= least {
            self.back(token)?;
            self.push_pending(self.par_token())?;
            return Ok(false);
        }
        self.end_paragraph()?;
        Ok(true)
    }

    /// Ends the innermost group when it does not agree with `token`, as the
    /// error recovery of TeX does, so that the engine can read `token` again.
    pub(crate) fn close_other_group(&mut self, token: Token) -> Run<()> {
        let end: &[Token] = match self.innermost() {
            None => return self.report_token(Problem::ExtraGroupEnd, Some(token)),
            Some(GroupKind::MathShift) => return self.insert_math_shift(token),
            Some(GroupKind::SemiSimple) => &[Token::name(Name::FROZEN_END_GROUP)],
            Some(GroupKind::MathLeft) => &[Token::other('.'), Token::name(Name::FROZEN_RIGHT)],
            Some(_) => &[Token::RIGHT_BRACE],
        };
        self.report_token(Problem::ExtraGroupEnd, Some(token))?;
        self.back(token)?;
        end.iter().try_for_each(|token| self.push_pending(*token))
    }

    fn run_action(&mut self, token: Token, action: Action) -> Run<()> {
        match action {
            Action::Relax => {}
            Action::BeginGroup => self.enter_group(GroupKind::SemiSimple, GroupData::None)?,
            Action::EndGroup => {
                if self.innermost() != Some(GroupKind::SemiSimple) {
                    return self.close_other_group(token);
                }
                self.leave_group()?;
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
            Action::Immediate => self.run_immediate()?,
            Action::SetRandomSeed => self.pdf.random = Random::new(self.scan_int()?),
            Action::ResetTimer => {}
            Action::ParTokenName => {
                if let Some(name) = self.fetch()?.and_then(Token::as_name)
                    && !self.names.is_hidden(name)
                {
                    self.names.par = name;
                }
            }
            Action::Par => match self.list.mode {
                Mode::Math | Mode::DisplayMath => self.insert_math_shift(token)?,
                Mode::Vertical | Mode::InternalVertical => {
                    self.reset_paragraph()?;
                    self.build_page_after_list()?;
                }
                // The text of an entry has more right braces than left ones.
                _ if self.align_state < 0 => self.close_other_group(token)?,
                _ => {
                    self.end_paragraph()?;
                    self.build_page_after_list()?;
                }
            },
            Action::End | Action::Dump => match self.list.mode {
                Mode::Vertical => self.run_end(Some(token))?,
                Mode::Horizontal => {
                    self.back(token)?;
                    self.push_pending(self.par_token())?;
                }
                Mode::Math | Mode::DisplayMath => self.insert_math_shift(token)?,
                Mode::RestrictedHorizontal => self.close_other_group(token)?,
                Mode::InternalVertical | Mode::Write => {
                    self.report_token(Problem::NotAllowed, Some(token))?;
                }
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
                let register = self.scan_register()?;
                self.show_box(register)?;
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
                    Spelling::Control(_) | Spelling::Hidden(_) => continue,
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
}
