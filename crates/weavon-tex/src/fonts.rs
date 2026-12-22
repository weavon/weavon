use std::fmt::{self, Write};

use crate::budget::{Meter, MeteredVec};
use crate::engine::{Cmd, Engine, Run};
use crate::error::Problem;
use crate::files::BYTES_PER_STEP;
use crate::primitives::{Assign, IntParam, MathFont, Primitive};
use crate::scaled::write_scaled;
use crate::store::Scalars;
use crate::token::{Name, Token};

/// The index of `\nullfont` in [`Engine::fonts`].
pub(crate) const NULL_FONT: u32 = 0;

const ASSUMED_DESIGN_SIZE: i32 = 10 << 16;

/// The parameters 1 to 7 of the font `cmr10` as shares of the font size, in
/// units of 1/2^20. A font has them until a program sets others.
const TEXT_DIMENS: [i64; 7] = [0, 349_526, 174_763, 116_509, 451_470, 1_048_579, 116_509];

const MAX_FONT_DIMEN: i32 = 8_000_000;

const MAX_FAMILY: i32 = 15;

const MAX_FONTS: usize = 10_000;

#[derive(Debug)]
pub(crate) struct Font {
    name: Box<str>,
    size: i32,
    pub(crate) identifier: Token,
    pub(crate) hyphen_char: i32,
    pub(crate) skew_char: i32,
    dimens: MeteredVec<i32>,
}

impl Font {
    pub(crate) fn null(meter: &Meter) -> Font {
        Font {
            name: "nullfont".into(),
            size: 0,
            identifier: Token::name(Name::INACCESSIBLE),
            hyphen_char: i32::from(b'-'),
            skew_char: -1,
            dimens: MeteredVec::new(meter),
        }
    }
}

impl Engine<'_> {
    pub(crate) fn current_font(&self) -> u32 {
        self.vars.scalar(Scalars::CurrentFont, 0) as u32
    }

    pub(crate) fn write_font_name(&self, out: &mut impl Write, font: u32) -> fmt::Result {
        let font = &self.fonts[font as usize];
        out.write_str(&font.name)?;
        if font.size != ASSUMED_DESIGN_SIZE && font.size != 0 {
            let mut size = " at ".to_owned();
            write_scaled(&mut size, font.size, "pt");
            out.write_str(&size)?;
        }
        Ok(())
    }

    pub(crate) fn scan_font(&mut self) -> Run<u32> {
        let token = self.next_nonblank()?;
        match token.map(|token| self.cmd(token)) {
            Some(Cmd::Font(font)) => return Ok(font),
            Some(Cmd::Primitive(Primitive::Assign(Assign::Font))) => {
                return Ok(self.current_font());
            }
            Some(Cmd::Primitive(Primitive::MathFont(size))) => {
                let index = self.scan_family(size)?;
                return Ok(self.vars.scalar(Scalars::MathFont, index) as u32);
            }
            _ => {}
        }
        self.report_token(Problem::MissingFont, token)?;
        self.back_some(token)?;
        Ok(NULL_FONT)
    }

    pub(crate) fn scan_family(&mut self, size: MathFont) -> Run<u32> {
        let family = self.scan_range(MAX_FAMILY, Problem::BadCode)?;
        Ok(size as u32 * (MAX_FAMILY as u32 + 1) + family)
    }

    pub(crate) fn font_dimen(&self, font: u32, parameter: i32) -> i32 {
        usize::try_from(parameter)
            .ok()
            .and_then(|number| self.fonts[font as usize].dimens.get(number.checked_sub(1)?))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn check_font_dimen(&mut self, parameter: i32) -> Run<bool> {
        let valid = (1..=MAX_FONT_DIMEN).contains(&parameter);
        if !valid {
            self.report(Problem::BadCode, parameter.to_string())?;
        }
        Ok(valid)
    }

    pub(crate) fn assign_font_dimen(&mut self) -> Run<()> {
        let parameter = self.scan_int()?;
        let font = self.scan_font()?;
        let valid = self.check_font_dimen(parameter)?;
        self.skip_equals()?;
        let size = self.scan_dimen()?;
        if !valid {
            return Ok(());
        }
        let count = parameter as usize;
        let known = self.fonts[font as usize].dimens.len();
        if known < count {
            self.charge(count - known)?;
            self.fonts[font as usize].dimens.grow_to(count, || 0)?;
        }
        self.fonts[font as usize].dimens[count - 1] = size;
        Ok(())
    }

    pub(crate) fn assign_font_char(&mut self, assign: Assign) -> Run<()> {
        let font = self.scan_font()? as usize;
        self.skip_equals()?;
        let code = self.scan_int()?;
        if assign == Assign::HyphenChar {
            self.fonts[font].hyphen_char = code;
        } else {
            self.fonts[font].skew_char = code;
        }
        Ok(())
    }

    pub(crate) fn assign_math_font(&mut self, size: MathFont, global: bool) -> Run<()> {
        let index = self.scan_family(size)?;
        self.skip_equals()?;
        let font = self.scan_font()?;
        self.vars
            .set_scalar(Scalars::MathFont, index, font as i32, global)
    }

    pub(crate) fn define_font(&mut self, global: bool) -> Run<()> {
        let name = self.scan_target()?;
        self.define(name, Cmd::Font(NULL_FONT), global)?;
        self.skip_equals()?;
        let file = self.scan_file_name()?;
        let size = if self.keyword("at")? {
            let size = self.scan_dimen()?;
            if size <= 0 {
                self.report(Problem::BadCode, "font size")?;
                ASSUMED_DESIGN_SIZE
            } else {
                size
            }
        } else if self.keyword("scaled")? {
            let scale = self.scan_range(32_768, Problem::BadCode)?;
            (i64::from(ASSUMED_DESIGN_SIZE) * i64::from(scale) / 1000) as i32
        } else {
            ASSUMED_DESIGN_SIZE
        };
        if file.is_empty() {
            return self.report(Problem::FileNotFound, "font");
        }
        self.charge(self.fonts.len() * (1 + file.len() / BYTES_PER_STEP))?;
        let known = self
            .fonts
            .iter()
            .position(|font| *font.name == *file && font.size == size);
        let font = match known {
            Some(font) => font,
            None if self.fonts.len() >= MAX_FONTS => {
                return self.report(Problem::NotAllowed, "font");
            }
            None => {
                self.meter.keep(file.len())?;
                let mut dimens = MeteredVec::new(&self.meter);
                for share in TEXT_DIMENS {
                    dimens.push(((i64::from(size) * share) >> 20) as i32)?;
                }
                self.fonts.push(Font {
                    name: file.into(),
                    size,
                    identifier: Token::name(name),
                    hyphen_char: self.vars.int(IntParam::DefaultHyphenChar),
                    skew_char: self.vars.int(IntParam::DefaultSkewChar),
                    dimens,
                })?;
                self.fonts.len() - 1
            }
        };
        self.define(name, Cmd::Font(font as u32), global)
    }
}
