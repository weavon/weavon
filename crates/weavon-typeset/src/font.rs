//! The fonts of the layout: the core faces, the optional font
//! packs, the shaping of text and the record of used glyphs.
//!
//! The engine embeds the core faces Arimo Regular, Arimo Bold and Cousine
//! Regular (metric-compatible with Helvetica and Courier). An oblique style
//! is a skew of the text matrix, and a bold style of a face without a bold
//! form is a fill and a stroke of each glyph (`2 Tr`). In native mode, the
//! font packs in `<user data dir>/fonts/` and the font files that the
//! metadata names extend the fallback chain. A font file can be a single
//! TrueType or OpenType font or a collection (`.ttc`, `.otc`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use weavon_ast::walk::{Visitor, query};
use weavon_ast::{Block, Inline, Pandoc, SortCold as _};

use weavon_core::{Context, Diagnostic, PathKind};

use crate::{PdfResult as Result, pdf_err};
use weavon_data::fonts::{FONT_PACKS, FontPackSpec, arimo_bold, arimo_regular, cousine_regular};
use weavon_font::{
    Collection, Direction, EmbeddingMethod, FaceData, FaceStyle, FontError, FontLimits, FontStack,
    GlyphId, GlyphSet, ShapedGlyph, mirror_bidi_char, needs_complex_shaper, normalize_nfc,
    shape_placed,
};

use super::cold_tables::{self, message};
use super::css::FamilyName;
use super::display::{DisplayList, DrawOp, Gap, HiddenGlyph, Origin, RunText, TextObject, TextRun};
use super::font_index;
use super::system_fonts;

mod cascade;
#[cfg(feature = "shaper-harfrust")]
mod complete;
mod loading;
pub(crate) mod office;
mod outlines;
mod packs;
mod pictures;
mod plain;
mod resolve;
mod script;
mod system;
mod text_runs;
mod upright;

pub(crate) use cascade::FamilyId;
use cascade::{FamilyList, StackPair};
pub use loading::ShownText;
use office::SourceFont;
#[cfg(test)]
pub(crate) use packs::font_pack_paths_for_lang;
pub use packs::{FontFile, font_pack_paths};
use packs::{
    LoadedFaces, choose_system_bold_face, choose_system_font, fallback_files,
    primary_pack_matches_class,
};
pub use pictures::{PICTURES_PER_FONT, Picture, Pictures, picture};
pub(crate) use plain::WrittenText;
pub(crate) use script::is_han_run_char;
pub use script::{CjkLang, document_cjk_lang, is_cjk_lang_tag};
use script::{Script, is_format};
pub use system::is_bundled_core_family;
pub use system::resolve_system_font_family;
#[cfg(test)]
use system::style_distance_regular;
use system::{CORE_FACE_COUNT, add_css_family_faces, push_face_keys, read_faces};
pub(crate) use system::{language_score, normalize_font_key};

/// A color as red, green and blue from 0 to 1.
pub type Rgb = [f64; 3];

/// The horizontal skew of synthetic oblique text: tan(12°).
pub(crate) const OBLIQUE: f64 = 0.2125;

/// The largest number of cached word widths.
const MAX_CACHED_WIDTHS: usize = 1 << 16;

/// One of the eight text styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Style {
    Regular,
    Bold,
    Oblique,
    BoldOblique,
    Mono,
    MonoBold,
    MonoOblique,
    MonoBoldOblique,
}

/// A text style, the CJK face that a run of CJK text selected, and the
/// `font-family` list of the text.
///
/// `cjk` is 0 when each character takes the first face of the fallback
/// chain that has it. A different value names a chain of
/// `Fonts::cjk_run_font` that puts one CJK face first, so that a paragraph
/// of Chinese or Japanese text keeps one face. `css` puts the faces of a
/// list ahead of the fallback chain of the style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Font {
    style: Style,
    cjk: u16,
    css: Option<FamilyId>,
}

impl Font {
    /// The regular face of the main family.
    pub const REGULAR: Font = Font::of(Style::Regular);
    /// The bold face of the main family.
    pub const BOLD: Font = Font::of(Style::Bold);
    pub(crate) const OBLIQUE: Font = Font::of(Style::Oblique);
    pub(crate) const BOLD_OBLIQUE: Font = Font::of(Style::BoldOblique);
    /// The regular face of the monospaced family.
    pub const MONO: Font = Font::of(Style::Mono);
    #[cfg(test)]
    pub(crate) const MONO_BOLD: Font = Font::of(Style::MonoBold);

    const fn of(style: Style) -> Font {
        Font {
            style,
            cjk: 0,
            css: None,
        }
    }

