use crate::engine::{Cmd, Engine, Run};
use crate::error::Problem;
use crate::execute::Event;
use crate::list::{BoxUse, GroupKind, Mode};
use crate::primitives::{Command, IntParam, Primitive, ToksParam};
use crate::scaled::{Glue, Scaled};
use crate::store::{BoxKind, Boxed, Scalars};
use crate::token::{Cat, Token, TokenList};

pub(crate) const MAX_MATH_CHAR: i32 = 0x7fff;

const MAX_DELIMITER: i32 = 0x7ff_ffff;

/// The size that a box command asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoxSpec {
    /// The natural size.
    #[default]
    Natural,
    /// `to`: this size.
    To(Scaled),
    /// `spread`: the natural size and this size together.
    Spread(Scaled),
}

/// The operand of a [`Command`].
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Operand {
    /// The command has no operand, or its operand is the next event.
    #[default]
    None,
    /// A number, a character code, a register or a delimiter code.
    Int(i32),
    /// A dimension. `\mkern` has a dimension in math units.
    Dimen(Scaled),
    /// Glue. `\mskip` has glue in math units.
    Glue(Glue),
    /// The size of a box.
    Box(BoxSpec),
    /// The sizes of a rule. `None` is a size that the box around it gives.
    Rule {
        /// The width.
        width: Option<Scaled>,
        /// The height.
        height: Option<Scaled>,
        /// The depth.
        depth: Option<Scaled>,
    },
    /// The delimiter codes of a fraction, and the thickness of
    /// `\abovewithdelims`.
    Fraction(i32, i32, Option<Scaled>),
    /// The register and the height of `\vsplit`.
    Split(i32, Scaled),
    /// A text, with the mark class of `\marks` or the stream of `\write`.
    Text(i32, TokenList),
    /// The stream and the file name of `\openout`.
    File(i32, String),
}

/// The texts in braces after a command. `more` texts follow the first text.
pub(crate) struct Texts {
    pub(crate) kind: GroupKind,
    pub(crate) mode: Mode,
    pub(crate) more: u8,
}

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
            HSkip | HFil | HFill | HSs | HFilNeg | VRule | UnHBox | UnHCopy | VAlign | Char
            | ControlSpace | Accent | Hyphen | Discretionary | NoBoundary | BeginL | EndL
            | BeginR | EndR => Needs::Horizontal,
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

    fn has_field(self) -> bool {
        use Command::*;
        matches!(
            self,
            MathOrd
                | MathOp
                | MathBin
                | MathRel
                | MathOpen
                | MathClose
                | MathPunct
                | MathInner
                | Underline
                | Overline
                | MathAccent
                | Radical
        )
    }

    fn texts(self) -> Option<Texts> {
        use Command::*;
        use Mode::{InternalVertical, RestrictedHorizontal};
        let (kind, mode, more) = match self {
            HBox => (GroupKind::HBox, RestrictedHorizontal, 0),
            VBox => (GroupKind::VBox, InternalVertical, 0),
            VTop => (GroupKind::VTop, InternalVertical, 0),
            VCenter => (GroupKind::VCenter, InternalVertical, 0),
            Insert | VAdjust => (GroupKind::Insert, InternalVertical, 0),
            NoAlign => (GroupKind::NoAlign, InternalVertical, 0),
            HAlign => (GroupKind::Align, RestrictedHorizontal, 0),
            VAlign => (GroupKind::Align, InternalVertical, 0),
            Discretionary => (GroupKind::Discretionary, RestrictedHorizontal, 2),
            MathChoice => (GroupKind::MathChoice, Mode::Math, 3),
            _ => return None,
        };
        Some(Texts { kind, mode, more })
    }
}

