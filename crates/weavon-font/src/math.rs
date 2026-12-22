use crate::error::FontError;
use crate::face::{Face, GlyphId, tag};
use crate::otl::coverage_index;
use crate::reader::{i16_at, slice, tail, u16_at};

/// The size of a `MathValueRecord`: a value and the offset of a device table.
const VALUE_RECORD: usize = 4;

struct ConstantReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl ConstantReader<'_> {
    fn percent(&mut self) -> Option<i16> {
        let v = i16_at(self.data, self.pos)?;
        self.pos += 2;
        Some(v)
    }

    fn height(&mut self) -> Option<u16> {
        let v = u16_at(self.data, self.pos)?;
        self.pos += 2;
        Some(v)
    }

    fn value(&mut self) -> Option<i16> {
        let record = slice(self.data, self.pos, VALUE_RECORD)?;
        self.pos += VALUE_RECORD;
        i16_at(record, 0)
    }
}

macro_rules! math_constants {
    ($($(#[$doc:meta])* $field:ident: $ty:ty = $read:ident,)*) => {
        /// The layout constants of a math font (`MathConstants`).
        ///
        /// A field with `percent` in its name is a whole percentage. All other
        /// values are in font units.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct MathConstants {
            $($(#[$doc])* pub $field: $ty,)*
        }

        impl MathConstants {
            fn parse(data: &[u8]) -> Option<Self> {
                let mut reader = ConstantReader { data, pos: 0 };
                Some(Self { $($field: reader.$read()?,)* })
            }
        }
    };
}

math_constants! {
    /// The size of a superscript or subscript, in percent of the base size.
    script_percent_scale_down: i16 = percent,
    /// The size of a script on a script, in percent of the base size.
    script_script_percent_scale_down: i16 = percent,
    /// The height from which a delimited expression is a formula of its own.
    delimited_sub_formula_min_height: u16 = height,
    /// The minimum height of a large operator in display style.
    display_operator_min_height: u16 = height,
    /// The white space between two formulas.
    math_leading: i16 = value,
    /// The height of the math axis above the baseline.
    axis_height: i16 = value,
    /// The height up to which a base does not raise its accent.
    accent_base_height: i16 = value,
    /// The height from which a base needs a flat accent.
    flattened_accent_base_height: i16 = value,
    /// The normal distance that a subscript moves down.
    subscript_shift_down: i16 = value,
    /// The maximum height of the top of a subscript.
    subscript_top_max: i16 = value,
    /// The minimum distance of a subscript baseline below the base.
    subscript_baseline_drop_min: i16 = value,
    /// The normal distance that a superscript moves up.
    superscript_shift_up: i16 = value,
    /// The distance that a superscript moves up in cramped style.
    superscript_shift_up_cramped: i16 = value,
    /// The minimum height of the bottom of a superscript.
    superscript_bottom_min: i16 = value,
    /// The maximum distance of a superscript baseline below the base top.
    superscript_baseline_drop_max: i16 = value,
    /// The minimum gap between a superscript and a subscript.
    sub_superscript_gap_min: i16 = value,
    /// The maximum height of the bottom of a superscript above a subscript.
    superscript_bottom_max_with_subscript: i16 = value,
    /// The white space after a script.
    space_after_script: i16 = value,
    /// The minimum gap between an operator and its upper limit.
    upper_limit_gap_min: i16 = value,
    /// The minimum height of an upper limit baseline above the operator.
    upper_limit_baseline_rise_min: i16 = value,
    /// The minimum gap between an operator and its lower limit.
    lower_limit_gap_min: i16 = value,
    /// The minimum distance of a lower limit baseline below the operator.
    lower_limit_baseline_drop_min: i16 = value,
    /// The distance that the top of a stack moves up.
    stack_top_shift_up: i16 = value,
    /// The distance that the top of a stack moves up in display style.
    stack_top_display_style_shift_up: i16 = value,
    /// The distance that the bottom of a stack moves down.
    stack_bottom_shift_down: i16 = value,
    /// The distance that the bottom of a stack moves down in display style.
    stack_bottom_display_style_shift_down: i16 = value,
    /// The minimum gap between the two parts of a stack.
    stack_gap_min: i16 = value,
    /// The minimum gap between the two parts of a stack in display style.
    stack_display_style_gap_min: i16 = value,
    /// The distance that the part above a stretched glyph moves up.
    stretch_stack_top_shift_up: i16 = value,
    /// The distance that the part below a stretched glyph moves down.
    stretch_stack_bottom_shift_down: i16 = value,
    /// The minimum gap between a stretched glyph and the part above it.
    stretch_stack_gap_above_min: i16 = value,
    /// The minimum gap between a stretched glyph and the part below it.
    stretch_stack_gap_below_min: i16 = value,
    /// The distance that a numerator moves up.
    fraction_numerator_shift_up: i16 = value,
    /// The distance that a numerator moves up in display style.
    fraction_numerator_display_style_shift_up: i16 = value,
    /// The distance that a denominator moves down.
    fraction_denominator_shift_down: i16 = value,
    /// The distance that a denominator moves down in display style.
    fraction_denominator_display_style_shift_down: i16 = value,
    /// The minimum gap between a numerator and the fraction bar.
    fraction_numerator_gap_min: i16 = value,
    /// The minimum gap above the fraction bar in display style.
    fraction_num_display_style_gap_min: i16 = value,
    /// The thickness of the fraction bar.
    fraction_rule_thickness: i16 = value,
    /// The minimum gap between the fraction bar and a denominator.
    fraction_denominator_gap_min: i16 = value,
    /// The minimum gap below the fraction bar in display style.
    fraction_denom_display_style_gap_min: i16 = value,
    /// The horizontal gap in a skewed fraction.
    skewed_fraction_horizontal_gap: i16 = value,
    /// The vertical gap in a skewed fraction.
    skewed_fraction_vertical_gap: i16 = value,
    /// The gap between a base and the bar over it.
    overbar_vertical_gap: i16 = value,
    /// The thickness of a bar over a base.
    overbar_rule_thickness: i16 = value,
    /// The white space above a bar over a base.
    overbar_extra_ascender: i16 = value,
    /// The gap between a base and the bar below it.
    underbar_vertical_gap: i16 = value,
    /// The thickness of a bar below a base.
    underbar_rule_thickness: i16 = value,
    /// The white space below a bar below a base.
    underbar_extra_descender: i16 = value,
    /// The gap between a radicand and the bar of the radical.
    radical_vertical_gap: i16 = value,
    /// The gap between a radicand and the bar in display style.
    radical_display_style_vertical_gap: i16 = value,
    /// The thickness of the bar of a radical.
    radical_rule_thickness: i16 = value,
    /// The white space above a radical.
    radical_extra_ascender: i16 = value,
    /// The horizontal space before the degree of a radical.
    radical_kern_before_degree: i16 = value,
    /// The horizontal space after the degree of a radical. The value is
    /// negative in most fonts.
    radical_kern_after_degree: i16 = value,
    /// The height of the bottom of the degree, in percent of the height of
    /// the radical sign.
    radical_degree_bottom_raise_percent: i16 = percent,
}

/// A corner of a glyph, for [`MathTable::kern`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MathCorner {
    /// The corner for a superscript after the glyph.
    TopRight,
    /// The corner for a base before the glyph, when the glyph is a subscript.
    TopLeft,
    /// The corner for a subscript after the glyph.
    BottomRight,
    /// The corner for a base before the glyph, when the glyph is a
    /// superscript.
    BottomLeft,
}

/// The direction in which a glyph grows, for [`MathTable::construction`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MathStretch {
    /// The glyph gets taller, for example a parenthesis.
    Vertical,
    /// The glyph gets wider, for example an arrow.
    Horizontal,
}

/// The `MATH` table of a font. The values do not include the device tables,
/// which adjust a value for one screen resolution.
#[derive(Clone, Copy, Debug)]
pub struct MathTable<'a> {
    constants: Option<MathConstants>,
    glyph_info: &'a [u8],
    variants: &'a [u8],
}

