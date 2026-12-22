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
    Collection, Direction, FaceData, FaceStyle, FontError, FontLimits, FontStack, GlyphId,
    GlyphSet, mirror_bidi_char, needs_complex_shaper, normalize_nfc, shape,
};

use super::css::FamilyName;
use super::display::{DisplayList, DrawOp, Gap, Origin, TextObject, TextRun};
use super::font_index;
use super::system_fonts;

mod cascade;
mod loading;
mod packs;
mod resolve;
mod script;
mod system;
mod text_runs;

pub(crate) use cascade::FamilyId;
use cascade::{FamilyList, StackPair};
#[cfg(test)]
pub(crate) use packs::font_pack_paths_for_lang;
pub use packs::{FontFile, font_pack_paths};
use packs::{
    LoadedFaces, choose_system_bold_face, choose_system_font, fallback_files,
    primary_pack_matches_class,
};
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
    /// The main family.
    pub const REGULAR: Font = Font::of(Style::Regular);
    /// The bold face of the main family.
    pub const BOLD: Font = Font::of(Style::Bold);
    pub(crate) const OBLIQUE: Font = Font::of(Style::Oblique);
    pub(crate) const BOLD_OBLIQUE: Font = Font::of(Style::BoldOblique);
    /// The monospaced family.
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

/// A PDF font resource: a face with synthetic styles.
pub struct Variant {
    /// The index of the face in [`Fonts::faces`].
    pub face: usize,
    /// Synthetic bold: fill and stroke.
    pub bold: bool,
    /// Synthetic oblique: a skewed text matrix.
    pub italic: bool,
    /// The name of the variant in the drawing operations.
    pub id: FontId,
}

/// The name of a [`Variant`] in the drawing operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontId(pub usize);

