//! Text frames, paragraphs and runs.

use super::{Fonts, Sides};
use crate::color::ColorSource;
use crate::geometry::Emu;
use crate::numbering::NumberStyle;
use crate::units::{FontSize, Percent};

/// The text of a shape or a cell (`p:txBody` and `a:txBody`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextBody {
    /// The format of the frame (`a:bodyPr`).
    pub frame: FrameSource,
    /// The style of the shape (`a:lstStyle`).
    pub list_style: TextStyle,
    /// The paragraphs (`a:p`).
    pub paragraphs: Vec<Paragraph>,
}

/// The format of a text frame (`a:bodyPr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameSource {
    /// The inner margins (`lIns`, `tIns`, `rIns` and `bIns`).
    pub insets: Sides<Option<Emu>>,
    /// The vertical place of the text (`anchor`).
    pub anchor: Option<Anchor>,
    /// The text block is in the centre from left to right (`anchorCtr`).
    pub centered: Option<bool>,
    /// The lines wrap at the box (`wrap`).
    pub wrap: Option<bool>,
    /// The direction of the lines (`vert`).
    pub direction: Option<TextDirection>,
    /// The number of text columns (`numCol`).
    pub columns: Option<u32>,
    /// The gap between two text columns (`spcCol`).
    pub column_gap: Option<Emu>,
    /// What changes when the text is larger than the box.
    pub autofit: Option<Autofit>,
}

/// What changes when the text of a box is larger than the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Autofit {
    /// Nothing. The text goes out of the box (`a:noAutofit`).
    #[default]
    NoAutofit,
    /// The text has the scale that the file stores (`a:normAutofit`).
    NormalAutofit {
        /// The scale of each font size (`fontScale`).
        font_scale_pct: Percent,
        /// The part that each line spacing loses (`lnSpcReduction`).
        ln_spc_reduction_pct: Percent,
    },
    /// The box grows (`a:spAutoFit`).
    ShapeAutofit,
}

impl Autofit {
    /// The values of `a:normAutofit`, inside their ranges: a positive scale up to
    /// the original size and a reduction as a fraction of the maximum. `None` is an attribute that the
    /// file does not have.
    pub fn normal(font_scale: Option<Percent>, reduction: Option<Percent>) -> Self {
        Self::NormalAutofit {
            font_scale_pct: font_scale
                .unwrap_or(Percent::FULL)
                .clamp(Percent::new(1000), Percent::FULL),
            ln_spc_reduction_pct: reduction
                .unwrap_or(Percent::ZERO)
                .clamp(Percent::ZERO, Percent::FULL),
        }
    }

    pub(crate) fn normalized(self) -> Self {
        match self {
            Self::NormalAutofit {
                font_scale_pct,
                ln_spc_reduction_pct,
            } => Self::normal(Some(font_scale_pct), Some(ln_spc_reduction_pct)),
            _ => self,
        }
    }

    /// The size at which a font of `size` shows.
    pub fn font_size(self, size: FontSize) -> FontSize {
        match self.normalized() {
            Self::NormalAutofit { font_scale_pct, .. } => size.scaled(font_scale_pct),
            _ => size,
        }
    }

    /// The line spacing that shows for a spacing in percent of a line.
    pub fn line_spacing(self, spacing: Percent) -> Percent {
        match self.normalized() {
            Self::NormalAutofit {
                ln_spc_reduction_pct,
                ..
            } => {
                let kept = Percent::new(100_000 - ln_spc_reduction_pct.get());
                Percent::new(kept.of(spacing.get().into()) as i32)
            }
            _ => spacing,
        }
    }
}

/// The vertical place of a text (`ST_TextAnchoringType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Anchor {
    /// At the top (`t`).
    #[default]
    Top,
    /// In the centre (`ctr`).
    Center,
    /// At the bottom (`b`).
    Bottom,
    /// Spread over the box (`just` and `dist`).
    Spread,
}

/// The direction of the lines of a text (`ST_TextVerticalType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextDirection {
    /// Horizontal lines (`horz`).
    #[default]
    Horizontal,
    /// All text turned 90 degrees clockwise (`vert`).
    TurnedRight,
    /// All text turned 90 degrees counterclockwise (`vert270`).
    TurnedLeft,
    /// Vertical lines from right to left (`eaVert`).
    VerticalRl,
    /// Vertical lines from left to right (`mongolianVert`).
    VerticalLr,
    /// Upright characters below each other (`wordArtVert`).
    Stacked,
    /// The same, with columns from right to left (`wordArtVertRtl`).
    StackedRl,
}