fn subtable(data: &[u8], field: usize) -> Option<&[u8]> {
    match u16_at(data, field)? {
        0 => None,
        offset => tail(data, usize::from(offset)),
    }
}

fn covered_value(table: &[u8], glyph: GlyphId) -> Option<i16> {
    let index = coverage_index(subtable(table, 0)?, glyph.0)?;
    if index >= usize::from(u16_at(table, 2)?) {
        return None;
    }
    i16_at(table, 4 + VALUE_RECORD * index)
}

impl<'a> Face<'a> {
    /// Returns the `MATH` table, or `None` when the font has no such table.
    ///
    /// # Errors
    ///
    /// Returns an error when the version is not 1, or when the header or the
    /// constants end before their declared end.
    pub fn math(&self) -> Result<Option<MathTable<'a>>, FontError> {
        let Some(data) = self.find_table(tag::MATH) else {
            return Ok(None);
        };
        let truncated = || FontError::Truncated(tag::MATH);
        if u16_at(data, 0).ok_or_else(truncated)? != 1 {
            return Err(FontError::BadTable {
                tag: tag::MATH,
                reason: "the major version is not 1",
            });
        }
        let section = |field: usize| match u16_at(data, field) {
            Some(0) => Ok(None),
            Some(offset) => tail(data, usize::from(offset))
                .ok_or_else(truncated)
                .map(Some),
            None => Err(truncated()),
        };
        Ok(Some(MathTable {
            constants: section(4)?
                .map(|d| MathConstants::parse(d).ok_or_else(truncated))
                .transpose()?,
            glyph_info: section(6)?.unwrap_or_default(),
            variants: section(8)?.unwrap_or_default(),
        }))
    }
}

