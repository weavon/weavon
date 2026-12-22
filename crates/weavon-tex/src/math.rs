//! The commands that build formulas. The TeXbook describes them in chapter 26.

use crate::engine::{Cmd, Engine, Run};
use crate::error::Problem;
use crate::list::{GroupData, GroupKind, Mode, Part};
use crate::node::{
    Atom, Delimiter, Field, Fraction, List, MathChar, Noad, Node, OpLimits, Style, StyleSize,
};
use crate::primitives::{Command, IntParam, Primitive, ToksParam};
use crate::scaled::Scaled;
use crate::store::{Scalars, Value};
use crate::token::{Cat, Token};

/// The largest code of `\mathchar`. A character with the next `\mathcode` acts
/// as an active character.
pub(crate) const MAX_MATH_CHAR: i32 = 0x7fff;
const MAX_DELIMITER: i32 = 0x7ff_ffff;

/// The first math code whose family `\fam` can change.
const VARIABLE_FAMILY: i32 = 0x7000;

impl Engine<'_> {
    pub(crate) fn append_noad(&mut self, noad: Noad) -> Run<()> {
        let noad = self.hold(noad)?;
        self.list.nodes.push(Node::Noad(noad))
    }

    /// The family of a character, which `\fam` changes in the class 7.
    fn math_char(&self, code: i32) -> MathChar {
        let family = self.vars.int(IntParam::Fam);
        let family = match family {
            0..=15 if code >= VARIABLE_FAMILY => family,
            _ => code >> 8 & 15,
        };
        MathChar {
            family: family as u8,
            code: code as u8,
        }
    }

    pub(crate) fn append_math_char(&mut self, code: i32) -> Run<()> {
        let atom = match code >> 12 {
            1 => Atom::Op(OpLimits::Display),
            2 => Atom::Bin,
            3 => Atom::Rel,
            4 => Atom::Open,
            5 => Atom::Close,
            6 => Atom::Punct,
            _ => Atom::Ord,
        };
        let mut noad = Noad::new(atom);
        noad.nucleus = Field::Char(self.math_char(code));
        self.append_noad(noad)
    }

    /// Finds the math code of a character. Returns `None` when the character
    /// acts as an active character, which then comes next in the input.
    fn math_code_of(&mut self, ch: char) -> Run<Option<i32>> {
        let code = self.vars.scalar(Scalars::MathCode, ch as u32);
        if code <= MAX_MATH_CHAR {
            return Ok(Some(code));
        }
        let name = self.names.active(ch)?;
        self.back(Token::name(name))?;
        Ok(None)
    }

    /// Adds a character of the input to a formula.
    pub(crate) fn append_text_character(&mut self, ch: char) -> Run<()> {
        if let Some(code) = self.math_code_of(ch)? {
            self.record_text(ch)?;
            self.append_math_char(code)?;
        }
        Ok(())
    }

    /// Starts a list of a formula in a new group.
    pub(crate) fn push_formula(&mut self, mode: Mode, kind: GroupKind, data: GroupData) -> Run<()> {
        self.push_level(mode)?;
        self.enter_group(kind, data)
    }

    /// Reads the nucleus or a script of the last atom of the formula. A part
    /// in braces starts a group, and the end of the group completes the atom.
    pub(crate) fn scan_field(&mut self, part: Part) -> Run<()> {
        let code = loop {
            let next = self.next_after_filler()?;
            let ch = match next.map(|next| self.cmd(next)) {
                Some(Cmd::Char(ch, Cat::Letter | Cat::Other) | Cmd::CharDef(ch)) => ch,
                Some(Cmd::Primitive(Primitive::Command(Command::Char))) => self.scan_char_code()?,
                Some(Cmd::Primitive(Primitive::Command(Command::MathChar))) => {
                    break self.scan_range(MAX_MATH_CHAR, Problem::BadCode)? as i32;
                }
                Some(Cmd::MathCharDef(code)) => break code,
                Some(Cmd::Primitive(Primitive::Command(Command::Delimiter))) => {
                    break self.scan_range(MAX_DELIMITER, Problem::BadCode)? as i32 >> 12;
                }
                _ => {
                    self.back_some(next)?;
                    self.scan_left_brace()?;
                    return self.push_formula(Mode::Math, GroupKind::Math, GroupData::Part(part));
                }
            };
            if let Some(code) = self.math_code_of(ch)? {
                self.record_text(ch)?;
                break code;
            }
        };
        let field = Field::Char(self.math_char(code));
        self.list.edit_noad(|noad| *noad.part_mut(part) = field)
    }

    fn append_atom(&mut self, atom: Atom) -> Run<()> {
        self.append_noad(Noad::new(atom))?;
        self.scan_field(Part::Nucleus)
    }

    /// Runs a superscript or a subscript character.
    pub(crate) fn append_script(&mut self, part: Part) -> Run<()> {
        let is_free = match self.list.nodes.last() {
            Some(Node::Noad(noad)) => match noad.atom {
                Atom::Left(_) | Atom::Middle(_) | Atom::Right(_) => None,
                _ if part == Part::Superscript => Some(noad.sup.is_empty()),
                _ => Some(noad.sub.is_empty()),
            },
            _ => None,
        };
        if is_free != Some(true) {
            self.append_noad(Noad::new(Atom::Ord))?;
        }
        if is_free == Some(false) {
            self.report(
                match part {
                    Part::Superscript => Problem::DoubleSuperscript,
                    _ => Problem::DoubleSubscript,
                },
                "",
            )?;
        }
        self.scan_field(part)
    }

    /// Reads a delimiter code. `numbers_only` is `true` for the command
    /// `\radical`, whose operand is a number.
    fn scan_delimiter(&mut self, numbers_only: bool) -> Run<Delimiter> {
        let mut code = -1;
        if numbers_only {
            code = self.scan_range(MAX_DELIMITER, Problem::BadCode)? as i32;
        } else {
            let next = self.next_after_filler()?;
            match next.map(|next| self.cmd(next)) {
                Some(Cmd::Char(ch, Cat::Letter | Cat::Other)) => {
                    code = self.vars.scalar(Scalars::DelimiterCode, ch as u32);
                }
                Some(Cmd::Primitive(Primitive::Command(Command::Delimiter))) => {
                    code = self.scan_range(MAX_DELIMITER, Problem::BadCode)? as i32;
                }
                _ => {}
            }
            if code < 0 {
                self.report_token(Problem::MissingDelimiter, next)?;
                self.back_some(next)?;
            }
        }
        Ok(Delimiter::from_code(code.max(0)))
    }

    /// Runs `\mathaccent`, and `\accent` in a formula.
    pub(crate) fn append_math_accent(&mut self) -> Run<()> {
        let code = self.scan_range(MAX_MATH_CHAR, Problem::BadCode)? as i32;
        let accent = self.math_char(code);
        self.append_atom(Atom::Accent(accent))
    }

    pub(crate) fn run_math_command(&mut self, token: Token, command: Command) -> Run<()> {
        use Command::*;
        match command {
            MathChar => {
                let code = self.scan_range(MAX_MATH_CHAR, Problem::BadCode)?;
                self.append_math_char(code as i32)
            }
            Delimiter => {
                let code = self.scan_range(MAX_DELIMITER, Problem::BadCode)?;
                self.append_math_char(code as i32 >> 12)
            }
            MathAccent => self.append_math_accent(),
            Radical => {
                let delimiter = self.scan_delimiter(true)?;
                self.append_atom(Atom::Radical(delimiter))
            }
            MathOrd => self.append_atom(Atom::Ord),
            MathOp => self.append_atom(Atom::Op(OpLimits::Display)),
            MathBin => self.append_atom(Atom::Bin),
            MathRel => self.append_atom(Atom::Rel),
            MathOpen => self.append_atom(Atom::Open),
            MathClose => self.append_atom(Atom::Close),
            MathPunct => self.append_atom(Atom::Punct),
            MathInner => self.append_atom(Atom::Inner),
            Underline => self.append_atom(Atom::Under),
            Overline => self.append_atom(Atom::Over),
            Limits | NoLimits | DisplayLimits => self.set_limits(command),
            DisplayStyle | TextStyle | ScriptStyle | ScriptScriptStyle => {
                let size = match command {
                    DisplayStyle => StyleSize::Display,
                    TextStyle => StyleSize::Text,
                    ScriptStyle => StyleSize::Script,
                    _ => StyleSize::ScriptScript,
                };
                self.list.nodes.push(Node::Style(Style::new(size)))
            }
            MathChoice => self.begin_choice(Vec::new()),
            VCenter => {
                let spec = self.scan_box_spec()?;
                self.enter_group(GroupKind::VCenter, GroupData::Spec(spec))?;
                self.scan_left_brace()?;
                self.reset_paragraph()?;
                self.push_level(Mode::InternalVertical)?;
                self.push_list(self.vars.toks(ToksParam::EveryVBox))
            }
            Over | Atop | Above | OverWithDelims | AtopWithDelims | AboveWithDelims => {
                self.start_fraction(command)
            }
            Left | Middle | Right => self.run_fence(token, command),
            EqNo | LEqNo => {
                if self.innermost() != Some(GroupKind::MathShift) {
                    return self.close_other_group(token);
                }
                self.begin_formula(Mode::Math, GroupData::EquationNumber(command == LEqNo))?;
                self.push_list(self.vars.toks(ToksParam::EveryMath))
            }
            _ => self.report_token(Problem::NotAllowed, Some(token)),
        }
    }

    /// Starts the group of a formula between math shift characters, or of an
    /// equation number.
    pub(crate) fn begin_formula(&mut self, mode: Mode, data: GroupData) -> Run<()> {
        self.push_formula(mode, GroupKind::MathShift, data)?;
        self.vars.set(IntParam::Fam.into(), Value::Int(-1), false)
    }

    fn set_limits(&mut self, command: Command) -> Run<()> {
        let is_operator = matches!(
            self.list.nodes.last(),
            Some(Node::Noad(noad)) if matches!(noad.atom, Atom::Op(_))
        );
        if !is_operator {
            return self.report(Problem::MisplacedLimits, "");
        }
        let limits = match command {
            Command::Limits => OpLimits::Always,
            Command::NoLimits => OpLimits::Never,
            _ => OpLimits::Display,
        };
        self.list.edit_noad(|noad| noad.atom = Atom::Op(limits))
    }

    fn start_fraction(&mut self, command: Command) -> Run<()> {
        use Command::*;
        let has_delimiters = matches!(command, OverWithDelims | AtopWithDelims | AboveWithDelims);
        let [left, right] = match has_delimiters {
            true => [self.scan_delimiter(false)?, self.scan_delimiter(false)?],
            false => Default::default(),
        };
        let thickness = match command {
            Above | AboveWithDelims => Some(Scaled(self.scan_dimen()?)),
            Atop | AtopWithDelims => Some(Scaled::ZERO),
            _ => None,
        };
        if self.list.fraction.is_some() {
            return self.report(Problem::AmbiguousFraction, "");
        }
        let numerator = self.take_formula_end()?;
        self.list.fraction = Some(Fraction {
            thickness,
            left,
            right,
            numerator,
            denominator: List::default(),
        });
        Ok(())
    }

    /// Takes the nodes after the last `\left` or `\middle`.
    fn take_formula_end(&mut self) -> Run<List> {
        let start = self.list.formula_start;
        if start == 0 {
            let new = self.nodes();
            let nodes = std::mem::replace(&mut self.list.nodes, new);
            return self.freeze(nodes);
        }
        let mut nodes = self.nodes();
        self.charge(self.list.nodes.len() - start)?;
        nodes.extend(self.list.nodes.drain(start..))?;
        self.freeze(nodes)
    }

    fn complete_fraction(&mut self) -> Run<()> {
        if let Some(mut fraction) = self.list.fraction.take() {
            fraction.denominator = self.take_formula_end()?;
            self.append_noad(Noad::new(Atom::Fraction(fraction)))?;
        }
        Ok(())
    }

    /// Ends the list of a formula and returns it.
    pub(crate) fn pop_formula(&mut self) -> Run<List> {
        self.complete_fraction()?;
        let nodes = self.pop_level();
        self.freeze(nodes)
    }

    pub(crate) fn clear_formula(&mut self) {
        self.list.nodes.truncate(0);
        self.list.fraction = None;
    }

    /// Runs `\left`, `\middle` or `\right`.
    fn run_fence(&mut self, token: Token, command: Command) -> Run<()> {
        if command == Command::Left {
            let delimiter = self.scan_delimiter(false)?;
            self.push_formula(Mode::Math, GroupKind::MathLeft, GroupData::None)?;
            self.append_noad(Noad::new(Atom::Left(delimiter)))?;
            self.list.formula_start = 1;
            return Ok(());
        }
        match self.innermost() {
            Some(GroupKind::MathLeft) => {}
            Some(GroupKind::MathShift) => {
                self.scan_delimiter(false)?;
                return self.report(Problem::ExtraFence, command.name());
            }
            _ => return self.close_other_group(token),
        }
        let delimiter = self.scan_delimiter(false)?;
        self.complete_fraction()?;
        self.append_noad(Noad::new(match command {
            Command::Middle => Atom::Middle(delimiter),
            _ => Atom::Right(delimiter),
        }))?;
        self.leave_group()?;
        if command == Command::Middle {
            self.list.formula_start = self.list.nodes.len();
            return self.enter_group(GroupKind::MathLeft, GroupData::None);
        }
        let nodes = self.pop_level();
        let mut noad = Noad::new(Atom::Inner);
        noad.nucleus = Field::List(self.freeze(nodes)?);
        self.append_noad(noad)
    }

    /// Ends a group in braces and puts its formula into the last atom.
    pub(crate) fn finish_math_group(&mut self) -> Run<()> {
        let Some(GroupData::Part(part)) = self.leave_group()?.map(|group| group.data) else {
            return Ok(());
        };
        let list = self.pop_formula()?;
        let mut field = None;
        if let [Node::Noad(only)] = list.nodes() {
            match only.atom {
                Atom::Ord if only.sub.is_empty() && only.sup.is_empty() => {
                    field = Some(only.nucleus.clone());
                }
                Atom::Accent(_) if part == Part::Nucleus => {
                    let last = self.list.nodes.last();
                    if matches!(last, Some(Node::Noad(noad)) if matches!(noad.atom, Atom::Ord)) {
                        self.list.nodes.pop();
                        return self.list.nodes.push(Node::Noad(only.clone()));
                    }
                }
                _ => {}
            }
        }
        let field = field.unwrap_or(Field::List(list));
        self.list.edit_noad(|noad| *noad.part_mut(part) = field)
    }

    /// Starts one of the four formulas of `\mathchoice`.
    fn begin_choice(&mut self, parts: Vec<List>) -> Run<()> {
        self.push_formula(Mode::Math, GroupKind::MathChoice, GroupData::Parts(parts))?;
        self.scan_left_brace()
    }

    pub(crate) fn finish_choice_group(&mut self) -> Run<()> {
        let Some(GroupData::Parts(mut parts)) = self.leave_group()?.map(|group| group.data) else {
            return Ok(());
        };
        parts.push(self.pop_formula()?);
        match <[List; 4]>::try_from(parts) {
            Ok(parts) => {
                let choice = self.hold(parts)?;
                self.list.nodes.push(Node::Choice(choice))
            }
            Err(parts) => self.begin_choice(parts),
        }
    }
}