    /// Selects the style.
    pub fn pick(bold: bool, italic: bool, mono: bool) -> Font {
        Font::of(match (mono, bold, italic) {
            (true, false, false) => Style::Mono,
            (true, true, false) => Style::MonoBold,
            (true, false, true) => Style::MonoOblique,
            (true, true, true) => Style::MonoBoldOblique,
            (false, false, false) => Style::Regular,
            (false, true, false) => Style::Bold,
            (false, false, true) => Style::Oblique,
            (false, true, true) => Style::BoldOblique,
        })
    }

    /// The same style with the CJK chain `cjk` (0 for the default chains).
    pub(crate) fn with_cjk(self, cjk: u16) -> Font {
        Font { cjk, ..self }
    }

    /// The CJK chain of this font, 0 for the default chains.
    pub(crate) fn cjk(self) -> u16 {
        self.cjk
    }

    /// The same style with the `font-family` list `family`.
    pub(crate) fn with_family(self, family: Option<FamilyId>) -> Font {
        Font {
            css: family,
            ..self
        }
    }

    /// The bundled fallback chain: 0 regular, 1 bold, 2 monospaced. The
    /// `font-family` list is apart from it.
    fn family(self) -> usize {
        match self.style {
            Style::Regular | Style::Oblique => 0,
            Style::Bold | Style::BoldOblique => 1,
            Style::Mono | Style::MonoBold | Style::MonoOblique | Style::MonoBoldOblique => 2,
        }
    }

    fn bold(self) -> bool {
        matches!(
            self.style,
            Style::Bold | Style::BoldOblique | Style::MonoBold | Style::MonoBoldOblique
        )
    }

    fn italic(self) -> bool {
        matches!(
            self.style,
            Style::Oblique | Style::BoldOblique | Style::MonoOblique | Style::MonoBoldOblique
        )
    }

    /// The advance width of one WinAnsi byte, in 1/1000 of the font size.
    /// The PDF reader uses these widths for the standard fonts without
    /// widths in the file.
    pub fn glyph_width(self, byte: u8) -> u16 {
        let bold = match self.style {
            Style::Mono | Style::MonoBold | Style::MonoOblique | Style::MonoBoldOblique => {
                return 600;
            }
            Style::Regular | Style::Oblique => false,
            Style::Bold | Style::BoldOblique => true,
        };
        match byte {
            32..=126 => {
                let table = if bold { &HELVETICA_BOLD } else { &HELVETICA };
                table[usize::from(byte - 32)]
            }
            _ => high_width(byte, bold),
        }
    }
}

/// Helvetica widths for the bytes 32 to 126.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // ' '../
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 0..9
    278, 278, 584, 584, 584, 556, 1015, // :..@
    667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, // A..M
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // N..Z
    278, 278, 278, 469, 556, 333, // [..`
    556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, // a..m
    556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, // n..z
    334, 260, 334, 584, // {..~
];

/// Helvetica-Bold widths for the bytes 32 to 126.
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, // ' '../
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 0..9
    333, 333, 584, 584, 584, 611, 975, // :..@
    722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, // A..M
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // N..Z
    333, 278, 333, 584, 556, 333, // [..`
    556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, // a..m
    611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, // n..z
    389, 280, 389, 584, // {..~
];

/// The base letter of each byte from 0xC0 to 0xFF, for the width of an
/// accented letter. `*` marks a byte with its own width.
const LATIN1_BASE: &[u8; 64] = b"AAAAAA*CEEEEIIIIDNOOOOO*OUUUUYP*aaaaaa*ceeeeiiiidnooooo*ouuuuypy";

fn high_width(byte: u8, bold: bool) -> u16 {
    let pick = |regular: u16, heavy: u16| if bold { heavy } else { regular };
    if byte >= 0xC0 {
        let base = LATIN1_BASE[usize::from(byte - 0xC0)];
        if base != b'*' {
            // Accented `i` letters use the dotless `i`, which is wider.
            if matches!(byte, 0xEC..=0xEF) {
                return 278;
            }
            return Font::REGULAR.glyph_width_ascii(base, bold);
        }
    }
    match byte {
        0x82 | 0x91 | 0x92 => pick(222, 278),
        0x84 | 0x93 | 0x94 => pick(333, 500),
        0x85 | 0x89 | 0x8C | 0x97 | 0x99 | 0xC6 => 1000,
        0x88 | 0x8B | 0x98 | 0x9B | 0xA1 | 0xA8 | 0xAD | 0xAF | 0xB2 | 0xB3 | 0xB4 | 0xB8
        | 0xB9 => 333,
        0x8A | 0x9F | 0xDE => 667,
        0x8E => 611,
        0x95 => 350,
        0x9A => pick(500, 556),
        0x9C => 944,
        0x9E => 500,
        0xA0 | 0xB7 => 278,
        0xA6 => pick(260, 280),
        0xA9 | 0xAE => 737,
        0xAA => 370,
        0xAC | 0xB1 | 0xD7 | 0xF7 => 584,
        0xB0 => 400,
        0xB5 => pick(556, 611),
        0xB6 => pick(537, 556),
        0xBA => 365,
        0xBC..=0xBE => 834,
        0xBF | 0xDF | 0xF8 => 611,
        0xE6 => 889,
        0xFE => pick(556, 611),
        _ => 556,
    }
}

