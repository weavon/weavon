//! The commands that build lists. The TeXbook describes them in the chapters
//! 24 to 26.

use crate::engine::{Cmd, Engine, Run};
use crate::error::Problem;
use crate::list::{BoxUse, GroupKind, Mode, NO_DEPTH};
use crate::node::{GlueKind, KernKind, LeaderKind, Mark, Node, Whatsit};
use crate::pdf::Late;
use crate::primitives::{Command, IntParam, PdfMode, Primitive};
use crate::scaled::{Glue, Scaled};
use crate::token::{Shared, Token};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    Any,
    Horizontal,
    Vertical,
    Math,
}

impl Command {
    fn is_text_only(self) -> bool {
        use Command::*;
        matches!(self, VAlign | BeginL | EndL | BeginR | EndR)
    }

    fn needs(self) -> Needs {
        use Command::*;
        match self {
            QuitVMode | HSkip | HFil | HFill | HSs | HFilNeg | VRule | UnHBox | UnHCopy
            | VAlign | Char | ControlSpace | Accent | Hyphen | Discretionary | NoBoundary
            | BeginL | EndL | BeginR | EndR => Needs::Horizontal,
            VSkip | VFil | VFill | VSs | VFilNeg | HRule | UnVBox | UnVCopy | HAlign
            | PageDiscards | SplitDiscards => Needs::Vertical,
            VCenter | MSkip | MKern | MathChar | MathAccent | Radical | Delimiter | MathChoice
            | MathOrd | MathOp | MathBin | MathRel | MathOpen | MathClose | MathPunct
            | MathInner | Underline | Overline | Limits | NoLimits | DisplayLimits
            | DisplayStyle | TextStyle | ScriptStyle | ScriptScriptStyle | NonScript | Over
            | Atop | Above | OverWithDelims | AtopWithDelims | AboveWithDelims | Left | Middle
            | Right => Needs::Math,
            _ => Needs::Any,
        }
    }
}

