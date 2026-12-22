use std::rc::Rc;

use crate::engine::{Cmd, Engine, Meaning, Run, Scanning};
use crate::error::Problem;
use crate::list::{BoxUse, Mode};
use crate::math::MAX_MATH_CHAR;
use crate::primitives::{
    Action, Arithmetic, Assign, BoxSize, CodeTable, Command, Definition, DimenParam, FontTable,
    IntParam, PageDimen, PageInt, Prefix, Primitive, Registers, Shape, Shorthand, ToksParam,
};
use crate::scaled::{MAX_DIMEN, Scaled, within};
use crate::store::{Glues, Kind, Lists, Scalars, Value, Var};
use crate::token::{Cat, Name, Prefixes, Shared, Spelling, Token};

impl CodeTable {
    pub(crate) fn range(self) -> std::ops::RangeInclusive<i32> {
        match self {
            CodeTable::Cat => 0..=15,
            CodeTable::Lower | CodeTable::Upper => 0..=char::MAX as i32,
            CodeTable::SpaceFactor => 0..=0x7fff,
            CodeTable::Math => 0..=0x8000,
            CodeTable::Delimiter => i32::MIN..=0xff_ffff,
        }
    }
}

impl FontTable {
    pub(crate) fn range(self) -> std::ops::RangeInclusive<i32> {
        match self {
            FontTable::Expansion => 0..=1000,
            _ => -1000..=1000,
        }
    }
}

