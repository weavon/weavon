use std::fmt::{self, Write};
use std::rc::Rc;

use crate::budget::{Meter, MeteredVec};
use crate::engine::{Cmd, Engine, Run};
use crate::error::Problem;
use crate::files::BYTES_PER_STEP;
use crate::format::{FormatError, Formatted, Reader, Stored, Writer, require};
use crate::node::Glyph;
use crate::primitives::{Assign, IntParam, MathFont, Primitive};
use crate::scaled::{Glue, Scaled, write_scaled};
use crate::store::Scalars;
use crate::tfm::{CharInfo, FontSize, MAX_FONT_SIZE, Metrics};
use crate::token::{Name, Token};

/// The index of `\nullfont` in [`Engine::fonts`].
pub(crate) const NULL_FONT: u32 = 0;

const MAX_FAMILY: i32 = 15;

const MAX_FONTS: usize = 10_000;

const TEN_POINTS: Scaled = Scaled(10 << 16);

/// The parameters of a text font, from the TeXbook, appendix F.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FontDimen {
    Slant = 1,
    Space,
    SpaceStretch,
    SpaceShrink,
    XHeight,
    Quad,
    ExtraSpace,
}

/// A font that the characters of a [`Page`](crate::Page) use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontInfo<'a> {
    /// The name of the font metrics file without its extension.
    pub name: &'a str,
    /// The size at which the program uses the font.
    pub size: Scaled,
    /// The size for which the font is made.
    pub design_size: Scaled,
}

#[derive(Debug)]
pub(crate) struct Font {
    pub(crate) name: Box<str>,
    pub(crate) identifier: Token,
    pub(crate) hyphen_char: i32,
    pub(crate) skew_char: i32,
    pub(crate) dimens: MeteredVec<Scaled>,
    pub(crate) metrics: Metrics,
    /// The TFM file, for a format.
    file: MeteredVec<u8>,
}

impl Font {
    pub(crate) fn null(meter: &Meter) -> Run<Font> {
        let mut dimens = MeteredVec::new(meter);
        dimens.grow_to(7, || Scaled::ZERO)?;
        Ok(Font {
            name: "nullfont".into(),
            identifier: Token::name(Name::INACCESSIBLE),
            hyphen_char: i32::from(b'-'),
            skew_char: -1,
            dimens,
            metrics: Metrics::empty(meter),
            file: MeteredVec::new(meter),
        })
    }

    pub(crate) fn save(&self, out: &mut Writer) -> Formatted<()> {
        out.text(self.name.as_bytes())?;
        self.identifier.save(out)?;
        self.hyphen_char.save(out)?;
        self.skew_char.save(out)?;
        out.text(&self.file)?;
        self.metrics.size.save(out)?;
        out.count(self.dimens.len())?;
        self.dimens.iter().try_for_each(|size| size.save(out))
    }

    /// Reads the font with this number of a format.
    pub(crate) fn load(input: &mut Reader<'_>, number: usize) -> Formatted<Font> {
        let meter = input.meter.clone();
        let name = Rc::<str>::load(input)?;
        meter.keep(name.len())?;
        let mut font = Font::null(&meter)?;
        font.name = (*name).into();
        font.identifier = Token::load(input)?;
        require(font.identifier.as_name().is_some())?;
        font.hyphen_char = i32::load(input)?;
        font.skew_char = i32::load(input)?;
        font.file.extend_from_slice(input.text()?)?;
        let size = Scaled::load(input)?;
        if number != NULL_FONT as usize {
            let read = Metrics::read(&font.file, FontSize::At(size), &meter)?;
            (font.metrics, _) = read.ok_or(FormatError::Damaged)?;
        }
        font.dimens.truncate(0);
        for _ in 0..input.count()? {
            font.dimens.push(Scaled::load(input)?)?;
        }
        Ok(font)
    }

    pub(crate) fn dimen(&self, parameter: usize) -> Scaled {
        let size = self.dimens.get(parameter.wrapping_sub(1));
        size.copied().unwrap_or_default()
    }

    pub(crate) fn text_dimen(&self, parameter: FontDimen) -> Scaled {
        self.dimen(parameter as usize)
    }

    /// The glue of a space, from the TeXbook, chapter 12.
    pub(crate) fn space(&self) -> Glue {
        Glue {
            width: self.text_dimen(FontDimen::Space),
            stretch: self.text_dimen(FontDimen::SpaceStretch),
            shrink: self.text_dimen(FontDimen::SpaceShrink),
            ..Glue::default()
        }
    }
}

/// The index of the font of a family in [`Scalars::MathFont`].
pub(crate) fn family_index(size: MathFont, family: u32) -> u32 {
    size as u32 * (MAX_FAMILY as u32 + 1) + family
}

