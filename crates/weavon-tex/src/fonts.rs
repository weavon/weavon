use std::fmt::{self, Write};
use std::rc::Rc;

use crate::budget::{Meter, MeteredVec};
use crate::engine::{Cmd, Engine, Run};
use crate::error::Problem;
use crate::files::BYTES_PER_STEP;
use crate::format::{FormatError, Formatted, Reader, Stored, Writer};
use crate::node::Glyph;
use crate::primitives::{Assign, Expand, IntParam, MathFont, Primitive};
use crate::scaled::{Glue, Scaled, write_scaled};
use crate::store::Scalars;
use crate::tfm::{CharInfo, FontSize, MAX_FONT_SIZE, Metrics};
use crate::token::Name;

/// The index of `\nullfont` in [`Engine::fonts`].
pub(crate) const NULL_FONT: u32 = 0;

const MAX_FAMILY: i32 = 15;

pub(crate) const MAX_FONTS: usize = 10_000;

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

/// A font that the characters of a page use.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontInfo {
    /// The name of the font metrics file without its extension.
    pub name: Rc<str>,
    /// The size at which the program uses the font.
    pub size: Scaled,
    /// The size for which the font is made.
    pub design_size: Scaled,
}

#[derive(Debug)]
pub(crate) struct Font {
    pub(crate) name: Rc<str>,
    /// The name that `\the` gives for the font.
    pub(crate) identifier: Name,
    pub(crate) hyphen_char: i32,
    pub(crate) skew_char: i32,
    pub(crate) dimens: MeteredVec<Scaled>,
    pub(crate) metrics: Metrics,
    /// The TFM file, for a format and for a copy of the font.
    file: MeteredVec<u8>,
    /// The space that `\letterspacefont` adds to each character. A half of it
    /// is before the character.
    pub(crate) spacing: Scaled,
    /// The end of the name of a font with such a space, for example `+50ls`.
    suffix: Box<str>,
    has_ligatures: bool,
}

impl Font {
    pub(crate) fn null(meter: &Meter) -> Run<Font> {
        let mut dimens = MeteredVec::new(meter);
        dimens.grow_to(7, || Scaled::ZERO)?;
        Ok(Font {
            name: "nullfont".into(),
            identifier: Name::INACCESSIBLE,
            hyphen_char: i32::from(b'-'),
            skew_char: -1,
            dimens,
            metrics: Metrics::empty(meter),
            file: MeteredVec::new(meter),
            spacing: Scaled::ZERO,
            suffix: "".into(),
            has_ligatures: true,
        })
    }

    pub(crate) fn info(&self) -> FontInfo {
        FontInfo {
            name: self.name.clone(),
            size: self.metrics.size,
            design_size: self.metrics.design_size,
        }
    }

    pub(crate) fn remove_ligatures(&mut self) {
        self.has_ligatures = false;
        self.metrics.remove_ligatures();
    }

    fn write_name(&self, out: &mut impl Write) -> fmt::Result {
        out.write_str(&self.name)?;
        out.write_str(&self.suffix)
    }

    fn add_spacing(&mut self, spacing: Scaled) {
        self.spacing = spacing;
        self.metrics.widen(spacing);
    }

    pub(crate) fn save(&self, out: &mut Writer) -> Formatted<()> {
        out.text(self.name.as_bytes())?;
        self.identifier.save(out)?;
        self.hyphen_char.save(out)?;
        self.skew_char.save(out)?;
        out.text(&self.file)?;
        self.metrics.size.save(out)?;
        self.spacing.save(out)?;
        out.text(self.suffix.as_bytes())?;
        self.has_ligatures.save(out)?;
        out.count(self.dimens.len())?;
        self.dimens.iter().try_for_each(|size| size.save(out))
    }

    pub(crate) fn load(input: &mut Reader<'_>, number: usize) -> Formatted<Font> {
        let meter = input.meter.clone();
        let mut font = Font::null(&meter)?;
        let name = input.text()?;
        meter.keep(name.len())?;
        font.name = name.into();
        font.identifier = Name::load(input)?;
        font.hyphen_char = i32::load(input)?;
        font.skew_char = i32::load(input)?;
        font.file.extend_from_slice(input.bytes()?)?;
        let size = Scaled::load(input)?;
        if number != NULL_FONT as usize {
            let read = Metrics::read(&font.file, FontSize::At(size), &meter)?;
            (font.metrics, _) = read.ok_or(FormatError::Damaged)?;
        }
        font.add_spacing(Scaled::load(input)?);
        let suffix = input.text()?;
        meter.keep(suffix.len())?;
        font.suffix = suffix.into();
        if !bool::load(input)? {
            font.remove_ligatures();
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
            is_new: true,
            ..Glue::default()
        }
    }
}

pub(crate) fn family_index(size: MathFont, family: u32) -> u32 {
    size as u32 * (MAX_FAMILY as u32 + 1) + family
}

pub(crate) fn font_code(font: u32, code: u32) -> u32 {
    (font << 8) + code
}