impl Font {
    fn glyph_width_ascii(self, byte: u8, bold: bool) -> u16 {
        let table = if bold { &HELVETICA_BOLD } else { &HELVETICA };
        table[usize::from(byte.saturating_sub(32).min(94))]
    }
}

/// The typographic stroke-contrast class of a body font, used to pair
/// sans-serif Latin body fonts with sans-serif CJK fonts and serif Latin body
/// fonts with serif CJK fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FontClass {
    Sans,
    Serif,
}

impl FontClass {
    pub(crate) fn opposite(self) -> Self {
        match self {
            Self::Sans => Self::Serif,
            Self::Serif => Self::Sans,
        }
    }
}

/// Infers the typographic class (`Sans` or `Serif`) from a font family or
/// PostScript name, returning `None` when the name carries no known marker.
pub(crate) fn classify_font_name(name: &str) -> Option<FontClass> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("sans") {
        return Some(FontClass::Sans);
    }
    if crate::cold_tables::FONT_SERIF_MARKERS
        .names()
        .iter()
        .any(|tok| lower.contains(tok))
    {
        return Some(FontClass::Serif);
    }
    if crate::cold_tables::FONT_SANS_MARKERS
        .names()
        .iter()
        .any(|tok| lower.contains(tok))
    {
        return Some(FontClass::Sans);
    }
    None
}

/// Classifies a loaded font face as [`FontClass::Sans`] or [`FontClass::Serif`]
/// using its PostScript/family names first and its `OS/2` `sFamilyClass` /
/// `PANOSE` fields when the name carries no known marker.
pub(crate) fn classify_face(face: &FaceData) -> FontClass {
    for name in [face.postscript_name(), face.family_name()]
        .into_iter()
        .flatten()
    {
        if let Some(class) = classify_font_name(name) {
            return class;
        }
    }
    match face.face().os2_is_serif() {
        Some(true) => FontClass::Serif,
        Some(false) | None => FontClass::Sans,
    }
}

/// Returns `true` when `face` is a generic pan-Unicode fallback (such as
/// `Arial Unicode MS`) rather than a dedicated CJK family.
fn is_generic_unicode_fallback(face: &FaceData) -> bool {
    [face.postscript_name(), face.family_name()]
        .into_iter()
        .flatten()
        .any(|name| {
            let key = normalize_font_key(name);
            key.contains("arialunicode")
        })
}

/// The role of a font file that the document names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// `mainfont`: the first face of the regular and bold chains.
    Main,
    /// The bold face of a `mainfont` collection: the first face of the bold
    /// chain.
    MainBold,
    /// `monofont`: the first face of the monospaced chain.
    Mono,
    /// `pdf-font`: a fallback after the core faces.
    Fallback,
    /// The bold face of a CJK fallback family: placed ahead of regular
    /// fallbacks on the bold chain so bold text and headings use a real bold
    /// design instead of synthetic stroke.
    FallbackBold,
    /// A style-matched serif fallback placed ahead of the bundled sans core
    /// faces when an explicit serif `mainfont` is selected.
    StyledFallback,
    /// The bold companion of a [`Role::StyledFallback`] family.
    StyledFallbackBold,
    /// A family that a CSS `font-family` name selects from the installed
    /// system fonts.
    Family,
}

/// One embedded font program and its used glyphs.
pub struct Face {
    /// The font file.
    pub data: Arc<FaceData>,
    /// The used glyphs with their Unicode text.
    pub used: GlyphSet,
    /// The used glyphs that are pictures. `used` does not have them.
    pub pictures: Pictures,
    /// `true` when the license of the font or the PDF format does not let a PDF
    /// embed the font. The glyphs are then paths on the page.
    pub outlined: bool,
    /// `true` when the face has a bold design.
    pub bold: bool,
    /// `true` when the face has an italic design.
    pub(crate) italic: bool,
    /// `true` when all glyphs have one width.
    pub mono: bool,
    /// Optical font-size multiplier relative to the primary font (`1.0` for no
    /// adjustment).
    pub(crate) scale: f64,
    /// `true` when this face is a CJK/script fallback without a native italic
    /// design and should remain upright rather than receiving synthetic slant
    /// (matching xeCJK).
    pub(crate) no_synthetic_italic: bool,
}