/// A run of glyphs of one font resource. Each glyph has its adjustment
/// after it in 1/1000 em, as the `TJ` operator takes it.
pub(crate) struct GlyphRun {
    pub(crate) variant: usize,
    pub(crate) glyphs: Vec<(u16, i32)>,
    /// Optical size multiplier for this run (`1.0` for primary/core faces).
    pub(crate) scale: f64,
    /// The text of a glyph that an earlier character already maps to in
    /// `/ToUnicode`. The run has only this glyph, and the content stream
    /// gives the text as `/ActualText`.
    pub(crate) actual: Option<String>,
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
    /// Optical size multiplier of `face`.
    scale: f64,
    cluster: std::ops::Range<usize>,
    /// `true` for a substitute of a missing glyph.
    substitute: bool,
    /// `true` when an RTL paired bracket was mirrored to its visual glyph.
    mirrored: bool,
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
    by_variant: Vec<((usize, bool, bool), usize)>,
    /// The cached widths of each font.
    widths: HashMap<Font, HashMap<String, f64>>,
    /// The number of widths in `widths`.
    cached_widths: usize,
    box_metrics: CharCache<PunctMetricsEntry>,
    char_fast: CharCache<(usize, u16, f64)>,
    missing: Vec<char>,
    complex: Vec<&'static str>,
    extra_ids: usize,
    /// The faces after the core faces, to make the set again without a
    /// face.
    extras: Vec<(Role, Arc<FaceData>, f64)>,
    /// The faces of each family after the core faces, by normalised
    /// family key, in load order.
    families: Vec<(String, Vec<usize>)>,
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
    .ok_or_else(|| pdf_err("The core fonts of the embedded PDF engine are damaged."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::TEST_CANVAS;

    fn text_objects(list: &DisplayList) -> Vec<&TextObject> {
        (list.ops().iter())
            .map(|op| match op {
                DrawOp::Text(text) => text,
                _ => panic!("{op:?} is not text"),
            })
            .collect()
    }

    #[test]
    fn measures_the_core_faces_like_helvetica_and_courier() {
        let mut fonts = Fonts::core().unwrap();
        assert!((fonts.measure("Hi", Font::REGULAR) - 0.944).abs() < 0.01);
        assert!((fonts.measure("Hi!", Font::MONO) - 1.8).abs() < 0.01);
        assert!(fonts.measure("Hi", Font::BOLD) > fonts.measure("Hi", Font::REGULAR) - 0.01);
    }

    #[test]
    fn names_the_core_resources_and_records_glyphs() {
        let mut fonts = Fonts::core().unwrap();
        let mut out = DisplayList::new(TEST_CANVAS);
        fonts.show(
            &mut out,
            "Ab",
            Font::OBLIQUE,
            10.0,
            [0.0; 3],
            (1.0, 2.0),
            Direction::Ltr,
            1.0,
        );
        let [text] = text_objects(&out)[..] else {
            panic!("{out:?}");
        };
        assert!(text.origin.is_some_and(|origin| origin.skew > 0.0));
        assert_eq!((text.runs[0].font, text.runs[0].size), (FontId(3), 10.0));
        fonts.show(
            &mut out,
            "x",
            Font::MONO_BOLD,
            10.0,
            [0.0; 3],
            (1.0, 2.0),
            Direction::Ltr,
            1.0,
        );
        let [_, text] = text_objects(&out)[..] else {
            panic!("{out:?}");
        };
        assert_eq!((text.runs[0].font, text.runs[0].size), (FontId(6), 10.0));
        assert!(text.runs[0].bold && text.bold_width.is_some());
        assert_eq!(fonts.faces[0].used.len(), 2);
    }

    #[test]
    fn a_shared_glyph_keeps_each_text_with_actual_text() {
        let mut fonts = Fonts::core().unwrap();
        let face = fonts.faces[0].data.face();
        let (fraction, division) = (face.glyph('\u{2044}'), face.glyph('\u{2215}'));
        assert!(
            fraction.is_some() && fraction == division,
            "Arimo shares the glyph"
        );
        let mut out = DisplayList::new(TEST_CANVAS);
        fonts.show(
            &mut out,
            "1\u{2044}2 1\u{2215}2",
            Font::REGULAR,
            10.0,
            [0.0; 3],
            (0.0, 0.0),
            Direction::Ltr,
            1.0,
        );
        let actual = |list: &DisplayList| -> Vec<String> {
            text_objects(list)
                .iter()
                .flat_map(|text| {
                    (text.runs.iter())
                        .map(|run| &run.actual)
                        .chain([&text.actual])
                })
                .flatten()
                .cloned()
                .collect()
        };
        assert_eq!(actual(&out), ["\u{2215}"]);
        let glyph = fraction.unwrap().0;
        assert_eq!(
            fonts.faces[0].used.get(&GlyphId(glyph)),
            Some(&vec!['\u{2044}'])
        );
        // The same character again needs no `/ActualText`.
        let mut again = DisplayList::new(TEST_CANVAS);
        fonts.show(
            &mut again,
            "\u{2044}",
            Font::REGULAR,
            10.0,
            [0.0; 3],
            (0.0, 0.0),
            Direction::Ltr,
            1.0,
        );
        assert!(actual(&again).is_empty());
    }

    /// Only the file of the selected `mainfont` gives the bold face of
    /// `mainfont`: the bold face of a later collection is not paired.
    #[test]
    fn main_bold_comes_from_the_selected_mainfont_file() {
        let core = core_faces().unwrap();
        let (cousine, arimo, arimo_bold) = (&core[2], &core[0], &core[1]);
        // The faces of the extras have the indices 3, 4 and 5.
        let fonts = Fonts::with_extras(vec![
            (Role::Main, Arc::clone(cousine)),
            (Role::Main, Arc::clone(arimo)),
            (Role::MainBold, Arc::clone(arimo_bold)),
        ])
        .unwrap();
        assert_eq!(fonts.stacks[1].1, [3, 1, 0, 4]);
        let fonts = Fonts::with_extras(vec![
            (Role::Main, Arc::clone(arimo)),
            (Role::MainBold, Arc::clone(arimo_bold)),
        ])
        .unwrap();
        assert_eq!(fonts.stacks[1].1, [4, 3, 1, 0]);
    }

    #[test]
    fn a_missing_glyph_becomes_a_question_mark_and_a_warning() {
        let mut fonts = Fonts::core().unwrap();
        let runs = fonts.runs("\u{4E2D}", Font::REGULAR, Direction::Ltr);
        assert_eq!(runs.len(), 1);
        let question = fonts.faces[0].data.face().glyph('?').unwrap().0;
        assert_eq!(runs[0].glyphs, vec![(question, 0)]);
        let mut context = Context::pure();
        fonts.report(&mut context);
        let diagnostic = &context.diagnostics()[0];
        assert_eq!(diagnostic.code, "W_PDF_GLYPH_MISSING");
    }

    #[test]
    fn the_missing_glyph_warning_names_each_script_and_its_fix() {
        let mut fonts = Fonts::core().unwrap();
        let text = "\u{C548}\u{B155} \u{65E5}\u{672C} \u{30C6} \u{645}\u{631} \u{1D400} \u{928}";
        fonts.runs(text, Font::REGULAR, Direction::Ltr);
        let mut context = Context::pure();
        fonts.report(&mut context);
        let missing: Vec<_> = context
            .diagnostics()
            .iter()
            .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
            .collect();
        let find = |name: &str| {
            missing
                .iter()
                .find(|d| d.message.contains(name))
                .unwrap_or_else(|| panic!("{name}: {missing:?}"))
        };
        let hangul = find("Korean (Hangul)");
        assert!(
            hangul
                .message
                .contains("2 distinct Korean (Hangul) characters (U+B155, U+C548)"),
            "{}",
            hangul.message
        );
        let help = hangul.help.as_deref().unwrap_or_default();
        assert!(help.contains("weavon setup --fonts cjk"), "{help}");
        assert!(
            help.contains("pdf-font") && help.contains("--pdf-engine=lualatex"),
            "{help}"
        );
        assert!(find("Japanese (kana)").message.contains("U+30C6"));
        assert!(find("(CJK)").message.contains("U+65E5"));
        let arabic = find("Arabic").help.as_deref().unwrap_or_default();
        assert!(arabic.contains("weavon setup --fonts arabic"), "{arabic}");
        let math = find("math symbol").help.as_deref().unwrap_or_default();
        assert!(math.contains("weavon setup --fonts math"), "{math}");
        let devanagari = find("Devanagari").help.as_deref().unwrap_or_default();
        assert!(
            !devanagari.contains("weavon setup") && devanagari.contains("pdf-font"),
            "{devanagari}"
        );
        assert_eq!(missing.len(), 6, "{missing:?}");
        // No complex-shaper warning when every Devanagari glyph is missing.
        assert!(
            !context
                .diagnostics()
                .iter()
                .any(|d| d.code == "W_PDF_SCRIPT_NEEDS_SHAPER"),
            "{:?}",
            context.diagnostics()
        );
    }

    #[test]
    fn each_cjk_script_points_to_the_cjk_group() {
        for c in [
            '\u{3131}', '\u{318E}', '\u{AC00}', '\u{D7A3}', '\u{3042}', '\u{FF71}', '\u{4E2D}',
            '\u{3400}', '\u{FF0C}', '\u{FFE5}',
        ] {
            let script = Script::of(c);
            assert_eq!(script.pack_for(c), Some("cjk"), "U+{:04X}", u32::from(c));
        }
        assert_eq!(Script::of('\u{AC00}'), Script::Hangul);
        assert_eq!(Script::of('A').pack_for('A'), None);
    }

    #[test]
    fn uncovered_codepoints_inside_script_blocks_get_no_pack_hint() {
        // U+332C (SQUARE PAATU) is absent from all three CJK packs;
        // U+0609 is absent from Droid Naskh; U+27CA is absent from STIX Two Math.
        for c in ['\u{332C}', '\u{0609}', '\u{27CA}'] {
            let script = Script::of(c);
            assert_eq!(script.pack_for(c), None, "U+{:04X}", u32::from(c));
            let help = script.help_for(script.pack_for(c));
            assert!(
                !help.contains("weavon setup --fonts"),
                "U+{:04X}: {help}",
                u32::from(c)
            );
        }
        // Covered neighbors still get their exact pack hints.
        assert_eq!(Script::of('\u{0627}').pack_for('\u{0627}'), Some("arabic"));
        assert_eq!(Script::of('\u{222B}').pack_for('\u{222B}'), Some("math"));

        // End-to-end report with a mix of covered and uncovered code points in the same script.
        let mut fonts = Fonts::core().unwrap();
        fonts.runs(
            "\u{332C}\u{0609}\u{27CA}\u{4E2D}",
            Font::REGULAR,
            Direction::Ltr,
        );
        let mut context = Context::pure();
        fonts.report(&mut context);
        let warnings: Vec<_> = context
            .diagnostics()
            .iter()
            .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
            .collect();
        for codepoint in ["U+332C", "U+0609", "U+27CA"] {
            let diag = warnings
                .iter()
                .find(|d| d.message.contains(codepoint))
                .unwrap_or_else(|| panic!("missing warning for {codepoint}: {warnings:?}"));
            let help = diag.help.as_deref().unwrap_or_default();
            assert!(
                !help.contains("weavon setup --fonts"),
                "{codepoint}: {help}"
            );
        }
        let covered_han = warnings
            .iter()
            .find(|d| d.message.contains("U+4E2D"))
            .unwrap();
        assert!(
            covered_han
                .help
                .as_deref()
                .unwrap_or_default()
                .contains("weavon setup --fonts cjk")
        );
    }

    #[test]
    fn conjoining_jamo_get_no_font_pack_hint() {
        for c in ['\u{1100}', '\u{A960}', '\u{D7B0}', '\u{FFA1}', '\u{3164}'] {
            let script = Script::of(c);
            assert_eq!(script, Script::HangulJamo, "U+{:04X}", u32::from(c));
            assert_eq!(script.name(), "Korean (Hangul Jamo)");
            assert_eq!(script.pack_for(c), None);
            let help = script.help_for(script.pack_for(c));
            assert!(!help.contains("--fonts"), "{help}");
            assert!(
                help.contains("pdf-font") && help.contains("--pdf-engine=lualatex"),
                "{help}"
            );
        }
    }

    #[test]
    fn symbols_next_to_cjk_blocks_are_not_cjk() {
        // Yijing Hexagram Symbols come between Extension A and the unified
        // ideographs.
        assert_eq!(Script::of('\u{4DC0}'), Script::Other);
        assert_eq!(Script::of('\u{4DFF}'), Script::Other);
        assert_eq!(Script::of('\u{4DBF}'), Script::Han);
        assert_eq!(Script::of('\u{4E00}'), Script::Han);
        // Kana Supplement and Extension B: the packs do not cover them.
        assert_eq!(Script::of('\u{1B001}').pack_for('\u{1B001}'), None);
        assert_eq!(Script::of('\u{20000}'), Script::RareHan);
        assert_eq!(Script::of('\u{20000}').pack_for('\u{20000}'), None);
    }

    #[test]
    fn the_regular_weight_wins_over_light() {
        let light = FaceStyle {
            weight: 300,
            ..FaceStyle::REGULAR
        };
        let regular = FaceStyle::REGULAR;
        let rank = |index, style| (0usize, style_distance_regular(style), index);
        // `Songti.ttc` face 6 is Regular and face 3 is Light.
        assert!(rank(6, regular) < rank(3, light));
        assert!(rank(0, regular) < rank(1, regular));
    }

    #[test]
    fn the_system_font_selection_skips_missing_files() {
        let mut host = weavon_core::PureHost::default();
        host.files
            .insert("/fonts/arimo.ttf".into(), arimo_regular().to_vec());
        let mut context = Context::new(Box::new(host)).with_compat(weavon_core::CompatMode::Native);
        let file = |path: &str| FontFile {
            path: path.into(),
            index: None,
            lang: Some(CjkLang::ChineseSimplified),
        };
        let chosen = choose_system_font(
            &mut context,
            &[file("/fonts/missing.ttf"), file("/fonts/arimo.ttf")],
            FontClass::Sans,
        )
        .expect("the loadable font");
        assert_eq!(chosen.0.path, "/fonts/arimo.ttf");
        assert_eq!(chosen.1.len(), 1);
        assert!(
            choose_system_font(&mut context, &[file("/fonts/missing.ttf")], FontClass::Sans)
                .is_none(),
            "a missing candidate gives no system font"
        );
    }

    #[test]
    fn the_document_language_puts_its_fonts_first() {
        let system = |path: &str| FontFile {
            path: path.into(),
            index: None,
            lang: Some(CjkLang::ChineseSimplified),
        };
        let names = |lang, system| -> Vec<String> {
            fallback_files(Some("/data"), lang, system)
                .into_iter()
                .map(|file| file.path)
                .collect()
        };
        let default = [
            "/data/fonts/Kosugi-Regular.ttf",
            "/data/fonts/ChocolateClassicalSans-Regular.ttf",
            "/data/fonts/NanumGothic-Regular.ttf",
            "/data/fonts/DroidNaskh-Regular.ttf",
            "/data/fonts/STIXTwoMath-Regular.otf",
        ];
        assert_eq!(names(None, Vec::new()), default);
        assert_eq!(
            names(Some(CjkLang::ChineseSimplified), Vec::new()),
            [
                "/data/fonts/ChocolateClassicalSans-Regular.ttf",
                "/data/fonts/Kosugi-Regular.ttf",
                "/data/fonts/NanumGothic-Regular.ttf",
                "/data/fonts/DroidNaskh-Regular.ttf",
                "/data/fonts/STIXTwoMath-Regular.otf",
            ]
        );
        assert_eq!(
            names(Some(CjkLang::ChineseTraditional), Vec::new()),
            [
                "/data/fonts/ChocolateClassicalSans-Regular.ttf",
                "/data/fonts/Kosugi-Regular.ttf",
                "/data/fonts/NanumGothic-Regular.ttf",
                "/data/fonts/DroidNaskh-Regular.ttf",
                "/data/fonts/STIXTwoMath-Regular.otf",
            ]
        );
        assert_eq!(
            names(Some(CjkLang::Japanese), Vec::new()),
            [
                "/data/fonts/Kosugi-Regular.ttf",
                "/data/fonts/ChocolateClassicalSans-Regular.ttf",
                "/data/fonts/NanumGothic-Regular.ttf",
                "/data/fonts/DroidNaskh-Regular.ttf",
                "/data/fonts/STIXTwoMath-Regular.otf",
            ]
        );
        assert_eq!(
            names(Some(CjkLang::Korean), Vec::new()),
            [
                "/data/fonts/NanumGothic-Regular.ttf",
                "/data/fonts/ChocolateClassicalSans-Regular.ttf",
                "/data/fonts/Kosugi-Regular.ttf",
                "/data/fonts/DroidNaskh-Regular.ttf",
                "/data/fonts/STIXTwoMath-Regular.otf",
            ]
        );
        // A system font comes after the pack of its language and before the
        // packs of the other languages.
        assert_eq!(
            names(
                Some(CjkLang::ChineseSimplified),
                vec![system("/sys/zh.ttc")]
            ),
            [
                "/data/fonts/ChocolateClassicalSans-Regular.ttf",
                "/sys/zh.ttc",
                "/data/fonts/Kosugi-Regular.ttf",
                "/data/fonts/NanumGothic-Regular.ttf",
                "/data/fonts/DroidNaskh-Regular.ttf",
                "/data/fonts/STIXTwoMath-Regular.otf",
            ]
        );
        // Without a data folder the system font is the only fallback.
        assert_eq!(
            fallback_files(
                None,
                Some(CjkLang::ChineseSimplified),
                vec![system("/sys/zh.ttc")]
            ),
            vec![system("/sys/zh.ttc")]
        );
        // The sandbox path list stays complete and independent of language.
        assert_eq!(font_pack_paths("/data").len(), FONT_PACKS.len());
        assert!(
            font_pack_paths("/data")
                .contains(&"/data/fonts/ChocolateClassicalSans-Regular.ttf".to_owned())
        );
    }

    #[test]
    fn the_language_tag_and_the_text_select_the_document_language() {
        let doc = |text: &str| Pandoc {
            meta: weavon_ast::Meta::default(),
            blocks: vec![Block::Para(vec![Inline::Str(text.into())])],
        };
        assert_eq!(
            document_cjk_lang(&doc("这是一篇中文文档。"), "en"),
            Some(CjkLang::ChineseSimplified)
        );
        assert_eq!(
            document_cjk_lang(&doc("これは日本語の文書です。"), "en"),
            Some(CjkLang::Japanese)
        );
        assert_eq!(
            document_cjk_lang(&doc("한국어 문서입니다."), "en"),
            Some(CjkLang::Korean)
        );
        // The language tag wins over the text.
        assert_eq!(
            document_cjk_lang(&doc("日本語の文書"), "zh-Hans"),
            Some(CjkLang::ChineseSimplified)
        );
        assert_eq!(
            document_cjk_lang(&doc("漢字"), "zh-TW"),
            Some(CjkLang::ChineseTraditional)
        );
        assert_eq!(
            document_cjk_lang(&doc("漢字"), "zh-Hant-HK"),
            Some(CjkLang::ChineseTraditional)
        );
        // Katakana alone is not enough: Chinese text often quotes Japanese.
        assert_eq!(
            document_cjk_lang(&doc("中文 テスト"), "en"),
            Some(CjkLang::ChineseSimplified)
        );
        assert_eq!(document_cjk_lang(&doc("plain text"), "en"), None);
    }

    #[test]
    fn code_blocks_count_for_the_document_language() {
        let doc = Pandoc {
            meta: weavon_ast::Meta::default(),
            blocks: vec![Block::CodeBlock(Box::new((
                weavon_ast::Attr::default(),
                "# 中文注释\nprint('你好')".into(),
            )))],
        };
        assert_eq!(
            document_cjk_lang(&doc, "en"),
            Some(CjkLang::ChineseSimplified)
        );
    }

    #[test]
    fn the_warning_counts_distinct_characters() {
        let mut fonts = Fonts::core().unwrap();
        // Two standalone leading Jamo that do not compose into a Hangul syllable.
        fonts.runs(
            "\u{1100}\u{1100}\u{1102} \u{4DC0}",
            Font::REGULAR,
            Direction::Ltr,
        );
        let mut context = Context::pure();
        fonts.report(&mut context);
        let messages: Vec<&str> = context
            .diagnostics()
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("2 distinct Korean (Hangul Jamo) characters (U+1100, U+1102)")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("1 distinct other script or Unicode symbol character (U+4DC0)")),
            "{messages:?}"
        );
    }

