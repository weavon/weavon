use crate::engine::{Cmd, Engine, Run, Scanning};
use crate::error::Problem;
use crate::fonts::{FontDimen, font_code};
use crate::list::Mode;
use crate::mouth::Encoding;
use crate::primitives::{
    Assign, BoxSize, DimenParam, PageDimen, PageInt, Primitive, Registers, Shape,
};
use crate::scaled::{Factor, Glue, MAX_DIMEN, Order, Scaled, fraction, within};
use crate::store::{Glues, Kind, Lists, Scalars, Value, Var};
use crate::token::{Cat, Token, TokenList};

const POINT: Token = Token::other('.');
const COMMA: Token = Token::other(',');
const PLUS: Token = Token::other('+');
const MINUS: Token = Token::other('-');
const EQUALS: Token = Token::other('=');

/// The largest number of a register and of a mark class in e-TeX.
pub(crate) const MAX_REGISTER: i32 = 32_767;

pub(crate) const UNITS: [(&str, i64, i64); 9] = [
    ("in", 7227, 100),
    ("pc", 12, 1),
    ("cm", 7227, 254),
    ("mm", 7227, 2540),
    ("bp", 7227, 7200),
    ("dd", 1238, 1157),
    ("cc", 14856, 1157),
    ("nd", 685, 642),
    ("nc", 1370, 107),
];