/// Returns `true` when the license of a font does not let a PDF embed it. A
/// PDF also cannot have all glyphs of some CFF fonts, and a few licenses do
/// not permit a part of a font.
fn must_outline(data: &FaceData) -> bool {
    let face = data.face();
    match face.embedding_rights().method() {
        EmbeddingMethod::Subset => false,
        EmbeddingMethod::Outlines => true,
        EmbeddingMethod::WholeFont => {
            data.is_cff()
                && (face.is_cid_keyed_cff() && face.cid_map().is_none()
                    || face.variations().is_ok_and(|axes| axes.is_some()))
        }
    }
}

impl Face {
    pub(super) fn new(data: Arc<FaceData>) -> Self {
        Self {
            used: GlyphSet::new(),
            pictures: Pictures::new(&data),
            outlined: must_outline(&data),
            bold: false,
            italic: false,
            mono: data.face().metrics().is_fixed_pitch,
            scale: 1.0,
            no_synthetic_italic: false,
            data,
        }
    }

    fn without_usage(&self) -> Self {
        Self {
            data: Arc::clone(&self.data),
            used: GlyphSet::new(),
            pictures: self.pictures.without_usage(),
            ..*self
        }
    }

    fn text_of(&self, glyph: GlyphId, codes: Codes) -> Option<&[char]> {
        match codes {
            Codes::Glyphs | Codes::Upright => self.used.get(&glyph).map(Vec::as_slice),
            Codes::Pictures(_) => self.pictures.text(glyph),
        }
    }

    fn glyph_of(&self, codes: Codes, code: u16) -> GlyphId {
        match codes {
            Codes::Glyphs | Codes::Upright => GlyphId(code),
            Codes::Pictures(first) => {
                let glyph = self.pictures.glyph(first + usize::from(code));
                glyph.unwrap_or(GlyphId(0))
            }
        }
    }

    /// `/ToUnicode` keeps the first text of a glyph. Returns `false` when it
    /// keeps a different text.
    fn maps_to(&mut self, glyph: GlyphId, text: &[char]) -> bool {
        match self.used.get(&glyph) {
            Some(first) => text.is_empty() || *first == text,
            None => {
                self.used.insert(glyph, text.to_vec());
                true
            }
        }
    }
}

/// A PDF font resource: a face with synthetic styles.
pub struct Variant {
    /// The index of the face in [`Fonts::faces`].
    pub face: usize,
    /// Synthetic bold: fill and stroke.
    pub bold: bool,
    /// Synthetic oblique: a skewed text matrix.
    pub italic: bool,
    /// What the glyph codes select.
    pub codes: Codes,
    /// The name of the variant in the drawing operations.
    pub id: FontId,
}

/// What the glyph codes of a [`Variant`] select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codes {
    /// The glyphs of the font program.
    Glyphs,
    /// The glyphs of the font program, which go down the page.
    Upright,
    /// The pictures of [`Face::pictures`] from this place.
    Pictures(usize),
}

/// The name of a [`Variant`] in the drawing operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontId {
    /// A font with a font program. Each code is a glyph number of 16 bits.
    Program(usize),
    /// A font with a font program for upright glyphs in vertical lines. Each
    /// code is a glyph number of 16 bits, and each glyph moves down by 1 em.
    Upright(usize),
    /// A font of pictures. Each code has 8 bits.
    Pictures(usize),
}

/// A run of glyphs of one font resource. Each glyph has its adjustment
/// after it in 1/1000 em, as the `TJ` operator takes it.
pub(crate) struct GlyphRun {
    pub(crate) variant: usize,
    pub(crate) glyphs: Vec<(u16, i32)>,
    /// Optical size multiplier for this run (`1.0` for primary/core faces).
    pub(crate) scale: f64,
    /// The adjustment before the first glyph.
    lead: i32,
    /// The distance above the baseline, in em.
    rise: f64,
    text: RunText,
}