impl Engine<'_> {
    fn accepts(&self, command: Command) -> bool {
        let mode = self.list.mode;
        match command {
            Command::MoveLeft | Command::MoveRight => mode.is_vertical(),
            Command::Raise | Command::Lower | Command::VAdjust | Command::ItalicCorrection => {
                !mode.is_vertical()
            }
            Command::HAlign => mode != Mode::Math,
            Command::HRule => mode != Mode::RestrictedHorizontal,
            Command::BeginL | Command::EndL | Command::BeginR | Command::EndR => {
                self.vars.int(IntParam::TeXXeTState) > 0
            }
            Command::SetLanguage => mode.is_horizontal(),
            Command::EqNo | Command::LEqNo => mode == Mode::DisplayMath,
            Command::NoAlign | Command::Omit => false,
            _ => true,
        }
    }

    pub(crate) fn run_command(&mut self, token: Token, command: Command) -> Run<()> {
        use Command::*;
        if self.switch_mode(token, command)? {
            return Ok(());
        }
        if !self.accepts(command) {
            return self.report_token(Problem::NotAllowed, Some(token));
        }
        match command {
            SetBox => self.run_assignment(token),
            Box | Copy | LastBox | VSplit | VTop | VBox | HBox => {
                self.begin_box(command, BoxUse::Append(Scaled::ZERO))
            }
            MoveLeft | MoveRight | Raise | Lower => {
                let size = Scaled(self.scan_dimen()?);
                let up = matches!(command, MoveLeft | Raise);
                self.scan_box(BoxUse::Append(if up { -size } else { size }))
            }
            ShipOut => self.scan_box(BoxUse::ShipOut),
            Leaders => self.scan_box(BoxUse::Leaders(LeaderKind::Aligned)),
            CLeaders => self.scan_box(BoxUse::Leaders(LeaderKind::Centered)),
            XLeaders => self.scan_box(BoxUse::Leaders(LeaderKind::Expanded)),
            UnHBox | UnHCopy | UnVBox | UnVCopy | PageDiscards | SplitDiscards => {
                self.unbox(command)
            }
            HSkip | HFil | HFill | HSs | HFilNeg | VSkip | VFil | VFill | VSs | VFilNeg => {
                let vertical = self.list.mode.is_vertical();
                let glue = self.scan_direct_glue(command, vertical)?;
                let glue = Node::Glue(glue.unwrap_or_default(), GlueKind::Normal);
                self.list.nodes.push(glue)
            }
            MSkip => {
                let glue = self.scan_glue(true)?;
                self.list.nodes.push(Node::Glue(glue, GlueKind::Mu))
            }
            NonScript => {
                let glue = Node::Glue(Glue::default(), GlueKind::NonScript);
                self.list.nodes.push(glue)
            }
            Kern => {
                let size = Scaled(self.scan_dimen()?);
                self.list.nodes.push(Node::Kern(size, KernKind::Explicit))
            }
            MKern => {
                let size = Scaled(self.scan_mu_dimen()?);
                self.list.nodes.push(Node::Kern(size, KernKind::Mu))
            }
            Penalty => {
                let penalty = self.scan_int()?;
                self.list.nodes.push(Node::Penalty(penalty))?;
                self.build_page_after_list()
            }
            UnPenalty | UnKern | UnSkip => self.remove_last(command),
            HRule | VRule => {
                let rule = self.scan_rule(command)?;
                self.list.nodes.push(Node::Rule(rule))?;
                self.list.prev_depth = NO_DEPTH;
                self.list.space_factor = 1000;
                Ok(())
            }
            Indent | NoIndent if self.list.mode.is_vertical() => {
                self.start_paragraph(None, command == Indent)
            }
            Indent => self.append_indent(),
            NoIndent => Ok(()),
            Insert | VAdjust => self.begin_insert(command),
            Mark | Marks => self.append_mark(command),
            Special | Write | OpenOut | CloseOut | SavePosition => {
                let whatsit = self.scan_whatsit(command)?;
                self.append_whatsit(whatsit)
            }
            SetLanguage => {
                let number = self.scan_int()?;
                let language = self.language_with(number);
                self.list.language = language;
                self.append_whatsit(Whatsit::Language(language))
            }
            Hyphenation => self.add_hyphenation(),
            Patterns => self.add_patterns(),
            Char | NoBoundary if self.list.mode.is_horizontal() => self.run_word(token),
            Char => {
                let ch = self.scan_char_code()?;
                self.append_text_character(ch)
            }
            NoBoundary | QuitVMode => Ok(()),
            ControlSpace => self.append_space(false),
            Accent if self.list.mode.is_math() => {
                self.report_token(Problem::NotAllowed, Some(token))?;
                self.append_math_accent()
            }
            Accent => self.append_accent(),
            ItalicCorrection => self.append_italic_correction(),
            Hyphen => self.append_hyphen(),
            Discretionary => self.begin_discretionary(),
            BeginL | EndL | BeginR | EndR => Ok(()),
            HAlign | VAlign => self.begin_alignment(token, command),
            Span | Cr | CrCr => self.report_misplaced_tab(token),
            NoAlign | Omit => Ok(()),
            _ => self.run_math_command(token, command),
        }
    }

    fn switch_mode(&mut self, token: Token, command: Command) -> Run<bool> {
        match command.needs() {
            Needs::Horizontal if self.list.mode.is_vertical() => {
                self.start_paragraph(Some(token), true)?;
            }
            Needs::Vertical => match self.list.mode {
                Mode::Horizontal => {
                    self.back(token)?;
                    self.push_pending(self.par_token())?;
                }
                Mode::RestrictedHorizontal if command != Command::HRule => {
                    self.close_other_group(token)?;
                }
                Mode::Math | Mode::DisplayMath if command != Command::HAlign => {
                    self.insert_math_shift(token)?;
                }
                _ => return Ok(false),
            },
            Needs::Math => return self.start_missing_formula(token),
            _ if self.list.mode.is_math() && command.is_text_only() => {
                self.insert_math_shift(token)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn append_mark(&mut self, command: Command) -> Run<()> {
        let class = match command {
            Command::Marks => self.scan_register()?,
            _ => 0,
        };
        let text = self.scan_text(true)?;
        let mark = self.hold(Mark { class, text })?;
        self.list.nodes.push(Node::Mark(mark))
    }

    pub(crate) fn scan_whatsit(&mut self, command: Command) -> Run<Whatsit> {
        Ok(match command {
            Command::Special => {
                let at_ship_out = self.keyword("shipout")?;
                let text = self.scan_text(!at_ship_out)?;
                Whatsit::Special(Late { at_ship_out, text })
            }
            Command::Write => {
                let stream = self.scan_int()?;
                Whatsit::Write(stream, self.scan_text(false)?)
            }
            Command::OpenOut => {
                let stream = self.scan_int()?;
                self.skip_equals()?;
                let name = self.scan_file_name()?;
                Whatsit::OpenOut(stream, Shared::new(name.as_bytes(), &self.meter)?)
            }
            Command::CloseOut => Whatsit::CloseOut(self.scan_int()?),
            _ => Whatsit::SavePosition,
        })
    }

    pub(crate) fn append_whatsit(&mut self, whatsit: Whatsit) -> Run<()> {
        let whatsit = self.hold(whatsit)?;
        self.list.nodes.push(Node::Whatsit(whatsit))
    }

    pub(crate) fn run_immediate(&mut self) -> Run<()> {
        let next = self.next_expanded()?;
        match next.map(|next| self.cmd(next)) {
            Some(Cmd::Primitive(Primitive::Command(
                command @ (Command::Write | Command::OpenOut | Command::CloseOut),
            ))) => {
                let whatsit = self.scan_whatsit(command)?;
                self.run_whatsit(&whatsit)
            }
            Some(Cmd::Primitive(Primitive::PdfMode(
                command @ (PdfMode::Object | PdfMode::Form | PdfMode::Image),
            ))) => match next {
                Some(token) => self.run_pdf_immediate(token, command),
                None => Ok(()),
            },
            _ => self.back_some(next),
        }
    }

    pub(crate) fn start_missing_formula(&mut self, token: Token) -> Run<bool> {
        if self.list.mode.is_math() {
            return Ok(false);
        }
        self.insert_math_shift(token)?;
        Ok(true)
    }

    pub(crate) fn innermost(&self) -> Option<GroupKind> {
        self.groups.last().map(|group| group.kind)
    }
}