impl<'a> MathTable<'a> {
    /// Returns the layout constants, or `None` when the table has none.
    pub fn constants(&self) -> Option<&MathConstants> {
        self.constants.as_ref()
    }

    /// Returns the italics correction of `glyph`.
    pub fn italics_correction(&self, glyph: GlyphId) -> Option<i16> {
        covered_value(subtable(self.glyph_info, 0)?, glyph)
    }

    /// Returns the x position on `glyph` for the center of an accent.
    pub fn top_accent_attachment(&self, glyph: GlyphId) -> Option<i16> {
        covered_value(subtable(self.glyph_info, 2)?, glyph)
    }

    /// Returns true when scripts attach to the ink box of `glyph`, because
    /// the glyph is a tall form such as a large parenthesis.
    pub fn is_extended_shape(&self, glyph: GlyphId) -> bool {
        subtable(self.glyph_info, 4).is_some_and(|cov| coverage_index(cov, glyph.0).is_some())
    }

    /// Returns the kerning of one corner of `glyph`.
    pub fn kern(&self, glyph: GlyphId, corner: MathCorner) -> Option<MathKern<'a>> {
        let info = subtable(self.glyph_info, 6)?;
        let index = coverage_index(subtable(info, 0)?, glyph.0)?;
        if index >= usize::from(u16_at(info, 2)?) {
            return None;
        }
        let corner = match corner {
            MathCorner::TopRight => 0,
            MathCorner::TopLeft => 2,
            MathCorner::BottomRight => 4,
            MathCorner::BottomLeft => 6,
        };
        let table = subtable(info, 4 + 8 * index + corner)?;
        let count = usize::from(u16_at(table, 0)?);
        Some(MathKern {
            heights: slice(table, 2, VALUE_RECORD * count)?,
            values: slice(table, 2 + VALUE_RECORD * count, VALUE_RECORD * (count + 1))?,
        })
    }

    /// Returns the minimum overlap of two connected parts of a
    /// [`MathAssembly`].
    pub fn min_connector_overlap(&self) -> u16 {
        u16_at(self.variants, 0).unwrap_or(0)
    }

    /// Returns the taller or wider forms of `glyph`, or `None` when the font
    /// has no such forms.
    pub fn construction(
        &self,
        glyph: GlyphId,
        stretch: MathStretch,
    ) -> Option<MathConstruction<'a>> {
        let vertical = usize::from(u16_at(self.variants, 6)?);
        let horizontal = usize::from(u16_at(self.variants, 8)?);
        let (coverage, first, count) = match stretch {
            MathStretch::Vertical => (2, 0, vertical),
            MathStretch::Horizontal => (4, vertical, horizontal),
        };
        let index = coverage_index(subtable(self.variants, coverage)?, glyph.0)?;
        if index >= count {
            return None;
        }
        let table = subtable(self.variants, 10 + 2 * (first + index))?;
        let count = usize::from(u16_at(table, 2)?);
        Some(MathConstruction {
            table,
            variants: slice(table, 4, 4 * count)?,
        })
    }
}