impl Engine<'_> {
    pub(crate) fn emit(&mut self, command: Command, operand: Operand) -> Run<()> {
        self.events.push_back(Event::Command(command, operand));
        Ok(())
    }

    fn accepts(&self, command: Command) -> bool {
        match command {
            Command::MoveLeft | Command::MoveRight => self.list.is_vertical(),
            Command::Raise | Command::Lower | Command::VAdjust | Command::ItalicCorrection => {
                !self.list.is_vertical()
            }
            Command::HAlign => self.list.mode != Mode::Math,
            Command::HRule => self.list.mode != Mode::RestrictedHorizontal,
            Command::BeginL | Command::EndL | Command::BeginR | Command::EndR => {
                self.vars.int(IntParam::TeXXeTState) > 0
            }
            Command::SetLanguage => self.list.is_horizontal(),
            Command::EqNo | Command::LEqNo => self.list.mode == Mode::DisplayMath,
            Command::NoAlign | Command::Omit | Command::Span | Command::Cr | Command::CrCr => {
                self.list.in_alignment
            }
            _ => true,
        }
    }

    pub(crate) fn run_command(&mut self, token: Token, mut command: Command) -> Run<()> {
        if matches!(command, Command::HRule | Command::VRule)
            && self.box_use.take() == Some(BoxUse::Leaders)
        {
            let operand = self.scan_command_operand(command)?;
            return self.emit(command, operand);
        }
        if self.switch_mode(token, command)? {
            return Ok(());
        }
        if !self.accepts(command) {
            return self.report_token(Problem::NotAllowed, Some(token));
        }
        let innermost = self.groups.last().map(|group| group.kind);
        match command {
            Command::SetBox => return self.run_assignment(token),
            Command::Accent if self.list.is_math() => {
                self.report_token(Problem::NotAllowed, Some(token))?;
                command = Command::MathAccent;
            }
            Command::Indent | Command::NoIndent if self.list.is_vertical() => {
                return self.start_paragraph(None, command == Command::Indent);
            }
            Command::EqNo | Command::LEqNo | Command::HAlign
                if self.list.mode == Mode::DisplayMath
                    && innermost != Some(GroupKind::MathShift) =>
            {
                return self.close_other_group(token);
            }
            Command::Middle | Command::Right if innermost == Some(GroupKind::MathShift) => {
                self.scan_delimiter()?;
                return self.report_token(Problem::ExtraGroupEnd, Some(token));
            }
            Command::Middle | Command::Right if innermost != Some(GroupKind::MathLeft) => {
                return self.close_other_group(token);
            }
            _ => {}
        }
        let operand = self.scan_command_operand(command)?;
        let number = match operand {
            Operand::Int(number) | Operand::Split(number, _) => number as u32,
            _ => 0,
        };
        if command == Command::Char
            && let Some(active) = self.active_in_math(number)?
        {
            return self.back(active);
        }
        if matches!(command, Command::Middle | Command::Right) {
            self.end()?;
        }
        self.emit(command, operand)?;
        match command {
            Command::Box | Command::Copy | Command::VSplit | Command::UnHBox | Command::UnVBox => {
                self.use_register(command, number)
            }
            Command::LastBox => {
                if self.list.is_math() {
                    self.report_token(Problem::NotAllowed, Some(token))?;
                }
                match self.box_use.take() {
                    Some(box_use) => self.place_box(box_use, Boxed::new(BoxKind::Void)),
                    None => Ok(()),
                }
            }
            Command::Raise | Command::Lower | Command::MoveLeft | Command::MoveRight => {
                self.box_use = Some(BoxUse::Append);
                Ok(())
            }
            Command::ShipOut => {
                self.box_use = Some(BoxUse::ShipOut);
                Ok(())
            }
            Command::Leaders | Command::CLeaders | Command::XLeaders => {
                self.box_use = Some(BoxUse::Leaders);
                Ok(())
            }
            Command::Char => {
                self.record_character(number);
                Ok(())
            }
            Command::Accent => {
                self.list.add_accent();
                Ok(())
            }
            Command::HRule | Command::VRule => {
                self.list.add_rule();
                Ok(())
            }
            Command::EqNo | Command::LEqNo => {
                self.begin_list(GroupKind::MathShift, Mode::Math)?;
                self.push_list(self.vars.toks(ToksParam::EveryMath))
            }
            Command::Left | Command::Middle => self.begin_list(GroupKind::MathLeft, Mode::Math),
            _ if command.has_field() => self.begin_field(),
            _ => match command.texts() {
                Some(texts) => self.begin_text(texts),
                None => Ok(()),
            },
        }
    }

    fn switch_mode(&mut self, token: Token, command: Command) -> Run<bool> {
        match command.needs() {
            Needs::Horizontal if self.list.is_vertical() => {
                self.start_paragraph(Some(token), true)?;
            }
            Needs::Vertical => match self.list.mode {
                Mode::Horizontal => {
                    self.back(token)?;
                    self.back(Token::PAR)?;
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
            _ if self.list.is_math() && command.is_text_only() => {
                self.insert_math_shift(token)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(crate) fn begin_text(&mut self, texts: Texts) -> Run<()> {
        let Texts { kind, mode, more } = texts;
        self.scan_left_brace()?;
        self.begin_list(kind, mode)?;
        let box_use = self.box_use.take().unwrap_or(BoxUse::Append);
        if let Some(group) = self.groups.last_mut() {
            group.box_use = box_use;
            group.more_texts = more;
        }
        let every = match kind {
            GroupKind::HBox => ToksParam::EveryHBox,
            GroupKind::VBox | GroupKind::VTop | GroupKind::VCenter => ToksParam::EveryVBox,
            _ => return Ok(()),
        };
        self.push_list(self.vars.toks(every))?;
        self.finish_box_use(box_use)
    }

    pub(crate) fn begin_field(&mut self) -> Run<()> {
        loop {
            let token = self.next_after_filler()?;
            let cmd = token.map(|token| self.cmd(token));
            self.back_some(token)?;
            let ch = match cmd {
                Some(Cmd::Char(ch, Cat::Letter | Cat::Other) | Cmd::CharDef(ch)) => ch,
                Some(
                    Cmd::MathCharDef(_)
                    | Cmd::Primitive(Primitive::Command(
                        Command::Char | Command::MathChar | Command::Delimiter,
                    )),
                ) => return Ok(()),
                _ => {
                    return self.begin_text(Texts {
                        kind: GroupKind::Math,
                        mode: Mode::Math,
                        more: 0,
                    });
                }
            };
            let Some(active) = self.active_in_math(ch as u32)? else {
                return Ok(());
            };
            self.fetch()?;
            self.back(active)?;
        }
    }

    /// Returns the active character that replaces a character in a formula.
    /// The `\mathcode` of such a character is 32768.
    pub(crate) fn active_in_math(&mut self, code: u32) -> Run<Option<Token>> {
        const ACTIVE: i32 = 0x8000;
        if !self.list.is_math() || self.vars.scalar(Scalars::MathCode, code) != ACTIVE {
            return Ok(None);
        }
        Ok(match char::from_u32(code) {
            Some(ch) => Some(Token::name(self.names.active(ch)?)),
            None => None,
        })
    }

    fn scan_delimiter(&mut self) -> Run<i32> {
        let token = self.next_after_filler()?;
        let code = match token.map(|token| self.cmd(token)) {
            Some(Cmd::Char(ch, Cat::Letter | Cat::Other)) => {
                self.vars.scalar(Scalars::DelimiterCode, ch as u32)
            }
            Some(Cmd::Primitive(Primitive::Command(Command::Delimiter))) => {
                return self.scan_code(MAX_DELIMITER);
            }
            _ => -1,
        };
        if code < 0 {
            self.report_token(Problem::MissingDelimiter, token)?;
            self.back_some(token)?;
            return Ok(0);
        }
        Ok(code)
    }

    fn scan_code(&mut self, max: i32) -> Run<i32> {
        Ok(self.scan_range(max, Problem::BadCode)? as i32)
    }

    pub(crate) fn scan_command_operand(&mut self, command: Command) -> Run<Operand> {
        use Command::*;
        Ok(match command {
            Penalty | SetLanguage | CloseOut => Operand::Int(self.scan_int()?),
            Char | Accent => Operand::Int(self.scan_char_code()? as i32),
            MathChar | MathAccent => Operand::Int(self.scan_code(MAX_MATH_CHAR)?),
            Radical | Delimiter => Operand::Int(self.scan_code(MAX_DELIMITER)?),
            Left | Middle | Right => Operand::Int(self.scan_delimiter()?),
            OverWithDelims | AtopWithDelims => {
                Operand::Fraction(self.scan_delimiter()?, self.scan_delimiter()?, None)
            }
            AboveWithDelims => {
                let (left, right) = (self.scan_delimiter()?, self.scan_delimiter()?);
                Operand::Fraction(left, right, Some(Scaled(self.scan_dimen()?)))
            }
            Box | Copy | UnHBox | UnHCopy | UnVBox | UnVCopy | Insert => {
                Operand::Int(self.scan_register()? as i32)
            }
            VSplit => {
                let register = self.scan_register()? as i32;
                if !self.keyword("to")? {
                    self.report(Problem::MissingTo, "")?;
                }
                Operand::Split(register, Scaled(self.scan_dimen()?))
            }
            Kern | Raise | Lower | MoveLeft | MoveRight | Above => {
                Operand::Dimen(Scaled(self.scan_dimen()?))
            }
            MKern => Operand::Dimen(Scaled(self.scan_mu_dimen()?)),
            HSkip | VSkip => Operand::Glue(self.scan_glue(false)?),
            MSkip => Operand::Glue(self.scan_glue(true)?),
            HBox | VBox | VTop | VCenter | HAlign | VAlign => {
                Operand::Box(if self.keyword("to")? {
                    BoxSpec::To(Scaled(self.scan_dimen()?))
                } else if self.keyword("spread")? {
                    BoxSpec::Spread(Scaled(self.scan_dimen()?))
                } else {
                    BoxSpec::Natural
                })
            }
            HRule | VRule => self.scan_rule(command)?,
            Mark | Special | Hyphenation | Patterns => Operand::Text(0, self.scan_text(true)?),
            Marks => {
                let class = self.scan_register()? as i32;
                Operand::Text(class, self.scan_text(true)?)
            }
            Write => {
                let stream = self.scan_int()?;
                Operand::Text(stream, self.scan_text(false)?)
            }
            OpenOut => {
                let stream = self.scan_int()?;
                self.skip_equals()?;
                Operand::File(stream, self.scan_file_name()?)
            }
            _ => Operand::None,
        })
    }

    fn scan_rule(&mut self, command: Command) -> Run<Operand> {
        // The TeXbook, chapter 21: a rule is 0.4 points thick by default.
        const THICKNESS: Option<Scaled> = Some(Scaled(26_214));
        let (mut width, mut height, mut depth) = match command {
            Command::VRule => (THICKNESS, None, None),
            _ => (None, THICKNESS, Some(Scaled(0))),
        };
        loop {
            let size = if self.keyword("width")? {
                &mut width
            } else if self.keyword("height")? {
                &mut height
            } else if self.keyword("depth")? {
                &mut depth
            } else {
                return Ok(Operand::Rule {
                    width,
                    height,
                    depth,
                });
            };
            *size = Some(Scaled(self.scan_dimen()?));
        }
    }

    pub(crate) fn starts_box(cmd: Cmd, box_use: BoxUse) -> bool {
        use Command::*;
        match cmd {
            Cmd::Primitive(Primitive::Command(command)) => match command {
                Box | Copy | LastBox | VSplit | VTop | VBox | HBox => true,
                HRule | VRule => box_use == BoxUse::Leaders,
                _ => false,
            },
            Cmd::Char(_, Cat::Space) => true,
            _ => cmd.is_relax(),
        }
    }

    pub(crate) fn start_set_box(&mut self, global: bool) -> Run<()> {
        let register = self.scan_register()?;
        self.skip_equals()?;
        self.box_use = Some(BoxUse::Register { register, global });
        self.emit(Command::SetBox, Operand::Int(register as i32))
    }

    /// Reads the token of `\afterassignment` when the box started, or when it is
    /// missing.
    pub(crate) fn finish_box_use(&mut self, box_use: BoxUse) -> Run<()> {
        match self.after_assignment {
            Some(token) if matches!(box_use, BoxUse::Register { .. }) => {
                self.after_assignment = None;
                self.back(token)
            }
            _ => Ok(()),
        }
    }

    fn use_register(&mut self, command: Command, register: u32) -> Run<()> {
        let boxed = self.vars.boxed(register);
        if !matches!(command, Command::Copy | Command::VSplit) {
            self.vars.empty_box(register)?;
        }
        match self.box_use.take() {
            Some(box_use) => self.place_box(box_use, boxed),
            None if matches!(command, Command::Box | Command::Copy) => {
                self.place_box(BoxUse::Append, boxed)
            }
            None => Ok(()),
        }
    }

    fn place_box(&mut self, box_use: BoxUse, boxed: Boxed) -> Run<()> {
        self.finish_box_use(box_use)?;
        match box_use {
            BoxUse::Register { register, global } => {
                return self.vars.set_box(register, boxed, global);
            }
            BoxUse::Append if boxed.kind != BoxKind::Void => self.list.add_box(boxed.depth),
            _ => {}
        }
        Ok(())
    }
}