impl TextDirection {
    /// The direction with an `ST_TextVerticalType` name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "horz" => Self::Horizontal,
            "vert" => Self::TurnedRight,
            "vert270" => Self::TurnedLeft,
            "eaVert" => Self::VerticalRl,
            "mongolianVert" => Self::VerticalLr,
            "wordArtVert" => Self::Stacked,
            "wordArtVertRtl" => Self::StackedRl,
            _ => return None,
        })
    }
}

/// The nine levels of a text style, for example `p:bodyStyle`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextStyle {
    /// The format of each level (`a:defPPr`).
    pub all: ParaSource,
    /// The format of each level from 0 to the last one with a format.
    levels: Vec<ParaSource>,
}

impl TextStyle {
    /// Sets the format for a level, 0 to 8 (`a:lvl1pPr` to `a:lvl9pPr`), in place.
    #[inline(never)]
    pub fn set_level(&mut self, level: u8, format: ParaSource) {
        let index = usize::from(level);
        if level <= 8 {
            let count = self.levels.len().max(index + 1);
            self.levels.resize_with(count, ParaSource::default);
            if let Some(slot) = self.levels.get_mut(index) {
                *slot = format;
            }
        }
    }

    /// The style with a format for a level, 0 to 8 (`a:lvl1pPr` to
    /// `a:lvl9pPr`). A larger level changes nothing.
    pub fn with_level(mut self, level: u8, format: ParaSource) -> Self {
        self.set_level(level, format);
        self
    }

    /// The format of a level, or `None` when the style has none.
    pub fn level(&self, level: u8) -> Option<&ParaSource> {
        self.levels.get(usize::from(level))
    }
}

/// A paragraph (`a:p`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Paragraph {
    /// The level, 0 to 8 (`a:pPr/@lvl`).
    pub level: u8,
    /// The format (`a:pPr`).
    pub format: ParaSource,
    /// The runs.
    pub runs: Vec<Run>,
    /// The format of the paragraph mark (`a:endParaRPr`).
    pub end: RunSource,
}

/// The format of a paragraph (`a:pPr` and `a:lvl1pPr`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParaSource {
    /// The left margin (`marL`).
    pub margin_left: Option<Emu>,
    /// The right margin (`marR`).
    pub margin_right: Option<Emu>,
    /// The indent of the first line, negative for a hanging indent
    /// (`indent`).
    pub indent: Option<Emu>,
    /// The alignment (`algn`).
    pub align: Option<Align>,
    /// The text goes from right to left (`rtl`).
    pub rtl: Option<bool>,
    /// The line spacing (`a:lnSpc`).
    pub line: Option<Spacing>,
    /// The space before the paragraph (`a:spcBef`).
    pub before: Option<Spacing>,
    /// The space after the paragraph (`a:spcAft`).
    pub after: Option<Spacing>,
    /// The bullet or the number.
    pub bullet: Option<Bullet>,
    /// The colour of the bullet.
    pub bullet_color: Option<BulletPart<ColorSource>>,
    /// The size of the bullet.
    pub bullet_size: Option<BulletPart<BulletSize>>,
    /// The font of the bullet.
    pub bullet_font: Option<BulletPart<String>>,
    /// The tab stops (`a:tabLst`).
    pub tabs: Option<Vec<Tab>>,
    /// The format of the runs of a style (`a:defRPr`).
    pub run: RunSource,
}

/// A tab stop (`a:tab`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Tab {
    /// The distance from the start of the text area.
    pub at: Emu,
    /// The side of the text that stands at the stop.
    pub align: TabAlign,
}

/// The alignment of the text at a tab stop (`ST_TextTabAlignType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TabAlign {
    /// The text starts at the stop.
    #[default]
    Left,
    /// The middle of the text is at the stop.
    Center,
    /// The text ends at the stop.
    Right,
    /// The decimal point is at the stop.
    Decimal,
}

/// The bullet or the number of a paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bullet {
    /// No bullet (`a:buNone`).
    None,
    /// Characters (`a:buChar`).
    Char(String),
    /// A number (`a:buAutoNum`).
    Number {
        /// The digits and the marks around them (`type`).
        style: NumberStyle,
        /// The first number (`startAt`).
        start: u32,
    },
}

/// A property of a bullet that can come from the text of its paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BulletPart<T> {
    /// The value of the first run (`a:buClrTx`, `a:buSzTx` and `a:buFontTx`).
    OfText,
    /// Its own value.
    Own(T),
}

/// The size of a bullet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulletSize {
    /// A part of the size of the first run (`a:buSzPct`).
    Percent(Percent),
    /// A font size (`a:buSzPts`).
    Points(FontSize),
}