/// The kerning of one corner of a glyph: one value for each range of
/// heights.
#[derive(Clone, Copy, Debug)]
pub struct MathKern<'a> {
    heights: &'a [u8],
    values: &'a [u8],
}

impl MathKern<'_> {
    /// Returns the kerning at `height` above the baseline of the glyph.
    pub fn value_at(&self, height: i32) -> i16 {
        let (heights, _) = self.heights.as_chunks::<VALUE_RECORD>();
        let index = heights.partition_point(|record| {
            i16_at(record, 0).is_some_and(|limit| i32::from(limit) <= height)
        });
        i16_at(self.values, VALUE_RECORD * index).unwrap_or(0)
    }
}

/// The taller or wider forms of one glyph.
#[derive(Clone, Copy, Debug)]
pub struct MathConstruction<'a> {
    table: &'a [u8],
    variants: &'a [u8],
}

/// A complete glyph that is taller or wider than the base glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MathVariant {
    /// The glyph. A damaged font can give a glyph ID that is out of range.
    pub glyph: GlyphId,
    /// The height or width of the glyph.
    pub advance: u16,
}

impl<'a> MathConstruction<'a> {
    /// Returns the complete glyphs, from the smallest to the largest.
    pub fn variants(&self) -> impl ExactSizeIterator<Item = MathVariant> + use<'a> {
        self.variants
            .as_chunks::<4>()
            .0
            .iter()
            .map(|r| MathVariant {
                glyph: GlyphId(u16::from_be_bytes([r[0], r[1]])),
                advance: u16::from_be_bytes([r[2], r[3]]),
            })
    }

    /// Returns the parts that make the glyph at any size, or `None` when the
    /// font has no parts for the glyph.
    pub fn assembly(&self) -> Option<MathAssembly<'a>> {
        let table = subtable(self.table, 0)?;
        let count = usize::from(u16_at(table, 4)?);
        Some(MathAssembly {
            italics_correction: i16_at(table, 0)?,
            parts: slice(table, 6, 10 * count)?,
        })
    }
}

/// The parts that make a tall or wide glyph.
#[derive(Clone, Copy, Debug)]
pub struct MathAssembly<'a> {
    italics_correction: i16,
    parts: &'a [u8],
}

/// One part of a [`MathAssembly`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MathPart {
    /// The glyph. A damaged font can give a glyph ID that is out of range.
    pub glyph: GlyphId,
    /// The length at the start of the part that can overlap the part before.
    pub start_connector: u16,
    /// The length at the end of the part that can overlap the part after.
    pub end_connector: u16,
    /// The full height or width of the part.
    pub full_advance: u16,
    /// True when a layout can leave the part out or repeat it.
    pub is_extender: bool,
}

impl<'a> MathAssembly<'a> {
    /// Returns the italics correction of the assembled glyph.
    pub fn italics_correction(&self) -> i16 {
        self.italics_correction
    }

    /// Returns the parts from bottom to top, or from left to right.
    pub fn parts(&self) -> impl ExactSizeIterator<Item = MathPart> + use<'a> {
        self.parts.as_chunks::<10>().0.iter().map(|r| MathPart {
            glyph: GlyphId(u16::from_be_bytes([r[0], r[1]])),
            start_connector: u16::from_be_bytes([r[2], r[3]]),
            end_connector: u16::from_be_bytes([r[4], r[5]]),
            full_advance: u16::from_be_bytes([r[6], r[7]]),
            is_extender: r[9] & 1 != 0,
        })
    }
}