    #[test]
    fn font_pack_paths_order_cjk_by_lang() {
        assert_eq!(CjkLang::from_tag("zh-CN"), Some(CjkLang::ChineseSimplified));
        assert_eq!(
            CjkLang::from_tag("zh-Hans"),
            Some(CjkLang::ChineseSimplified)
        );
        assert_eq!(CjkLang::from_tag("zh"), Some(CjkLang::ChineseSimplified));
        assert_eq!(
            CjkLang::from_tag("zh-TW"),
            Some(CjkLang::ChineseTraditional)
        );
        assert_eq!(
            CjkLang::from_tag("zh-Hant"),
            Some(CjkLang::ChineseTraditional)
        );
        assert_eq!(
            CjkLang::from_tag("zh-HK"),
            Some(CjkLang::ChineseTraditional)
        );
        assert_eq!(
            CjkLang::from_tag("zh-MO"),
            Some(CjkLang::ChineseTraditional)
        );
        assert_eq!(CjkLang::from_tag("ja-JP"), Some(CjkLang::Japanese));
        assert_eq!(CjkLang::from_tag("ko_KR"), Some(CjkLang::Korean));
        assert_eq!(CjkLang::from_tag("en-US"), None);

        let zh = font_pack_paths_for_lang("/data", Some(CjkLang::ChineseSimplified));
        assert!(
            zh[0].ends_with("ChocolateClassicalSans-Regular.ttf"),
            "{zh:?}"
        );
        assert!(zh[1].ends_with("Kosugi-Regular.ttf"), "{zh:?}");

        let ko = font_pack_paths_for_lang("/data", Some(CjkLang::Korean));
        assert!(ko[0].ends_with("NanumGothic-Regular.ttf"), "{ko:?}");

        let ja = font_pack_paths_for_lang("/data", Some(CjkLang::Japanese));
        assert!(ja[0].ends_with("Kosugi-Regular.ttf"), "{ja:?}");
    }