impl Engine<'_> {
    /// The font with the number of an [`Item::Glyph`](crate::Item::Glyph).
    pub fn font_info(&self, font: u16) -> Option<FontInfo<'_>> {
        let font = self.fonts.get(usize::from(font))?;
        Some(FontInfo {
            name: &font.name,
            size: font.metrics.size,
            design_size: font.metrics.design_size,
        })
    }

    pub(crate) fn current_font(&self) -> u32 {
        self.vars.scalar(Scalars::CurrentFont, 0) as u32
    }

    pub(crate) fn write_font_name(&self, out: &mut impl Write, font: u32) -> fmt::Result {
        let font = &self.fonts[font as usize];
        out.write_str(&font.name)?;
        if font.metrics.size != font.metrics.design_size {
            let mut size = " at ".to_owned();
            write_scaled(&mut size, font.metrics.size.0, "pt");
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
        Ok(family_index(size, family))
    }

    pub(crate) fn font(&self, font: u16) -> &Font {
        &self.fonts[usize::from(font)]
    }

    pub(crate) fn char_info(&self, glyph: Glyph) -> CharInfo {
        let info = self.font(glyph.font).metrics.char(glyph.code);
        info.unwrap_or(CharInfo::NONE)
    }

    /// Finds the index of a parameter. As in TeX, only the font that loaded
    /// last can get more parameters.
    pub(crate) fn font_dimen_index(&mut self, parameter: i32, font: u32) -> Run<Option<usize>> {
        let font = font as usize;
        let known = self.fonts[font].dimens.len();
        let count = usize::try_from(parameter).unwrap_or(0);
        if count == 0 || count > known && font + 1 < self.fonts.len() {
            self.report(Problem::BadCode, parameter.to_string())?;
            return Ok(None);
        }
        if count > known {
            self.charge(count - known)?;
            self.fonts[font].dimens.grow_to(count, || Scaled::ZERO)?;
        }
        Ok(Some(count - 1))
    }

    pub(crate) fn assign_font_dimen(&mut self) -> Run<()> {
        let parameter = self.scan_int()?;
        let font = self.scan_font()?;
        let index = self.font_dimen_index(parameter, font)?;
        self.skip_equals()?;
        let size = self.scan_dimen()?;
        if let Some(index) = index {
            self.fonts[font as usize].dimens[index] = Scaled(size);
        }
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
            let size = Scaled(self.scan_dimen()?);
            FontSize::At(if (1..MAX_FONT_SIZE).contains(&size.0) {
                size
            } else {
                self.report(Problem::BadCode, "font size")?;
                TEN_POINTS
            })
        } else if self.keyword("scaled")? {
            let scale = self.scan_int()?;
            FontSize::Scaled(if (1..=32_768).contains(&scale) {
                scale
            } else {
                self.report(Problem::BadMagnification, scale.to_string())?;
                1000
            })
        } else {
            FontSize::Scaled(1000)
        };
        self.charge(self.fonts.len() * (1 + file.len() / BYTES_PER_STEP))?;
        let known = self.fonts.iter().skip(1).position(|font| {
            *font.name == *file
                && font.metrics.size
                    == match size {
                        FontSize::At(size) => size,
                        FontSize::Scaled(scale) => font.metrics.design_size.ratio(scale, 1000),
                    }
        });
        let font = match known {
            Some(font) => font + 1,
            None => self.load_font(&file, size)?,
        };
        self.fonts[font].identifier = Token::name(name);
        self.define(name, Cmd::Font(font as u32), global)
    }

    /// Reads the metrics of a font. A font that the engine cannot read is
    /// `\nullfont`.
    fn load_font(&mut self, file: &str, size: FontSize) -> Run<usize> {
        if self.fonts.len() >= MAX_FONTS {
            self.report(Problem::NotAllowed, "font")?;
            return Ok(NULL_FONT as usize);
        }
        let Some(bytes) = self.read_host_file(&format!("{file}.tfm"))? else {
            self.report(Problem::FileNotFound, file)?;
            return Ok(NULL_FONT as usize);
        };
        self.charge(bytes.len() / size_of::<Scaled>())?;
        let Some((metrics, dimens)) = Metrics::read(&bytes, size, &self.meter)? else {
            self.report(Problem::BadFont, file)?;
            return Ok(NULL_FONT as usize);
        };
        self.meter.keep(file.len())?;
        let mut content = MeteredVec::new(&self.meter);
        content.extend_from_slice(&bytes)?;
        self.fonts.push(Font {
            name: file.into(),
            identifier: Token::name(Name::INACCESSIBLE),
            hyphen_char: self.vars.int(IntParam::DefaultHyphenChar),
            skew_char: self.vars.int(IntParam::DefaultSkewChar),
            dimens,
            metrics,
            file: content,
        })?;
        Ok(self.fonts.len() - 1)
    }

    pub(crate) fn report_missing_char(&mut self, font: u16, code: u32) -> Run<()> {
        if self.vars.int(IntParam::TracingLostChars) <= 0 {
            return Ok(());
        }
        let mut text = self.empty_output();
        self.write_paid(&mut text, |engine, out| {
            let ch = char::from_u32(code).unwrap_or('\0');
            write!(out, "Missing character: There is no {ch} in font ")?;
            out.write_str(&engine.font(font).name)?;
            out.write_char('!')
        })?;
        self.add_message(text.into_string())
    }
}