/// One positioned glyph before it goes into a run.
struct Placed {
    face: usize,
    glyph: u16,
    /// The advance plus the kerning, in base-em units.
    advance: f64,
    kern: f64,
    /// Unscaled kerning in the glyph's own font em units, for PDF `TJ`.
    raw_kern: f64,
    /// The distances to the right and up from the pen, in the glyph's own
    /// font em units.
    offset: [f64; 2],
    /// Optical size multiplier of `face`.
    scale: f64,
    cluster: std::ops::Range<usize>,
    /// `true` for a substitute of a missing glyph.
    substitute: bool,
    /// `true` when an RTL paired bracket was mirrored to its visual glyph.
    mirrored: bool,
    #[cfg(feature = "shaper-harfrust")]
    by_harfrust: bool,
}

/// The measured box of a text, in em.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Extent {
    pub(crate) width: f64,
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
}

type PunctMetricsEntry = (f64, Option<(f64, f64)>, bool);
/// A cache of one value for each font, CJK preference and character.
type CharCache<T> = HashMap<(Font, bool, char), Option<T>>;

/// A stack and the face index of each stack entry.
type Chain = (FontStack, Vec<usize>);

/// The fallback chain of one font with one CJK face moved ahead of the
/// other CJK faces. [`Font::cjk`] names it.
#[derive(Clone)]
struct CjkChain {
    /// The font with the CJK chain 0.
    base: Font,
    face: usize,
    chain: Chain,
    /// The same change of the CJK-first chain, when the set has one.
    cjk_first: Option<Chain>,
}

/// The faces, the fallback chains and the glyph use of one document.
pub struct Fonts {
    /// The faces of all families.
    pub faces: Vec<Face>,
    /// For each family: the stack and the face index of each stack entry.
    stacks: [Chain; 3],
    /// Optional CJK-first stacks (fallback faces ahead of Latin primary/core
    /// faces) used for shared punctuation (`——`, `……`, `“”`, `‘’`, `·`) inside
    /// CJK paragraphs so those marks use the CJK font's centered baseline and
    /// fullwidth metrics instead of Latin Arimo/Times glyphs. `None` when the
    /// document loads no fallback faces (keeping Latin-only PDFs untouched).
    cjk_stacks: Option<[Chain; 3]>,
    /// The chains that [`Fonts::cjk_run_font`] made, in the order of
    /// [`Font::cjk`] minus 1.
    cjk_chains: Vec<CjkChain>,
    /// `true` when a run of CJK text selects one face for the full run. The
    /// document then has no CJK `lang`, so the text alone selects the face.
    cjk_runs: bool,
    /// The interned `font-family` lists, by [`FamilyId`].
    family_lists: Vec<FamilyList>,
    /// The [`FamilyId`] of each interned list.
    list_ids: HashMap<FamilyList, FamilyId>,
    /// The list of each resolved `font-family` value.
    family_ids: HashMap<Vec<FamilyName>, Option<FamilyId>>,
    /// The chains of each font with a list and the CJK chain 0.
    css_stacks: HashMap<Font, StackPair>,
    /// The number of entries of all chains in `css_stacks`.
    chain_entries: usize,
    /// The font resources that the text uses, in the order of first use.
    pub variants: Vec<Variant>,
    by_variant: Vec<((usize, bool, bool, Codes), usize)>,
    /// The cached widths of each font.
    widths: HashMap<Font, HashMap<String, f64>>,
    /// The number of widths in `widths`.
    cached_widths: usize,
    plain: Vec<plain::PlainFont>,
    last_plain: usize,
    box_metrics: CharCache<PunctMetricsEntry>,
    char_fast: CharCache<(usize, u16, f64)>,
    missing: Vec<char>,
    complex: Vec<&'static str>,
    extra_ids: usize,
    /// The faces after the core faces, to make the set again without a
    /// face.
    extras: Vec<(Role, Arc<FaceData>, f64)>,
    sources: Vec<SourceFont>,
    /// The faces of each family after the core faces, by normalised
    /// family key, in load order.
    families: Vec<(String, Vec<usize>)>,
    math: Option<usize>,
    outlined: bool,
}

fn core_faces() -> Result<&'static [Arc<FaceData>; 3]> {
    static CORE: OnceLock<Option<[Arc<FaceData>; 3]>> = OnceLock::new();
    CORE.get_or_init(|| {
        let parse = |bytes: &'static [u8]| {
            FaceData::from_static(bytes, &FontLimits::default())
                .ok()
                .map(Arc::new)
        };
        Some([
            parse(arimo_regular())?,
            parse(arimo_bold())?,
            parse(cousine_regular())?,
        ])
    })
    .as_ref()
    .ok_or_else(|| pdf_err(cold_tables::text(cold_tables::CORE_FONTS_DAMAGED)))
}

#[cfg(test)]
mod tests;