    #[test]
    fn script_names_cover_common_scripts() {
        assert_eq!(Script::of('\u{1EBF}').name(), "Vietnamese");
        assert_eq!(Script::of('\u{0915}').name(), "Devanagari");
        assert_eq!(Script::of('\u{0995}').name(), "Bengali");
        assert_eq!(Script::of('\u{0B95}').name(), "Tamil");
        assert_eq!(Script::of('\u{0E01}').name(), "Thai");
        assert_eq!(Script::of('\u{1780}').name(), "Khmer");
        assert_eq!(Script::of('\u{1000}').name(), "Myanmar");
        assert_eq!(Script::of('\u{10D0}').name(), "Georgian");
        assert_eq!(Script::of('\u{0531}').name(), "Armenian");
        assert_eq!(Script::of('\u{1200}').name(), "Ethiopic");
        assert_eq!(Script::of('\u{0F40}').name(), "Tibetan");
    }

    #[test]
    fn bundled_core_fonts_cover_vietnamese_romanian_combining_and_polytonic_greek() {
        let mut fonts = Fonts::core().unwrap();
        // All 90 Vietnamese precomposed letters (U+1EA0..=U+1EF9), horn letters,
        // Romanian comma-below letters, dong sign, combining marks, and polytonic Greek.
        let mut sample = String::from("Tiếng Việt Đà Nẵng Ơ ơ Ư ư ₫ Ș ș Ț ț ");
        for cp in 0x1EA0u32..=0x1EF9 {
            if let Some(c) = char::from_u32(cp) {
                sample.push(c);
            }
        }
        sample.push_str(" e\u{0301} a\u{0308} Ἀρχὴ σοφίας φόβος");
        fonts.runs(&sample, Font::REGULAR, Direction::Ltr);
        let mut context = Context::pure();
        fonts.report(&mut context);
        assert!(
            context.diagnostics().is_empty(),
            "expected zero missing-glyph warnings, got: {:?}",
            context.diagnostics()
        );
    }