/// The alignment of a paragraph (`ST_TextAlignType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Align {
    /// On the left side (`l`).
    #[default]
    Left,
    /// In the centre (`ctr`).
    Center,
    /// On the right side (`r`).
    Right,
    /// Justified (`just` and `justLow`).
    Justify,
    /// Justified with spaces between characters too (`dist` and `thaiDist`).
    Distribute,
}

/// A line spacing or a space between paragraphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spacing {
    /// A part of a line (`a:spcPct`).
    Percent(Percent),
    /// Hundredths of a point (`a:spcPts`).
    Points(u32),
}

/// A run of a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// The content.
    pub kind: RunKind,
    /// The format (`a:rPr`).
    pub format: RunSource,
}

impl Run {
    /// A run of text with no format of its own.
    pub fn text(text: &str) -> Self {
        Self {
            kind: RunKind::Text(text.to_owned()),
            format: RunSource::default(),
        }
    }
}

/// The content of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunKind {
    /// Text (`a:r`). A tab is the character U+0009.
    Text(String),
    /// A line break (`a:br`).
    LineBreak,
    /// A field (`a:fld`).
    Field {
        /// The kind of the field (`type`).
        kind: FieldKind,
        /// The text that the file stores for the field.
        text: String,
    },
}

/// The kind of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldKind {
    /// The number of the slide (`slidenum`).
    SlideNumber,
    /// A date or a time (`datetime` and `datetime1` to `datetime13`).
    DateTime,
    /// Another field.
    Other,
}

impl FieldKind {
    /// The kind of a field with a value of `a:fld/@type`.
    pub fn from_name(name: &str) -> Self {
        if name == "slidenum" {
            Self::SlideNumber
        } else if name.starts_with("datetime") {
            Self::DateTime
        } else {
            Self::Other
        }
    }
}

/// The format of a run (`a:rPr`, `a:defRPr` and `a:endParaRPr`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunSource {
    /// The font size (`sz`).
    pub size: Option<FontSize>,
    /// Bold text (`b`).
    pub bold: Option<bool>,
    /// Italic text (`i`).
    pub italic: Option<bool>,
    /// The line under the text (`u`).
    pub underline: Option<Underline>,
    /// The line through the text (`strike`).
    pub strike: Option<Strike>,
    /// The capitals (`cap`).
    pub caps: Option<Caps>,
    /// The distance above the line, in parts of the font size (`baseline`).
    pub baseline: Option<Percent>,
    /// The added space between characters, in hundredths of a point (`spc`).
    pub spacing: Option<i32>,
    /// The colour of the text. A gradient fill gives its first colour.
    pub color: Option<ColorSource>,
    /// The colour behind the text (`a:highlight`).
    pub highlight: Option<ColorSource>,
    /// The fonts. `+mj-lt` and the other names with a plus sign are fonts of
    /// the theme.
    pub fonts: Fonts,
    /// The target of a click (`a:hlinkClick`).
    pub link: Option<Link>,
    /// The language (`lang`).
    pub language: Option<String>,
}

/// The target of a hyperlink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// An address outside the deck.
    Url(String),
    /// The index of a slide in [`Deck::slides`](super::Deck::slides).
    Slide(usize),
}

/// The line under a text (`ST_TextUnderlineType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Underline {
    /// No line.
    #[default]
    None,
    /// One line.
    Single,
    /// A line under the words only.
    Words,
    /// Two lines.
    Double,
    /// A thick line.
    Thick,
    /// Dots.
    Dotted,
    /// Dashes, with or without dots.
    Dash,
    /// One or two wavy lines.
    Wave,
}

impl Underline {
    /// The line with an `ST_TextUnderlineType` name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "none" => Self::None,
            "sng" => Self::Single,
            "words" => Self::Words,
            "dbl" => Self::Double,
            "heavy" => Self::Thick,
            "dotted" | "dottedHeavy" => Self::Dotted,
            "dash" | "dashHeavy" | "dashLong" | "dashLongHeavy" | "dotDash" | "dotDashHeavy"
            | "dotDotDash" | "dotDotDashHeavy" => Self::Dash,
            "wavy" | "wavyHeavy" | "wavyDbl" => Self::Wave,
            _ => return None,
        })
    }
}

/// The line through a text (`ST_TextStrikeType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Strike {
    /// No line.
    #[default]
    None,
    /// One line.
    Single,
    /// Two lines.
    Double,
}

/// The capitals of a text (`ST_TextCapsType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Caps {
    /// As typed.
    #[default]
    None,
    /// Small capitals.
    Small,
    /// Capitals.
    All,
}