impl Engine<'_> {
    pub(crate) fn starts_assignment(cmd: Cmd) -> bool {
        match cmd {
            Cmd::Var(_) | Cmd::Font(_) => true,
            Cmd::Primitive(primitive) => !matches!(
                primitive,
                Primitive::Expand(_)
                    | Primitive::Test(_)
                    | Primitive::Query(_)
                    | Primitive::Action(_)
                    | Primitive::Command(_)
                    | Primitive::PdfMode(_)
            ),
            _ => false,
        }
    }

    pub(crate) fn run_assignment(&mut self, mut token: Token) -> Run<()> {
        let mut prefixes = Prefixes::default();
        let mut global = false;
        while let Cmd::Primitive(Primitive::Prefix(prefix)) = self.cmd(token) {
            match prefix {
                Prefix::Global => global = true,
                Prefix::Long => prefixes.long = true,
                Prefix::Outer => prefixes.outer = true,
                Prefix::Protected => prefixes.protected = true,
            }
            match self.next_after_filler()? {
                Some(next) => token = next,
                None => return self.report(Problem::BadPrefix, ""),
            }
        }
        let cmd = self.cmd(token);
        let set_box = cmd == Cmd::Primitive(Primitive::Command(Command::SetBox));
        if !set_box && !Self::starts_assignment(cmd) {
            self.report_token(Problem::BadPrefix, Some(token))?;
            return self.back(token);
        }
        let is_definition = matches!(cmd, Cmd::Primitive(Primitive::Definition(_)));
        if prefixes != Prefixes::default() && !is_definition {
            self.report_token(Problem::BadPrefix, Some(token))?;
        }
        let global_defs = self.vars.int(IntParam::GlobalDefs);
        if global_defs != 0 {
            global = global_defs > 0;
        }
        if set_box {
            self.start_set_box(global)?;
        } else {
            self.assign(cmd, prefixes, global)?;
        }
        if let Some(token) = self.after_assignment.take() {
            self.back(token)?;
        }
        Ok(())
    }

    fn start_set_box(&mut self, global: bool) -> Run<()> {
        let register = self.scan_register()?;
        self.skip_equals()?;
        if self.set_box_allowed {
            return self.scan_box(BoxUse::Register { register, global });
        }
        self.report(Problem::NotAllowed, "setbox")
    }

    /// Changes a size of a box. The box can have a second owner, whose size
    /// does not change.
    fn assign_box_size(&mut self, size: BoxSize) -> Run<()> {
        let register = self.scan_register()?;
        self.skip_equals()?;
        let value = Scaled(self.scan_dimen()?);
        let Some(boxed) = self.vars.replace_box(register, None)? else {
            return Ok(());
        };
        let mut boxed = boxed.take();
        match size {
            BoxSize::Width => boxed.width = value,
            BoxSize::Height => boxed.height = value,
            BoxSize::Depth => boxed.depth = value,
        }
        let boxed = self.boxed(boxed)?;
        self.vars.replace_box(register, Some(boxed)).map(drop)
    }

    /// Reads the value of `\output`. A text in braces keeps its braces, which
    /// make the group of the output routine.
    fn assign_output(&mut self, global: bool) -> Run<()> {
        let (mut list, has_braces) = self.scan_token_list()?;
        if has_braces && !list.tokens().is_empty() {
            let base = self.scratch.len();
            self.charge(list.tokens().len())?;
            self.push_scratch(Token::char('{', Cat::BeginGroup))?;
            for token in list.tokens() {
                self.push_scratch(*token)?;
            }
            self.push_scratch(Token::RIGHT_BRACE)?;
            list = self.take_scratch(base)?;
        }
        self.vars
            .set(ToksParam::Output.into(), Value::Toks(list), global)
    }

    fn assign(&mut self, cmd: Cmd, prefixes: Prefixes, global: bool) -> Run<()> {
        if let Some(var) = self.scan_variable(cmd)? {
            self.skip_equals()?;
            if var == ToksParam::Output.into() {
                return self.assign_output(global);
            }
            let mut value = self.scan_value(var.kind())?;
            if let Cmd::Primitive(Primitive::CodeTable(table)) = cmd
                && !table.range().contains(&value.coerced_int())
            {
                self.report(Problem::BadCode, value.coerced_int().to_string())?;
                value = Value::Int(0);
            }
            if let Cmd::Primitive(Primitive::FontTable(table)) = cmd {
                let range = table.range();
                let value = value.coerced_int().clamp(*range.start(), *range.end());
                return self.vars.set(var, Value::Int(value), true);
            }
            // The engine makes no PDF file, so a package that tests this
            // parameter has to use `\special`.
            if var == IntParam::PdfOutput.into() {
                value = Value::Int(0);
            }
            return self.vars.set(var, value, global);
        }
        let primitive = match cmd {
            Cmd::Font(font) => {
                return self
                    .vars
                    .set_scalar(Scalars::CurrentFont, 0, font as i32, global);
            }
            Cmd::Primitive(primitive) => primitive,
            _ => return Ok(()),
        };
        if self.is_misplaced(primitive) {
            return self.report(Problem::NotAllowed, "");
        }
        match primitive {
            Primitive::Definition(definition) => {
                let name = self.scan_target()?;
                let expand = matches!(definition, Definition::EDef | Definition::XDef);
                let global = global
                    || matches!(definition, Definition::GDef | Definition::XDef)
                        && self.vars.int(IntParam::GlobalDefs) >= 0;
                let code = self.scan_macro(Token::name(name), prefixes, expand)?;
                self.meanings
                    .set(0, name.index(), Meaning::Macro(Rc::new(code)), global)?;
            }
            Primitive::Shorthand(shorthand) => self.define_shorthand(shorthand, global)?,
            Primitive::Arithmetic(operation) => self.run_arithmetic(operation, global)?,
            Primitive::MathFont(size) => self.assign_math_font(size, global)?,
            Primitive::BoxSize(size) => self.assign_box_size(size)?,
            Primitive::Shape(shape) => self.assign_shape(shape, global)?,
            Primitive::PageInt(name) => {
                self.skip_equals()?;
                let value = self.scan_int()?;
                let range = match name {
                    PageInt::SpaceFactor => 1..=0x7fff,
                    PageInt::PrevGraf => 0..=i32::MAX,
                    PageInt::InteractionMode => 0..=3,
                    PageInt::DeadCycles | PageInt::InsertPenalties => i32::MIN..=i32::MAX,
                };
                if !range.contains(&value) {
                    return self.report(Problem::BadCode, value.to_string());
                }
                match name {
                    PageInt::SpaceFactor => self.list.space_factor = value,
                    PageInt::PrevGraf => match self.nearest_vertical() {
                        _ if self.list.mode == Mode::Write => {}
                        Some(index) => self.nest[index].prev_graf = value,
                        None => self.list.prev_graf = value,
                    },
                    _ => self.page_ints[name as usize] = value,
                }
            }
            Primitive::PageDimen(name) => {
                self.skip_equals()?;
                let value = self.scan_dimen()?;
                let value = Scaled(value);
                match name {
                    PageDimen::PrevDepth => self.list.prev_depth = value,
                    _ => self.page.set_size(name, value),
                }
            }
            Primitive::Assign(assign) => self.run_assign(assign, global)?,
            _ => {}
        }
        Ok(())
    }

    fn run_assign(&mut self, assign: Assign, global: bool) -> Run<()> {
        match assign {
            Assign::Let | Assign::FutureLet => {
                let name = self.scan_target()?;
                let mut next = self.fetch()?;
                if assign == Assign::FutureLet {
                    let second = self.fetch()?;
                    for token in [second, next].into_iter().flatten() {
                        self.back(token)?;
                    }
                    next = second;
                } else {
                    while next.is_some_and(|token| self.is_space(token)) {
                        next = self.fetch()?;
                    }
                    if next == Some(Token::other('=')) {
                        next = self.fetch()?;
                        if next.is_some_and(|token| self.is_space(token)) {
                            next = self.fetch()?;
                        }
                    }
                }
                let meaning = match next {
                    Some(token) => self.meaning(token),
                    None => Meaning::Cmd(Cmd::Undefined),
                };
                self.meanings.set(0, name.index(), meaning, global)?;
            }
            Assign::Read | Assign::ReadLine => {
                let stream = self.scan_int()?;
                if !self.keyword("to")? {
                    self.report(Problem::MissingTo, "")?;
                }
                let name = self.scan_target()?;
                let code = self.read_line(stream, assign == Assign::ReadLine)?;
                self.meanings
                    .set(0, name.index(), Meaning::Macro(Rc::new(code)), global)?;
            }
            Assign::Font => self.define_font(global)?,
            Assign::FontDimen => self.assign_font_dimen()?,
            Assign::HyphenChar | Assign::SkewChar => self.assign_font_char(assign)?,
            Assign::CopyFont => {
                let name = self.scan_target()?;
                let font = self.scan_font()?;
                self.define_copy(name, font, None, global)?;
            }
            Assign::LetterSpaceFont => {
                let name = self.scan_target()?;
                let font = self.scan_font()?;
                let spacing = self.scan_int()?;
                self.define_copy(name, font, Some(spacing), global)?;
            }
            Assign::FontExpand => {
                // The pages have no expanded characters, so only the syntax
                // of the command is necessary.
                self.scan_font()?;
                for _ in 0..3 {
                    self.scan_int()?;
                }
                self.keyword("autoexpand")?;
            }
            Assign::GlyphToUnicode => {
                for _ in 0..2 {
                    self.scan_text(true)?;
                }
            }
            Assign::NoLigatures => {
                let font = self.scan_font()?;
                self.fonts[font as usize].remove_ligatures();
            }
            Assign::BatchMode
            | Assign::NonStopMode
            | Assign::ScrollMode
            | Assign::ErrorStopMode => {
                self.page_ints[PageInt::InteractionMode as usize] =
                    assign as i32 - Assign::BatchMode as i32;
            }
        }
        Ok(())
    }

    pub(crate) fn is_space(&self, token: Token) -> bool {
        matches!(self.cmd(token), Cmd::Char(_, Cat::Space))
    }

    pub(crate) fn scan_target(&mut self) -> Run<Name> {
        let outer = std::mem::replace(&mut self.scanning, Scanning::Normal);
        let token = loop {
            match self.fetch()? {
                Some(Token::SPACE) => {}
                token => break token,
            }
        };
        self.scanning = outer;
        let name = token.and_then(Token::as_name);
        match name.map(|name| (name, self.spelling(name))) {
            Some((_, Spelling::Font(_))) => {
                self.report_token(Problem::MissingControlSequence, token)?;
            }
            Some((name, _)) => return Ok(name),
            None => {
                self.report_token(Problem::MissingControlSequence, token)?;
                self.back_some(token)?;
            }
        }
        Ok(Name::INACCESSIBLE)
    }

    fn define_shorthand(&mut self, shorthand: Shorthand, global: bool) -> Run<()> {
        let name = self.scan_target()?;
        // The name is `\relax` while the engine reads the number, so that the
        // name can end the number.
        let relax = Cmd::Primitive(Primitive::Action(Action::Relax));
        self.define(name, relax, global)?;
        self.skip_equals()?;
        let cmd = match shorthand {
            Shorthand::Char => Cmd::CharDef(self.scan_char_code()?),
            Shorthand::MathChar => {
                Cmd::MathCharDef(self.scan_range(MAX_MATH_CHAR, Problem::BadCode)? as i32)
            }
            Shorthand::Count => Cmd::Var(Var::Scalar(Scalars::Count, self.scan_register()?)),
            Shorthand::Dimen => Cmd::Var(Var::Scalar(Scalars::Dimen, self.scan_register()?)),
            Shorthand::Skip => Cmd::Var(Var::Glue(Glues::Skip, self.scan_register()?)),
            Shorthand::MuSkip => Cmd::Var(Var::Glue(Glues::MuSkip, self.scan_register()?)),
            Shorthand::Toks => Cmd::Var(Var::Toks(Lists::Toks, self.scan_register()?)),
        };
        self.define(name, cmd, global)
    }

    fn run_arithmetic(&mut self, operation: Arithmetic, global: bool) -> Run<()> {
        let token = self.next_expanded()?;
        let var = match token.map(|token| self.cmd(token)) {
            Some(
                cmd @ (Cmd::Var(Var::Scalar(..) | Var::Glue(..))
                | Cmd::Primitive(
                    Primitive::IntParam(_)
                    | Primitive::DimenParam(_)
                    | Primitive::GlueParam(_)
                    | Primitive::Registers(
                        Registers::Count | Registers::Dimen | Registers::Skip | Registers::MuSkip,
                    ),
                )),
            ) => self.scan_variable(cmd)?,
            _ => None,
        };
        let Some(var) = var else {
            return self.report_token(Problem::NotAllowed, token);
        };
        self.keyword("by")?;
        let old = self.vars.get(var);
        let new = if operation == Arithmetic::Advance {
            let step = self.scan_value(var.kind())?;
            match (old, step) {
                (Value::Int(old), step) => Some(Value::Int(old.wrapping_add(step.coerced_int()))),
                (Value::Dimen(old), step) => {
                    Some(Value::Dimen(old.wrapping_add(step.coerced_int())))
                }
                (Value::Glue(old), Value::Glue(step)) => old
                    .normalized()
                    .plus(step, false, i32::MAX)
                    .map(Value::Glue),
                (Value::MuGlue(old), Value::MuGlue(step)) => old
                    .normalized()
                    .plus(step, false, i32::MAX)
                    .map(Value::MuGlue),
                _ => None,
            }
        } else {
            let factor = i64::from(self.scan_int()?);
            let max = if var.kind() == Kind::Int {
                i32::MAX
            } else {
                MAX_DIMEN
            };
            let change = |value: i32| {
                let value = i64::from(value);
                if operation == Arithmetic::Multiply {
                    within(value * factor, max)
                } else {
                    within(value.checked_div(factor)?, i32::MAX)
                }
            };
            match old {
                Value::Int(old) => change(old).map(Value::Int),
                Value::Dimen(old) => change(old).map(Value::Dimen),
                Value::Glue(old) => old.try_map(change).map(Value::Glue),
                Value::MuGlue(old) => old.try_map(change).map(Value::MuGlue),
                _ => None,
            }
        };
        match new {
            Some(value) => self.vars.set(var, value, global),
            None => self.report_token(Problem::ArithmeticOverflow, token),
        }
    }

    fn assign_shape(&mut self, shape: Shape, global: bool) -> Run<()> {
        self.skip_equals()?;
        let count = self.scan_int()?.max(0);
        let mut values = Vec::new();
        for _ in 0..count {
            self.check_pending(values.len())?;
            if shape == Shape::ParShape {
                values.push(self.scan_dimen()?);
                values.push(self.scan_dimen()?);
            } else {
                values.push(self.scan_int()?);
            }
        }
        let values = Shared::new(&values, &self.meter)?;
        self.shapes.set(0, shape as usize, values, global)
    }

    /// Gives the parameters of one paragraph their default values, as the end
    /// of each paragraph does.
    pub(crate) fn reset_paragraph(&mut self) -> Run<()> {
        for (param, value) in [(IntParam::Looseness, 0), (IntParam::HangAfter, 1)] {
            if self.vars.int(param) != value {
                self.vars.set(param.into(), Value::Int(value), false)?;
            }
        }
        if self.vars.dimen(DimenParam::HangIndent) != 0 {
            self.vars
                .set(DimenParam::HangIndent.into(), Value::Dimen(0), false)?;
        }
        for shape in [Shape::ParShape, Shape::InterLinePenalties] {
            if !self.shape(shape).items().is_empty() {
                self.shapes
                    .set(0, shape as usize, Shared::default(), false)?;
            }
        }
        Ok(())
    }
}