    #[test]
    fn zh_lang_loads_chinese_pack_before_japanese_pack() {
        let make_ctx = || {
            let mut host = weavon_core::PureHost::default();
            host.files.insert(
                "/data/fonts/Kosugi-Regular.ttf".into(),
                cousine_regular().to_vec(),
            );
            host.files.insert(
                "/data/fonts/ChocolateClassicalSans-Regular.ttf".into(),
                arimo_bold().to_vec(),
            );
            let mut ctx = Context::new(Box::new(host)).with_compat(weavon_core::CompatMode::Native);
            ctx.state.user_data_dir = Some("/data".into());
            ctx
        };
        let mut zh_ctx = make_ctx();
        let zh_fonts = Fonts::load(&mut zh_ctx, &[], Some(CjkLang::ChineseSimplified)).unwrap();
        // faces[0..3] are core; faces[3] is the first loaded pack.
        assert_eq!(
            zh_fonts.faces[3].data.postscript_name(),
            Some("Arimo-Bold"),
            "zh-CN must load chinese pack before japanese pack"
        );

        let mut ja_ctx = make_ctx();
        let ja_fonts = Fonts::load(&mut ja_ctx, &[], Some(CjkLang::Japanese)).unwrap();
        assert_eq!(
            ja_fonts.faces[3].data.postscript_name(),
            Some("Cousine-Regular"),
            "ja must load japanese pack before chinese pack"
        );
    }