impl Engine<'_> {
    pub(crate) fn next_nonblank(&mut self) -> Run<Option<Token>> {
        loop {
            match self.next_expanded()? {
                Some(token) if self.is_space(token) => {}
                token => return Ok(token),
            }
        }
    }

    pub(crate) fn next_after_filler(&mut self) -> Run<Option<Token>> {
        loop {
            match self.next_nonblank()? {
                Some(token) if self.is_relax(token) => {}
                token => return Ok(token),
            }
        }
    }

    pub(crate) fn is_relax(&self, token: Token) -> bool {
        self.cmd(token).is_relax()
    }

    pub(crate) fn back_some(&mut self, token: Option<Token>) -> Run<()> {
        token.map_or(Ok(()), |token| self.back(token))
    }

    pub(crate) fn skip_space(&mut self) -> Run<()> {
        match self.next_expanded()? {
            Some(token) if self.is_space(token) => Ok(()),
            token => self.back_some(token),
        }
    }

    pub(crate) fn skip_equals(&mut self) -> Run<()> {
        match self.next_nonblank()? {
            Some(EQUALS) => Ok(()),
            token => self.back_some(token),
        }
    }

    pub(crate) fn keyword(&mut self, word: &str) -> Run<bool> {
        let base = self.scratch.len();
        let mut letters = word.chars();
        let mut wanted = letters.next();
        while let Some(letter) = wanted {
            let next = if self.scratch.len() == base {
                self.next_nonblank()?
            } else {
                self.next_expanded()?
            };
            let Some(token) = next else { break };
            self.push_scratch(token)?;
            match token.as_char() {
                Some((ch, _)) if ch.eq_ignore_ascii_case(&letter) => wanted = letters.next(),
                _ => break,
            }
        }
        if wanted.is_none() {
            self.scratch.truncate(base);
            return Ok(true);
        }
        while self.scratch.len() > base
            && let Some(token) = self.scratch.pop()
        {
            self.back(token)?;
        }
        Ok(false)
    }

    pub(crate) fn scan_left_brace(&mut self) -> Run<()> {
        let token = self.next_after_filler()?;
        if let Some(token) = token
            && matches!(self.cmd(token), Cmd::Char(_, Cat::BeginGroup))
        {
            return Ok(());
        }
        self.report_token(Problem::MissingLeftBrace, token)?;
        self.back_some(token)?;
        // The brace that is not there counts as a brace in an alignment.
        self.align_state = self.align_state.wrapping_add(1);
        Ok(())
    }

    pub(crate) fn scan_text(&mut self, expand: bool) -> Run<TokenList> {
        let base = self.scratch.len();
        self.scan_text_to_scratch(expand)?;
        self.take_scratch(base)
    }

    pub(crate) fn scan_text_to_scratch(&mut self, expand: bool) -> Run<()> {
        let outer = std::mem::replace(&mut self.scanning, Scanning::Absorbing);
        self.scan_left_brace()?;
        self.absorb(expand, None)?;
        self.scanning = outer;
        Ok(())
    }

    fn scan_signs(&mut self) -> Run<(bool, Option<Token>)> {
        let mut negative = false;
        loop {
            match self.next_nonblank()? {
                Some(PLUS) => {}
                Some(MINUS) => negative = !negative,
                token => return Ok((negative, token)),
            }
        }
    }

    pub(crate) fn scan_int(&mut self) -> Run<i32> {
        Ok(self.scan_integer()?.0)
    }

    fn scan_integer(&mut self) -> Run<(i32, bool)> {
        let (negative, token) = self.scan_signs()?;
        let (value, point) = match self.scan_number(token)? {
            Some(value) => {
                if value.kind() == Kind::MuGlue {
                    self.report(Problem::MixedUnits, "")?;
                }
                (value.coerced_int(), false)
            }
            None => self.scan_constant(token)?,
        };
        let value = if negative {
            value.wrapping_neg()
        } else {
            value
        };
        Ok((value, point))
    }

    fn scan_constant(&mut self, token: Option<Token>) -> Run<(i32, bool)> {
        let (radix, mut next) = match token {
            Some(token) if token == Token::other('`') => {
                return Ok((self.scan_alphabetic()?, false));
            }
            Some(token) if token == Token::other('\'') => (8, self.next_expanded()?),
            Some(token) if token == Token::other('"') => (16, self.next_expanded()?),
            token => (10, token),
        };
        const LARGEST: i64 = i32::MAX as i64;
        let mut value: i64 = 0;
        let mut digits = false;
        let mut too_big = false;
        while let Some(digit) = next.and_then(|token| digit_of(token, radix)) {
            digits = true;
            value = value * i64::from(radix) + i64::from(digit);
            if value > LARGEST {
                if !too_big {
                    self.report(Problem::NumberTooBig, "")?;
                }
                too_big = true;
                value = LARGEST;
            }
            next = self.next_expanded()?;
        }
        let point = radix == 10 && matches!(next, Some(POINT | COMMA));
        if !digits {
            self.report_token(Problem::MissingNumber, next)?;
            self.back_some(next)?;
            return Ok((0, point));
        }
        if !next.is_some_and(|token| self.is_space(token)) {
            self.back_some(next)?;
        }
        Ok((value as i32, point))
    }

    fn scan_alphabetic(&mut self) -> Run<i32> {
        let braces = self.align_state;
        let token = self.fetch()?;
        let Some(ch) = token.and_then(|token| self.char_of(token)) else {
            self.report_token(Problem::BadCharacterConstant, token)?;
            self.back_some(token)?;
            return Ok(i32::from(b'0'));
        };
        // A brace in a constant is not a brace of an alignment.
        self.align_state = braces;
        self.skip_space()?;
        Ok(ch as i32)
    }

    pub(crate) fn scan_dimen(&mut self) -> Run<i32> {
        Ok(self.scan_length(None, false, false)?.0)
    }

    pub(crate) fn scan_mu_dimen(&mut self) -> Run<i32> {
        Ok(self.scan_length(None, true, false)?.0)
    }

    fn scan_length(&mut self, factor: Option<i32>, mu: bool, infinite: bool) -> Run<(i32, Order)> {
        let (mut negative, whole, point) = match factor {
            Some(factor) => (false, factor, false),
            None => {
                let (negative, token) = self.scan_signs()?;
                match self.scan_number(token)? {
                    Some(Value::Int(number)) => (negative, number, false),
                    Some(value) => {
                        let size = self.coerce_length(value, mu)?;
                        return Ok((
                            self.finish_length(i64::from(size), negative)?,
                            Order::Normal,
                        ));
                    }
                    None if matches!(token, Some(POINT | COMMA)) => {
                        self.back_some(token)?;
                        (negative, 0, true)
                    }
                    None => {
                        // A second read of the token ends the effect of
                        // `\noexpand`.
                        self.back_some(token)?;
                        let (whole, point) = self.scan_integer()?;
                        (negative, whole, point)
                    }
                }
            }
        };
        negative ^= whole < 0;
        let mut factor = Factor {
            whole: i64::from(whole).abs(),
            part: 0,
        };
        if point {
            factor.part = self.scan_fraction()?;
        }
        let (size, order) = self.scan_unit(factor, mu, infinite)?;
        Ok((self.finish_length(size, negative)?, order))
    }

    fn finish_length(&mut self, size: i64, negative: bool) -> Run<i32> {
        let size = match within(size, MAX_DIMEN) {
            Some(size) => size,
            None => {
                self.report(Problem::DimensionTooLarge, "")?;
                MAX_DIMEN
            }
        };
        Ok(if negative { -size } else { size })
    }

    fn scan_fraction(&mut self) -> Run<i64> {
        self.fetch()?;
        let mut digits = Vec::new();
        loop {
            let next = self.next_expanded()?;
            match next.and_then(|token| digit_of(token, 10)) {
                // TeX uses the first 17 digits.
                Some(digit) if digits.len() < 17 => digits.push(digit as u8),
                Some(_) => {}
                None => {
                    if !next.is_some_and(|token| self.is_space(token)) {
                        self.back_some(next)?;
                    }
                    return Ok(fraction(&digits));
                }
            }
        }
    }

    fn coerce_length(&mut self, value: Value, mu: bool) -> Run<i32> {
        if (value.kind() == Kind::MuGlue) != mu {
            self.report(Problem::MixedUnits, "")?;
        }
        Ok(value.coerced_int())
    }

    fn scan_unit(&mut self, factor: Factor, mu: bool, infinite: bool) -> Run<(i64, Order)> {
        let points = factor.points();
        if infinite && self.keyword("fil")? {
            let mut order = Order::Fil;
            while self.keyword("l")? {
                order = match order {
                    Order::Fil => Order::Fill,
                    Order::Fill => Order::Filll,
                    _ => {
                        self.report(Problem::BadUnit, "filll")?;
                        Order::Filll
                    }
                };
            }
            self.skip_space()?;
            return Ok((points, order));
        }
        let token = self.next_nonblank()?;
        if let Some(value) = self.scan_number(token)? {
            let size = self.coerce_length(value, mu)?;
            return Ok((factor.times(size), Order::Normal));
        }
        self.back_some(token)?;
        if mu {
            if !self.keyword("mu")? {
                self.report(Problem::BadUnit, "mu")?;
            }
            self.skip_space()?;
            return Ok((points, Order::Normal));
        }
        let font = self.font(self.current_font() as u16);
        for (unit, size) in [
            ("em", font.text_dimen(FontDimen::Quad).0),
            ("ex", font.text_dimen(FontDimen::XHeight).0),
            ("px", self.vars.dimen(DimenParam::PdfPxDimen)),
        ] {
            if self.keyword(unit)? {
                self.skip_space()?;
                return Ok((factor.times(size), Order::Normal));
            }
        }
        let mut factor = factor;
        if self.keyword("true")? {
            factor = factor.in_true_units(self.fixed_mag()?);
        }
        let size = self.scan_fixed_unit(factor)?;
        self.skip_space()?;
        Ok((size, Order::Normal))
    }

    fn scan_fixed_unit(&mut self, factor: Factor) -> Run<i64> {
        if self.keyword("pt")? {
            return Ok(factor.points());
        }
        for (unit, numerator, denominator) in UNITS {
            if self.keyword(unit)? {
                return Ok(factor.points_of_ratio(numerator, denominator));
            }
        }
        if self.keyword("sp")? {
            return Ok(factor.whole);
        }
        self.report(Problem::BadUnit, "")?;
        Ok(factor.points())
    }

    pub(crate) fn scan_glue(&mut self, mu: bool) -> Run<Glue> {
        let (negative, token) = self.scan_signs()?;
        // As in TeX, the smallest number is its own negative. A width that is
        // too large thus stays negative after that number.
        let sign = |size: i32| if negative { size.wrapping_neg() } else { size };
        let width = match self.scan_number(token)? {
            Some(Value::Glue(glue)) => return self.finish_glue(glue, negative, mu),
            Some(Value::MuGlue(glue)) => return self.finish_glue(glue, negative, !mu),
            Some(Value::Int(number)) => match self.scan_length(Some(number), mu, false)?.0 {
                size if number == i32::MIN && size == -MAX_DIMEN => size,
                size => sign(size),
            },
            Some(value) => sign(self.coerce_length(value, mu)?),
            None => {
                self.back_some(token)?;
                sign(self.scan_length(None, mu, false)?.0)
            }
        };
        let mut glue = Glue::rigid(width);
        if self.keyword("plus")? {
            let (size, order) = self.scan_length(None, mu, true)?;
            (glue.stretch, glue.stretch_order) = (Scaled(size), order);
        }
        if self.keyword("minus")? {
            let (size, order) = self.scan_length(None, mu, true)?;
            (glue.shrink, glue.shrink_order) = (Scaled(size), order);
        }
        Ok(glue)
    }

    fn finish_glue(&mut self, glue: Glue, negative: bool, mismatch: bool) -> Run<Glue> {
        if mismatch {
            self.report(Problem::MixedUnits, "")?;
        }
        Ok(if negative { glue.negated() } else { glue })
    }

    pub(crate) fn scan_value(&mut self, kind: Kind) -> Run<Value> {
        Ok(match kind {
            Kind::Int => Value::Int(self.scan_int()?),
            Kind::Dimen => Value::Dimen(self.scan_dimen()?),
            Kind::Glue => Value::Glue(self.scan_glue(false)?),
            Kind::MuGlue => Value::MuGlue(self.scan_glue(true)?),
            Kind::Toks => Value::Toks(self.scan_token_list()?.0),
        })
    }

    fn names_token_list(cmd: Cmd) -> bool {
        matches!(
            cmd,
            Cmd::Var(Var::Toks(..))
                | Cmd::Primitive(Primitive::ToksParam(_) | Primitive::Registers(Registers::Toks))
        )
    }

    /// Reads the value of a token list. The second value is `true` for a list
    /// in braces, and `false` for a copy of a different list.
    pub(crate) fn scan_token_list(&mut self) -> Run<(TokenList, bool)> {
        let token = self.next_after_filler()?;
        if let Some(cmd) = token.map(|token| self.cmd(token))
            && Self::names_token_list(cmd)
            && let Some(var) = self.scan_variable(cmd)?
            && let Value::Toks(list) = self.vars.get(var)
        {
            return Ok((list, false));
        }
        self.back_some(token)?;
        Ok((self.scan_text(false)?, true))
    }

    pub(crate) fn scan_range(&mut self, max: i32, problem: Problem) -> Run<u32> {
        let number = self.scan_int()?;
        if (0..=max).contains(&number) {
            return Ok(number as u32);
        }
        self.report(problem, number.to_string())?;
        Ok(0)
    }

    pub(crate) fn scan_register(&mut self) -> Run<u32> {
        self.scan_range(MAX_REGISTER, Problem::BadRegister)
    }

    pub(crate) fn scan_char_code(&mut self) -> Run<char> {
        let largest = match self.config.encoding {
            Encoding::Utf8 => char::MAX as i32,
            Encoding::Bytes => 0xff,
        };
        let code = self.scan_range(largest, Problem::BadCode)?;
        match char::from_u32(code) {
            Some(ch) => Ok(ch),
            None => {
                self.report(Problem::BadCode, code.to_string())?;
                Ok('\0')
            }
        }
    }

    pub(crate) fn scan_variable(&mut self, cmd: Cmd) -> Run<Option<Var>> {
        let primitive = match cmd {
            Cmd::Var(var) => return Ok(Some(var)),
            Cmd::Primitive(primitive) => primitive,
            _ => return Ok(None),
        };
        Ok(Some(match primitive {
            Primitive::IntParam(param) => param.into(),
            Primitive::DimenParam(param) => param.into(),
            Primitive::GlueParam(param) => param.into(),
            Primitive::ToksParam(param) => param.into(),
            Primitive::Registers(registers) => {
                let index = self.scan_register()?;
                match registers {
                    Registers::Count => Var::Scalar(Scalars::Count, index),
                    Registers::Dimen => Var::Scalar(Scalars::Dimen, index),
                    Registers::Skip => Var::Glue(Glues::Skip, index),
                    Registers::MuSkip => Var::Glue(Glues::MuSkip, index),
                    Registers::Toks => Var::Toks(Lists::Toks, index),
                }
            }
            Primitive::CodeTable(table) => Var::Scalar(table.into(), self.scan_char_code()? as u32),
            Primitive::FontTable(table) => {
                let font = self.scan_font()?;
                let code = self.scan_range(u8::MAX.into(), Problem::BadCode)?;
                Var::Scalar(table.into(), font_code(font, code))
            }
            _ => return Ok(None),
        }))
    }

    fn scan_number(&mut self, token: Option<Token>) -> Run<Option<Value>> {
        let is_text = match token.map(|token| self.cmd(token)) {
            Some(Cmd::Primitive(primitive)) if self.is_misplaced(primitive) => {
                self.report_token(Problem::NotAllowed, token)?;
                return Ok(Some(Value::Dimen(0)));
            }
            Some(
                Cmd::Font(_)
                | Cmd::Primitive(Primitive::MathFont(_) | Primitive::Assign(Assign::Font)),
            ) => true,
            Some(cmd) => Self::names_token_list(cmd),
            None => false,
        };
        if !is_text {
            return self.scan_quantity(token);
        }
        self.report_token(Problem::MissingNumber, token)?;
        self.back_some(token)?;
        Ok(Some(Value::Dimen(0)))
    }

    pub(crate) fn is_misplaced(&self, primitive: Primitive) -> bool {
        match primitive {
            Primitive::PageInt(PageInt::SpaceFactor) => !self.list.mode.is_horizontal(),
            Primitive::PageDimen(PageDimen::PrevDepth) => !self.list.mode.is_vertical(),
            _ => false,
        }
    }

    pub(crate) fn scan_quantity(&mut self, token: Option<Token>) -> Run<Option<Value>> {
        let Some(token) = token else { return Ok(None) };
        self.nested(|engine| match engine.cmd(token) {
            Cmd::Primitive(Primitive::Query(query)) => engine.scan_query(query).map(Some),
            cmd => engine.scan_quantity_of(token, cmd),
        })
    }

    fn scan_quantity_of(&mut self, token: Token, cmd: Cmd) -> Run<Option<Value>> {
        if let Some(var) = self.scan_variable(cmd)? {
            return Ok(Some(self.vars.get(var)));
        }
        let primitive = match cmd {
            Cmd::CharDef(ch) => return Ok(Some(Value::Int(ch as i32))),
            Cmd::MathCharDef(code) => return Ok(Some(Value::Int(code))),
            Cmd::Font(font) => return Ok(Some(Value::Font(font))),
            Cmd::Primitive(primitive) => primitive,
            _ => return Ok(None),
        };
        Ok(Some(match primitive {
            primitive if self.is_misplaced(primitive) => {
                self.report_token(Problem::NotAllowed, Some(token))?;
                Value::Int(0)
            }
            Primitive::PageInt(name) => Value::Int(match name {
                PageInt::SpaceFactor => self.list.space_factor,
                PageInt::PrevGraf => self.previous_lines()?,
                _ => self.page_ints[name as usize],
            }),
            Primitive::PageDimen(name) => Value::Dimen(match name {
                PageDimen::PrevDepth => self.list.prev_depth.0,
                _ => self.page.size(name).0,
            }),
            Primitive::BoxSize(size) => {
                let register = self.scan_register()?;
                Value::Dimen(self.vars.boxed(register).map_or(0, |boxed| match size {
                    BoxSize::Width => boxed.width.0,
                    BoxSize::Height => boxed.height.0,
                    BoxSize::Depth => boxed.depth.0,
                }))
            }
            Primitive::Shape(Shape::ParShape) => {
                Value::Int(self.shape(Shape::ParShape).items().len() as i32 / 2)
            }
            Primitive::Shape(shape) => {
                let index = self.scan_int()?;
                let values = self.shape(shape);
                let values = values.items();
                // The first number is the number of penalties, and the last
                // penalty applies to each line after it.
                Value::Int(match usize::try_from(index) {
                    Ok(0) => values.len() as i32,
                    Ok(index) => match values.get(index - 1).or(values.last()) {
                        Some(penalty) => *penalty,
                        None => 0,
                    },
                    Err(_) => 0,
                })
            }
            Primitive::MathFont(size) => {
                let index = self.scan_family(size)?;
                Value::Font(self.vars.scalar(Scalars::MathFont, index) as u32)
            }
            Primitive::Assign(assign) => match assign {
                Assign::Font => Value::Font(self.current_font()),
                Assign::FontDimen => {
                    let parameter = self.scan_int()?;
                    let font = self.scan_font()?;
                    let index = self.font_dimen_index(parameter, font)?;
                    let font = &self.fonts[font as usize];
                    Value::Dimen(index.map_or(0, |index| font.dimens[index].0))
                }
                Assign::HyphenChar | Assign::SkewChar => {
                    let font = self.scan_font()? as usize;
                    Value::Int(if assign == Assign::HyphenChar {
                        self.fonts[font].hyphen_char
                    } else {
                        self.fonts[font].skew_char
                    })
                }
                _ => return Ok(None),
            },
            _ => return Ok(None),
        }))
    }

    /// The value of `\prevgraf`, which belongs to the nearest vertical list.
    fn previous_lines(&mut self) -> Run<i32> {
        if self.list.mode == Mode::Write {
            return Ok(0);
        }
        let above = self.nearest_vertical();
        self.charge(1 + self.nest.len() - above.unwrap_or(self.nest.len()))?;
        Ok(above.map_or(self.list.prev_graf, |index| self.nest[index].prev_graf))
    }

    /// The index of the nearest vertical list in [`Engine::nest`]. `None` is
    /// the current list.
    pub(crate) fn nearest_vertical(&self) -> Option<usize> {
        if self.list.mode.is_vertical() {
            return None;
        }
        self.nest.iter().rposition(|level| level.mode.is_vertical())
    }

    pub(crate) fn scan_the(&mut self) -> Run<Value> {
        let token = self.next_expanded()?;
        if let Some(value) = self.scan_quantity(token)? {
            return Ok(value);
        }
        self.report_token(Problem::NotAllowed, token)?;
        Ok(Value::Int(0))
    }
}

impl Value {
    pub(crate) fn coerced_int(&self) -> i32 {
        match self {
            Value::Int(value) | Value::Dimen(value) => *value,
            Value::Glue(glue) | Value::MuGlue(glue) => glue.width.0,
            Value::Toks(_) | Value::Font(_) => 0,
        }
    }
}

/// Returns the value of a digit token. The digits above 9 are the capital
/// letters `A` to `F`.
fn digit_of(token: Token, radix: u32) -> Option<u32> {
    match token.as_char()? {
        (ch @ '0'..='9', Cat::Other) | (ch @ 'A'..='F', Cat::Other | Cat::Letter) => {
            ch.to_digit(radix)
        }
        _ => None,
    }
}