impl Engine<'_> {
    /// The font with the number of an [`Item::Glyph`](crate::Item::Glyph).
    pub fn font_info(&self, font: u16) -> Option<FontInfo> {
        self.fonts.get(usize::from(font)).map(Font::info)
    }

    pub(crate) fn current_font(&self) -> u32 {
        self.vars.scalar(Scalars::CurrentFont, 0) as u32
    }

    pub(crate) fn write_font_name(&self, out: &mut impl Write, font: u32) -> fmt::Result {
        let font = &self.fonts[font as usize];
        font.write_name(out)?;
        if font.metrics.size != font.metrics.design_size {
            let mut size = " at ".to_owned();
            write_scaled(&mut size, font.metrics.size.0, "pt");
            out.write_str(&size)?;
        }
        Ok(())
    }

    pub(crate) fn push_font_text(&mut self, code: Expand, font: u32) -> Run<()> {
        let mut text = String::new();
        if code == Expand::FontSize {
            write_scaled(&mut text, self.fonts[font as usize].metrics.size.0, "pt");
        } else {
            let _ = self.write_font_name(&mut text, font);
        }
        self.push_string(&text)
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
        self.name_font(font, name)?;
        self.define(name, Cmd::Font(font as u32), global)
    }

    /// Makes `name` the name that `\the` and `\showbox` give for a font.
    pub(crate) fn name_font(&mut self, font: usize, name: Name) -> Run<()> {
        if self.fonts[font].identifier == Name::INACCESSIBLE {
            let identifier = self.names.add_font()?;
            self.fonts[font].identifier = identifier;
            self.define(identifier, Cmd::Font(font as u32), true)?;
        }
        self.names.set_font_text(self.fonts[font].identifier, name);
        Ok(())
    }

    /// Reads the metrics of a font. A font that the engine cannot read is
    /// `\nullfont`.
    fn load_font(&mut self, file: &str, size: FontSize) -> Run<usize> {
        if self.fonts.len() >= MAX_FONTS {
            self.report(Problem::NotAllowed, "font")?;
            return Ok(NULL_FONT as usize);
        }
        let Some((_, bytes)) = self.read_host_file(file, ".tfm")? else {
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
            identifier: Name::INACCESSIBLE,
            hyphen_char: self.vars.int(IntParam::DefaultHyphenChar),
            skew_char: self.vars.int(IntParam::DefaultSkewChar),
            dimens,
            metrics,
            file: content,
            spacing: Scaled::ZERO,
            suffix: "".into(),
            has_ligatures: true,
        })?;
        Ok(self.fonts.len() - 1)
    }

    /// Defines a name as a copy of a font. `spacing` is the space around each
    /// character, in thousandths of an em. A copy with a space has the
    /// parameters of the file, and a copy with no space has those of the font.
    pub(crate) fn define_copy(
        &mut self,
        name: Name,
        font: u32,
        spacing: Option<i32>,
        global: bool,
    ) -> Run<()> {
        let has_copy = font != NULL_FONT
            && self.fonts.len() < MAX_FONTS
            && self.fonts[font as usize].spacing == Scaled::ZERO;
        if !has_copy {
            self.report(Problem::NotAllowed, "font")?;
            return self.define(name, Cmd::Font(font), global);
        }
        self.charge(self.fonts[font as usize].file.len() / size_of::<Scaled>())?;
        let old = &self.fonts[font as usize];
        let size = FontSize::At(old.metrics.size);
        let Some((metrics, dimens)) = Metrics::read(&old.file, size, &self.meter)? else {
            return Ok(());
        };
        let mut file = MeteredVec::new(&self.meter);
        file.extend_from_slice(&old.file)?;
        let mut copy = Font {
            name: old.name.clone(),
            identifier: Name::INACCESSIBLE,
            hyphen_char: self.vars.int(IntParam::DefaultHyphenChar),
            skew_char: self.vars.int(IntParam::DefaultSkewChar),
            dimens,
            metrics,
            file,
            spacing: Scaled::ZERO,
            suffix: "".into(),
            has_ligatures: true,
        };
        match spacing {
            Some(thousandths) => {
                let thousandths = thousandths.clamp(-1000, 1000);
                let quad = old.text_dimen(FontDimen::Quad);
                copy.suffix = format!("{thousandths:+}ls").into();
                copy.add_spacing(quad.thousandths(thousandths));
            }
            None => {
                copy.hyphen_char = old.hyphen_char;
                copy.skew_char = old.skew_char;
                copy.dimens.truncate(0);
                copy.dimens.extend_from_slice(&old.dimens)?;
                if !old.has_ligatures {
                    copy.remove_ligatures();
                }
            }
        }
        self.meter.keep(copy.name.len() + copy.suffix.len())?;
        let font = self.fonts.len();
        self.fonts.push(copy)?;
        self.name_font(font, name)?;
        self.define(name, Cmd::Font(font as u32), global)
    }

    pub(crate) fn report_missing_char(&mut self, font: u16, code: u32) -> Run<()> {
        if self.vars.int(IntParam::TracingLostChars) <= 0 {
            return Ok(());
        }
        let mut text = self.empty_output();
        self.write_paid(&mut text, |engine, out| {
            let ch = char::from_u32(code).unwrap_or('\0');
            write!(out, "Missing character: There is no {ch} in font ")?;
            engine.font(font).write_name(out)?;
            out.write_char('!')
        })?;
        self.add_message(text.into_string())
    }
}