    #[test]
    fn css_family_faces_stay_within_the_byte_budget() {
        static SERIF: &[u8] =
            include_bytes!("../../../conformance/fixtures/fonts/weavon-test-serif.otf");
        let dir = if cfg!(target_os = "macos") {
            "/Library/Fonts"
        } else if cfg!(target_os = "windows") {
            "C:/Windows/Fonts"
        } else {
            "/usr/share/fonts"
        };
        let loaded = |max_bytes: usize| {
            let mut host = weavon_core::PureHost::default();
            if cfg!(target_os = "windows") {
                host.environment
                    .insert("WINDIR".into(), "C:/Windows".into());
            }
            host.files.insert(
                format!("{dir}/WeavonTestSerif-Regular.otf").into(),
                SERIF.to_vec(),
            );
            let mut ctx = Context::new(Box::new(host)).with_compat(weavon_core::CompatMode::Native);
            let mut extras = Vec::new();
            let names = ["WeavonTestSerif Regular".to_owned()];
            add_css_family_faces(&mut ctx, &names, &mut extras, max_bytes);
            extras.len()
        };
        assert_eq!(loaded(SERIF.len()), 1, "the file fits the budget");
        assert_eq!(
            loaded(SERIF.len() - 1),
            0,
            "the file is larger than the budget"
        );
    }

    #[test]
    fn system_font_lookup_matches_opentype_name_table_when_filename_differs() {
        // Place Cousine under an unrelated filename in a platform font directory
        // and verify `resolve_system_font_family` finds it via its `name` table.
        let dir = if cfg!(target_os = "macos") {
            "/Library/Fonts"
        } else if cfg!(target_os = "windows") {
            "C:/Windows/Fonts"
        } else {
            "/usr/share/fonts"
        };
        let path = format!("{dir}/OpaqueAliasFont.ttf");
        let mut host = weavon_core::PureHost::default();
        if cfg!(target_os = "windows") {
            host.environment
                .insert("WINDIR".into(), "C:/Windows".into());
        }
        host.files
            .insert(path.clone().into(), cousine_regular().to_vec());
        let mut ctx = Context::new(Box::new(host)).with_compat(weavon_core::CompatMode::Native);
        let found = resolve_system_font_family(&mut ctx, "Cousine");
        assert_eq!(
            found,
            Some(FontFile {
                path,
                index: None,
                lang: None
            })
        );
    }
}
