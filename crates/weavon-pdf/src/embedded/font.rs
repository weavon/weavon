//! The fonts of the embedded engine: the core faces, the optional font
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
use std::fmt::Write as _;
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

use super::font_index;
use super::pdf::{Num, text_string};
use super::system_fonts;

/// A color as red, green and blue from 0 to 1.
pub(super) type Rgb = [f64; 3];

/// The horizontal skew of synthetic oblique text: tan(12°).
pub(super) const OBLIQUE: f64 = 0.2125;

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

/// A text style, and the CJK face that a run of CJK text selected.
///
/// `cjk` is 0 when each character takes the first face of the fallback
/// chain that has it. A different value names a chain of
/// [`Fonts::cjk_run_font`] that puts one CJK face first, so that a paragraph
/// of Chinese or Japanese text keeps one face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Font {
    style: Style,
    cjk: u16,
}

impl Font {
    pub(crate) const REGULAR: Font = Font::of(Style::Regular);
    pub(crate) const BOLD: Font = Font::of(Style::Bold);
    pub(crate) const OBLIQUE: Font = Font::of(Style::Oblique);
    pub(crate) const BOLD_OBLIQUE: Font = Font::of(Style::BoldOblique);
    pub(crate) const MONO: Font = Font::of(Style::Mono);
    #[cfg(test)]
    pub(crate) const MONO_BOLD: Font = Font::of(Style::MonoBold);

    const fn of(style: Style) -> Font {
        Font { style, cjk: 0 }
    }

    /// Selects the style.
    pub(super) fn pick(bold: bool, italic: bool, mono: bool) -> Font {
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
    pub(super) fn with_cjk(self, cjk: u16) -> Font {
        Font { cjk, ..self }
    }

    /// The CJK chain of this font, 0 for the default chains.
    pub(super) fn cjk(self) -> u16 {
        self.cjk
    }

    fn index(self) -> usize {
        self.style as usize
    }

    /// The fallback chain: 0 regular, 1 bold, 2 monospaced.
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
    pub(crate) fn glyph_width(self, byte: u8) -> u16 {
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
pub(super) enum FontClass {
    Sans,
    Serif,
}

impl FontClass {
    pub(super) fn opposite(self) -> Self {
        match self {
            Self::Sans => Self::Serif,
            Self::Serif => Self::Sans,
        }
    }
}

/// Infers the typographic class (`Sans` or `Serif`) from a font family or
/// PostScript name, returning `None` when the name carries no known marker.
pub(super) fn classify_font_name(name: &str) -> Option<FontClass> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("sans") {
        return Some(FontClass::Sans);
    }
    if [
        "serif",
        "song",
        "ming",
        "mincho",
        "hiramin",
        "myungjo",
        "myeongjo",
        "batang",
        "gungsuh",
        "fangsong",
        "kaiti",
        "ukai",
        "uming",
        "times",
        "georgia",
        "garamond",
        "palatino",
        "baskerville",
        "charter",
        "cambria",
        "hoefler",
        "iowan",
        "cochin",
        "didot",
        "newyork",
        "new york",
    ]
    .iter()
    .any(|tok| lower.contains(tok))
    {
        return Some(FontClass::Serif);
    }
    if [
        "heiti",
        "hei",
        "gothic",
        "kaku",
        "maru",
        "pingfang",
        "yahei",
        "jhenghei",
        "meiryo",
        "gulim",
        "dotum",
        "malgun",
        "dengxian",
        "osaka",
        "kosugi",
        "arimo",
        "helvetica",
        "arial",
        "inter",
        "roboto",
        "avenir",
        "optima",
        "sfpro",
    ]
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
pub(super) fn classify_face(face: &FaceData) -> FontClass {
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
pub(super) enum Role {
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
pub(super) struct Face {
    pub(super) data: Arc<FaceData>,
    /// The used glyphs with their Unicode text.
    pub(super) used: GlyphSet,
    /// `true` when the face has a bold design.
    pub(super) bold: bool,
    /// `true` when all glyphs have one width.
    pub(super) mono: bool,
    /// Optical font-size multiplier relative to the primary font (`1.0` for no
    /// adjustment).
    pub(super) scale: f64,
    /// `true` when this face is a CJK/script fallback without a native italic
    /// design and should remain upright rather than receiving synthetic slant
    /// (matching xeCJK).
    pub(super) no_synthetic_italic: bool,
}

/// A PDF font resource: a face with synthetic styles.
pub(super) struct Variant {
    pub(super) face: usize,
    /// Synthetic bold: fill and stroke.
    pub(super) bold: bool,
    /// Synthetic oblique: a skewed text matrix.
    pub(super) italic: bool,
    /// The resource name, for example `F1`.
    pub(super) name: String,
}

/// A run of glyphs of one font resource. Each glyph has its adjustment
/// after it in 1/1000 em, as the `TJ` operator takes it.
pub(super) struct GlyphRun {
    pub(super) variant: usize,
    pub(super) glyphs: Vec<(u16, i32)>,
    /// Optical size multiplier for this run (`1.0` for primary/core faces).
    pub(super) scale: f64,
    /// The text of a glyph that an earlier character already maps to in
    /// `/ToUnicode`. The run has only this glyph, and the content stream
    /// gives the text as `/ActualText`.
    pub(super) actual: Option<String>,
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
pub(super) struct Extent {
    pub(super) width: f64,
    pub(super) ascent: f64,
    pub(super) descent: f64,
}

type PunctMetricsEntry = (f64, Option<(f64, f64)>, bool);
type BoxMetricsCache = HashMap<(u32, char), Option<PunctMetricsEntry>>;
type CharFastCache = HashMap<(u32, char), Option<(usize, u16, f64)>>;

/// A stack and the face index of each stack entry.
type Chain = (FontStack, Vec<usize>);

/// A fallback chain of one family with one CJK face moved ahead of the
/// other CJK faces. [`Font::cjk`] names it.
struct CjkChain {
    family: usize,
    face: usize,
    chain: Chain,
    /// The same change of the CJK-first chain, when the set has one.
    cjk_first: Option<Chain>,
}

/// The faces, the fallback chains and the glyph use of one document.
pub(super) struct Fonts {
    pub(super) faces: Vec<Face>,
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
    pub(super) variants: Vec<Variant>,
    by_variant: Vec<((usize, bool, bool), usize)>,
    /// The cached widths of each style and CJK chain, at the index
    /// `cjk * 8 + style`.
    widths: Vec<HashMap<String, f64>>,
    box_metrics: BoxMetricsCache,
    char_fast: CharFastCache,
    missing: Vec<char>,
    complex: Vec<&'static str>,
    /// The number of resource names after `F6`.
    extra_names: usize,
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

impl Fonts {
    /// Makes the font set with the core faces only.
    pub(super) fn core() -> Result<Self> {
        Self::with_extras(Vec::new())
    }

    /// Makes the font set with the core faces, the font packs in the user
    /// data directory and the font files that `explicit` names. Only native
    /// mode reads files; compat mode uses the core faces only. A file that
    /// does not load gives the warning `W_PDF_FONT_UNAVAILABLE`.
    ///
    /// `lang` orders the CJK font packs by the document language and, when
    /// the pack of that language is absent and the host is not sandboxed,
    /// lets an installed system font take its place. Compat mode reads no
    /// font files.
    #[cfg(test)]
    pub(super) fn load(
        context: &mut Context,
        explicit: &[(Role, FontFile)],
        lang: Option<CjkLang>,
    ) -> Result<Self> {
        Self::load_for_text(context, explicit, lang, "", &[])
    }

    /// Loads the font set like [`Fonts::load`] and resolves system fallback
    /// faces on demand for any grapheme cluster in `doc_text` not covered by
    /// the selected, core, or pack fonts. A name in `css_families` that no
    /// loaded face covers gets the installed system font of that family.
    pub(super) fn load_for_text(
        context: &mut Context,
        explicit: &[(Role, FontFile)],
        lang: Option<CjkLang>,
        doc_text: &str,
        css_families: &[String],
    ) -> Result<Self> {
        let mut extras: Vec<(Role, Arc<FaceData>)> = Vec::new();
        if !context.compat_mode().is_native() {
            return Self::core();
        }
        let read_limit = FontLimits::default().max_collection_bytes;
        for (role, file) in explicit {
            match read_faces(context, *role, file, true, false, read_limit) {
                Ok(faces) => extras.extend(faces),
                Err(error) if error.bitmap_only => {
                    context.emit_diagnostic(
                        Diagnostic::error("E_PDF_FONT_BITMAP_ONLY", error.reason.clone())
                            .with_help(
                                "Use a TrueType (`glyf`) or OpenType (`CFF`) vector font, or render with an external engine such as `--pdf-engine=lualatex` or `--pdf-engine=weasyprint`.",
                            ),
                    );
                    return Err(pdf_err(error.reason));
                }
                Err(error) => {
                    let help = if error.missing && context.host().is_sandboxed() {
                        "With --sandbox, only the font files that the command line names with -V or -M load, for example `-V mainfont=/path/font.ttc`."
                    } else {
                        "Give the path of a TrueType or OpenType font file or collection (.ttf, .otf, .ttc, .otc). Add `#N` to select face N of a collection."
                    };
                    context.emit_diagnostic(
                        Diagnostic::warning(
                            "W_PDF_FONT_UNAVAILABLE",
                            format!(
                                "The embedded PDF engine cannot load the font file {} ({}). It uses the core fonts.",
                                file.path, error.reason
                            ),
                        )
                        .with_help(help),
                    );
                }
            }
        }
        let main_explicit = extras
            .iter()
            .find(|(role, _)| *role == Role::Main)
            .map(|(_, face)| Arc::clone(face));
        let body_class = main_explicit
            .as_ref()
            .map_or(FontClass::Sans, |face| classify_face(face));
        let main_weight = main_explicit
            .as_ref()
            .map_or(400u16, |face| face.face().style().weight);
        let main_family_key = main_explicit
            .as_ref()
            .and_then(|face| face.family_name())
            .map(normalize_font_key)
            .filter(|k| !k.is_empty());
        let user_data_dir = context.state.user_data_dir.clone();
        // A pack for the document's language and font class makes system
        // discovery unnecessary. Discovery stays in native mode and never
        // reads a file under `--sandbox`.
        let discovered = match lang {
            Some(lang)
                if !primary_pack_matches_class(
                    context,
                    user_data_dir.as_deref(),
                    lang,
                    body_class,
                ) =>
            {
                system_fonts::discover(context, lang, body_class)
            }
            _ => Vec::new(),
        };
        // Pair the CJK fallback class (sans or serif) with the Latin body
        // font first, and a dedicated CJK family before a pan-Unicode font.
        let (system, mut system_faces, system_matches_class) =
            match choose_system_font(context, &discovered, body_class) {
                Some((file, mut faces)) => {
                    let matches = faces
                        .first()
                        .is_some_and(|(_, face)| classify_face(face) == body_class);
                    if let Some(cjk_lang) = lang
                        && !faces.iter().any(|(role, _)| *role == Role::FallbackBold)
                    {
                        let bold_files =
                            system_fonts::discover_bold(context, cjk_lang, body_class, &file.path);
                        if let Some(bold_face) =
                            choose_system_bold_face(context, &bold_files, body_class)
                        {
                            faces.push((Role::FallbackBold, bold_face));
                        }
                    }
                    (vec![file], Some(faces), matches)
                }
                None => (Vec::new(), None, false),
            };
        // Optional packs load in language-aware fallback order, with the
        // discovered system font after the pack of the document language (or
        // ahead of the sans-only packs when the body font is serif and a serif
        // system font was found). A missing pack is silent, while an existing
        // pack that fails to read or parse emits `W_PDF_FONT_UNAVAILABLE`.
        let prefer_system_first = body_class == FontClass::Serif && system_matches_class;
        let mut fallback_list = fallback_files(user_data_dir.as_deref(), lang, system);
        if prefer_system_first
            && let Some(pos) = fallback_list.iter().position(|file| file.lang.is_some())
        {
            let sys = fallback_list.remove(pos);
            fallback_list.insert(0, sys);
        }
        for file in fallback_list {
            if file.lang.is_some() {
                if let Some(faces) = system_faces.take() {
                    extras.extend(faces);
                }
                continue;
            }
            match read_faces(context, Role::Fallback, &file, false, false, read_limit) {
                Ok(faces) => extras.extend(faces),
                Err(error) if error.missing => {}
                Err(error) => {
                    context.emit_diagnostic(
                        Diagnostic::warning(
                            "W_PDF_FONT_UNAVAILABLE",
                            format!(
                                "The embedded PDF engine cannot load the font pack {} ({}).",
                                file.path, error.reason
                            ),
                        )
                        .with_help(
                            "Check the file permissions or reinstall the font pack with `weavon setup --fonts`.",
                        ),
                    );
                }
            }
        }

        add_css_family_faces(context, css_families, &mut extras, read_limit);

        let mut scaled_extras: Vec<(Role, Arc<FaceData>, f64)> = extras
            .into_iter()
            .map(|(role, face)| (role, face, 1.0))
            .collect();

        // Multi-script on-demand discovery: only runs when `doc_text` contains
        // at least one grapheme cluster uncovered by the current fonts. Pure
        // Latin documents with default fonts skip this completely.
        if !doc_text.is_empty() {
            let core = core_faces()?;
            let primary_face = main_explicit
                .clone()
                .unwrap_or_else(|| Arc::clone(&core[0]));
            let prefer_before_core_sans = main_explicit.is_some() && body_class == FontClass::Serif;
            let primary_cjk = scaled_extras
                .iter()
                .find(|(role, _, _)| *role == Role::Fallback)
                .map(|(_, face, _)| Arc::clone(face));
            let mut existing_regular: Vec<Arc<FaceData>> = Vec::new();
            if let Some(main) = &main_explicit {
                existing_regular.push(Arc::clone(main));
            }
            if !prefer_before_core_sans {
                existing_regular.push(Arc::clone(&core[0]));
            }
            for (role, face, _) in &scaled_extras {
                if matches!(role, Role::Fallback | Role::StyledFallback | Role::Family) {
                    existing_regular.push(Arc::clone(face));
                }
            }
            let extra_fallbacks = font_index::discover_for_uncovered_clusters(
                context,
                doc_text,
                &existing_regular,
                &primary_face,
                primary_cjk.as_ref(),
                lang,
                body_class,
                main_weight,
                main_family_key.as_deref(),
                prefer_before_core_sans,
            );
            scaled_extras.extend(extra_fallbacks);
        }

        Self::with_extras_scaled(scaled_extras)
    }

    /// Makes the font set from the core faces and extra faces.
    pub(super) fn with_extras(extras: Vec<(Role, Arc<FaceData>)>) -> Result<Self> {
        Self::with_extras_scaled(
            extras
                .into_iter()
                .map(|(role, data)| (role, data, 1.0))
                .collect(),
        )
    }

    /// Makes the font set from the core faces and extra faces with per-face
    /// optical size multipliers.
    pub(super) fn with_extras_scaled(extras: Vec<(Role, Arc<FaceData>, f64)>) -> Result<Self> {
        let core = core_faces()?;
        let all_extras = extras.clone();
        let mut faces: Vec<Face> = core
            .iter()
            .enumerate()
            .map(|(index, data)| Face {
                data: Arc::clone(data),
                used: GlyphSet::new(),
                bold: index == 1,
                mono: index == 2,
                scale: 1.0,
                no_synthetic_italic: false,
            })
            .collect();
        let mut main = None;
        let mut main_bold = None;
        // True while the faces come from the file of the selected `mainfont`:
        // only that file gives the bold face of `mainfont`.
        let mut in_main_file = false;
        let mut mono = None;
        let mut styled_fallbacks = Vec::new();
        let mut styled_fallbacks_bold = Vec::new();
        let mut fallbacks = Vec::new();
        let mut fallbacks_bold = Vec::new();
        for (role, data, scale) in extras {
            if data.is_bitmap_only() {
                let label = data
                    .postscript_name()
                    .or_else(|| data.family_name())
                    .unwrap_or("font");
                return Err(pdf_err(format!(
                    "The font '{label}' is bitmap-only (sbix/CBDT/CBLC) without embeddable vector outlines (glyf/CFF) and cannot be embedded in PDF."
                )));
            }
            let name = data.postscript_name().unwrap_or("").to_ascii_lowercase();
            let fixed = data.face().metrics().is_fixed_pitch;
            let bold = data.face().style().is_bold() || name.contains("bold");
            let no_synthetic_italic =
                matches!(role, Role::Fallback | Role::FallbackBold) && !data.face().style().italic;
            faces.push(Face {
                data,
                used: GlyphSet::new(),
                bold,
                mono: fixed,
                scale: if scale.is_finite() && scale > 0.0 {
                    scale
                } else {
                    1.0
                },
                no_synthetic_italic,
            });
            let index = faces.len() - 1;
            let selects_main = role == Role::Main && main.is_none();
            match role {
                Role::Main if selects_main => main = Some(index),
                Role::MainBold if in_main_file && main_bold.is_none() => main_bold = Some(index),
                Role::Mono if mono.is_none() => mono = Some(index),
                Role::MainBold => {}
                Role::StyledFallback => styled_fallbacks.push(index),
                Role::StyledFallbackBold => styled_fallbacks_bold.push(index),
                Role::FallbackBold => fallbacks_bold.push(index),
                _ => fallbacks.push(index),
            }
            in_main_file = selects_main || (in_main_file && role == Role::MainBold);
        }
        let chain = |first: &[Option<usize>],
                     pre_core: &[usize],
                     core: &[usize],
                     extra_fb: &[usize]|
         -> Vec<usize> {
            first
                .iter()
                .flatten()
                .copied()
                .chain(pre_core.iter().copied())
                .chain(core.iter().copied())
                .chain(extra_fb.iter().copied())
                .chain(fallbacks.iter().copied())
                .collect()
        };
        let styled_bold_chain: Vec<usize> = styled_fallbacks_bold
            .iter()
            .copied()
            .chain(styled_fallbacks.iter().copied())
            .collect();
        let orders = [
            chain(&[main], &styled_fallbacks, &[0], &[]),
            chain(
                &[main_bold, main],
                &styled_bold_chain,
                &[1, 0],
                &fallbacks_bold,
            ),
            chain(&[mono], &[], &[2, 0], &[]),
        ];
        let build_stack = |order: Vec<usize>| {
            let mut stack = FontStack::new();
            for &index in &order {
                if let Some(face) = faces.get(index) {
                    stack.push(Arc::clone(&face.data));
                }
            }
            (stack, order)
        };
        let stacks = orders.map(&build_stack);
        // A core face never answers a `font-family` name, so a name of a
        // bundled family keeps the bundled stacks. Each face answers both
        // its family name and its PostScript name.
        let mut families: Vec<(String, Vec<usize>)> = Vec::new();
        for (index, face) in faces.iter().enumerate().skip(CORE_FACE_COUNT) {
            let mut keys = Vec::new();
            push_face_keys(&face.data, &mut keys);
            for key in keys {
                match families.iter_mut().find(|(known, _)| *known == key) {
                    Some((_, indexes)) => indexes.push(index),
                    None => families.push((key, vec![index])),
                }
            }
        }
        let cjk_stacks = if fallbacks.is_empty()
            && fallbacks_bold.is_empty()
            && styled_fallbacks.is_empty()
            && styled_fallbacks_bold.is_empty()
        {
            None
        } else {
            let cjk_chain = |extra_fb: &[usize],
                             styled: &[usize],
                             first: &[Option<usize>],
                             core: &[usize]|
             -> Vec<usize> {
                extra_fb
                    .iter()
                    .copied()
                    .chain(fallbacks.iter().copied())
                    .chain(styled.iter().copied())
                    .chain(first.iter().flatten().copied())
                    .chain(core.iter().copied())
                    .collect()
            };
            let cjk_orders = [
                cjk_chain(&[], &styled_fallbacks, &[main], &[0]),
                cjk_chain(
                    &fallbacks_bold,
                    &styled_bold_chain,
                    &[main_bold, main],
                    &[1, 0],
                ),
                cjk_chain(&[], &[], &[mono], &[2, 0]),
            ];
            Some(cjk_orders.map(&build_stack))
        };
        Ok(Fonts {
            faces,
            stacks,
            cjk_stacks,
            cjk_chains: Vec::new(),
            cjk_runs: false,
            variants: Vec::new(),
            by_variant: Vec::new(),
            widths: Vec::new(),
            box_metrics: HashMap::new(),
            char_fast: HashMap::new(),
            missing: Vec::new(),
            complex: Vec::new(),
            extra_names: 0,
            extras: all_extras,
            families,
        })
    }

    /// Makes the font set again, without glyph use and without the face
    /// `face`. The text then uses the next face of each fallback chain.
    pub(super) fn without(&self, face: &Arc<FaceData>) -> Result<Self> {
        let mut fonts = Self::with_extras_scaled(
            self.extras
                .iter()
                .filter(|(_, data, _)| !Arc::ptr_eq(data, face))
                .cloned()
                .collect(),
        )?;
        fonts.cjk_runs = self.cjk_runs;
        Ok(fonts)
    }

    /// `true` when a run of CJK text selects one face for the full run.
    pub(super) fn cjk_runs(&self) -> bool {
        self.cjk_runs
    }

    /// Lets each run of CJK text select one face for the full run. Use it
    /// when the document has no CJK `lang`.
    pub(super) fn set_cjk_runs(&mut self, on: bool) {
        self.cjk_runs = on;
    }

    /// Returns `font` with the CJK chain for the CJK text `run`, or `font`
    /// itself when the default chain is correct.
    ///
    /// A run of Chinese or Japanese text keeps one face: the face of the
    /// chain that has the most characters of the run, and of these faces the
    /// first. Without this rule, a Japanese face that is first in the chain
    /// gives most characters of a Chinese paragraph, and a Chinese face
    /// gives the characters that the Japanese face does not have. The
    /// characters that the selected face does not have use the chain after
    /// it.
    pub(super) fn cjk_run_font(&mut self, font: Font, run: &str) -> Font {
        let font = font.with_cjk(0);
        if !self.cjk_runs {
            return font;
        }
        let family = font.family();
        let (stack, order) = &self.stacks[family];
        let mut chars: Vec<char> = run.chars().filter(|&c| is_han_run_char(c)).collect();
        chars.sort_unstable();
        chars.dedup();
        let mut default_pos: Option<usize> = None;
        let mut one_face = true;
        let mut first_cjk = usize::MAX;
        for &c in &chars {
            if let Some((pos, _)) = stack.resolve_char(c) {
                first_cjk = first_cjk.min(pos);
                match default_pos {
                    None => default_pos = Some(pos),
                    Some(p) if p != pos => one_face = false,
                    Some(_) => {}
                }
            }
        }
        if one_face {
            return font;
        }
        let faces: Vec<weavon_font::Face<'_>> = stack.faces.iter().map(|f| f.face()).collect();
        // A dedicated CJK face wins over a pan-Unicode face, such as Arial
        // Unicode, that has the same number of characters.
        let mut best: Option<(usize, (usize, bool))> = None;
        for (pos, face) in faces.iter().enumerate() {
            let count = chars.iter().filter(|&&c| face.glyph(c).is_some()).count();
            let dedicated = order
                .get(pos)
                .and_then(|&index| self.faces.get(index))
                .is_some_and(|entry| !is_generic_unicode_fallback(&entry.data));
            let rank = (count, dedicated);
            if count > 0 && best.is_none_or(|(_, n)| rank > n) {
                best = Some((pos, rank));
            }
        }
        let Some((best_pos, _)) = best else {
            return font;
        };
        if best_pos == first_cjk {
            // The face that is first in the chain already has the most
            // characters. The other characters need the chain after it.
            return font;
        }
        let Some(&face) = order.get(best_pos) else {
            return font;
        };
        if let Some(index) = self
            .cjk_chains
            .iter()
            .position(|chain| chain.family == family && chain.face == face)
        {
            return font.with_cjk(u16::try_from(index + 1).unwrap_or(0));
        }
        let Ok(id) = u16::try_from(self.cjk_chains.len() + 1) else {
            return font;
        };
        let moved = |chain: &Chain| -> Chain {
            let (stack, order) = chain;
            let first = chars
                .iter()
                .filter_map(|&c| stack.resolve_char(c).map(|(pos, _)| pos))
                .min()
                .unwrap_or(0);
            let mut order: Vec<usize> = order.clone();
            if let Some(from) = order.iter().position(|&index| index == face)
                && from > first
            {
                let index = order.remove(from);
                order.insert(first, index);
            }
            let mut stack = FontStack::new();
            for &index in &order {
                if let Some(entry) = self.faces.get(index) {
                    stack.push(Arc::clone(&entry.data));
                }
            }
            (stack, order)
        };
        let chain = moved(&self.stacks[family]);
        let cjk_first = self
            .cjk_stacks
            .as_ref()
            .map(|stacks| moved(&stacks[family]));
        self.cjk_chains.push(CjkChain {
            family,
            face,
            chain,
            cjk_first,
        });
        font.with_cjk(id)
    }

    /// Returns the font resource of a face in a style, and makes it on
    /// first use. The core resources keep fixed names: `F1` Arimo, `F2`
    /// Arimo Bold, `F3` and `F4` their oblique forms, `F5` Cousine and `F6`
    /// Cousine with synthetic bold.
    fn variant(&mut self, face: usize, font: Font) -> usize {
        let bold = font.bold() && !self.faces.get(face).is_some_and(|f| f.bold);
        let italic = font.italic() && !self.faces.get(face).is_some_and(|f| f.no_synthetic_italic);
        if let Some(&(_, known)) = self
            .by_variant
            .iter()
            .find(|&&(k, _)| k == (face, bold, italic))
        {
            return known;
        }
        let name = match (face, bold, italic) {
            (0, false, false) => "F1".to_owned(),
            (1, false, false) => "F2".to_owned(),
            (0, false, true) => "F3".to_owned(),
            (1, false, true) => "F4".to_owned(),
            (2, false, false) => "F5".to_owned(),
            (2, true, false) => "F6".to_owned(),
            _ => {
                self.extra_names += 1;
                format!("F{}", 6 + self.extra_names)
            }
        };
        self.variants.push(Variant {
            face,
            bold,
            italic,
            name,
        });
        let index = self.variants.len() - 1;
        self.by_variant.push(((face, bold, italic), index));
        index
    }

    /// Places the glyphs of a text in visual order after NFC normalization.
    fn place<'a>(
        &self,
        text: &'a str,
        font: Font,
        dir: Direction,
    ) -> (Vec<Placed>, Vec<char>, Cow<'a, str>) {
        self.place_with_cjk_pref(text, font, dir, false)
    }

    /// Returns the chain of the face `index`, which holds only that face, so
    /// the glyphs of a `font-family` face never come from another face.
    fn family_chain(&self, index: usize) -> Option<Chain> {
        let face = self.family_face(index)?;
        let mut stack = FontStack::new();
        stack.push(Arc::clone(&face.data));
        Some((stack, vec![index]))
    }

    fn stack_for(&self, font: Font, prefer_cjk: bool) -> &Chain {
        if let Some(chain) = usize::from(font.cjk)
            .checked_sub(1)
            .and_then(|index| self.cjk_chains.get(index))
        {
            return match &chain.cjk_first {
                Some(cjk_first) if prefer_cjk => cjk_first,
                _ => &chain.chain,
            };
        }
        if prefer_cjk && let Some(cjk) = &self.cjk_stacks {
            &cjk[font.family()]
        } else {
            &self.stacks[font.family()]
        }
    }

    /// Places the glyphs of a text in visual order after NFC normalization,
    /// optionally resolving shared punctuation from CJK fallback faces first.
    fn place_with_cjk_pref<'a>(
        &self,
        text: &'a str,
        font: Font,
        dir: Direction,
        prefer_cjk: bool,
    ) -> (Vec<Placed>, Vec<char>, Cow<'a, str>) {
        let norm = normalize_nfc(text);
        let (stack, order) = self.stack_for(font, prefer_cjk);
        self.place_in(norm, stack, order, dir)
    }

    /// Places the glyphs of the NFC text `norm` with the chain `stack`, whose
    /// entries are the face indexes in `order`.
    fn place_in<'a>(
        &self,
        norm: Cow<'a, str>,
        stack: &FontStack,
        order: &[usize],
        dir: Direction,
    ) -> (Vec<Placed>, Vec<char>, Cow<'a, str>) {
        let shaped = shape(&norm, stack, dir);
        let primary = order.first().copied().unwrap_or(0);
        let mut placed = Vec::with_capacity(shaped.glyphs.len());
        for glyph in &shaped.glyphs {
            let Some(&face) = order.get(glyph.face) else {
                continue;
            };
            let Some(face_entry) = self.faces.get(face) else {
                continue;
            };
            let scale = face_entry.scale;
            let mut entry = Placed {
                face,
                glyph: glyph.glyph.0,
                advance: 0.0,
                kern: 0.0,
                raw_kern: 0.0,
                scale,
                cluster: glyph.cluster.clone(),
                substitute: false,
                mirrored: glyph.mirrored,
            };
            let data = face_entry.data.face();
            let upem = f64::from(data.units_per_em().max(1));
            if glyph.glyph.0 == 0 {
                // PDF/A forbids `.notdef`: a missing glyph becomes `?`, and
                // a missing control character draws nothing.
                let visible = norm
                    .get(glyph.cluster.clone())
                    .and_then(|s| s.chars().next())
                    .is_some_and(|c| !c.is_control() && !is_format(c));
                let Some(primary_entry) = self.faces.get(primary) else {
                    continue;
                };
                let primary_face = primary_entry.data.face();
                let Some(question) = primary_face.glyph('?').filter(|_| visible) else {
                    continue;
                };
                entry.face = primary;
                entry.glyph = question.0;
                entry.scale = 1.0;
                entry.substitute = true;
                entry.mirrored = false;
                entry.advance = f64::from(primary_face.advance(question))
                    / f64::from(primary_face.units_per_em().max(1));
            } else {
                let raw_adv = f64::from(glyph.advance) / upem;
                let raw_kern = f64::from(glyph.kern) / upem;
                entry.raw_kern = raw_kern;
                if scale == 1.0 {
                    entry.advance = raw_adv;
                    entry.kern = raw_kern;
                } else {
                    entry.advance = raw_adv * scale;
                    entry.kern = raw_kern * scale;
                }
            }
            placed.push(entry);
        }
        (placed, shaped.missing_chars, norm)
    }

    /// Returns `true` when at least one fallback font face is loaded ahead of
    /// the core Latin fonts for CJK-preferred shared punctuation lookup.
    pub(super) fn has_cjk_fallback(&self) -> bool {
        self.cjk_stacks.is_some()
    }

    /// Returns `true` when a face of the fallback chain of `font` has `c`.
    pub(super) fn covers(&self, c: char, font: Font) -> bool {
        self.stacks[font.family()].0.resolve_char(c).is_some()
    }

    /// Returns `(advance_em, gpos_halfwidth_trims, centered_hint)` for `c` in
    /// `font`, querying OpenType `GPOS` `halt`/`palt` first and recording
    /// whether the glyph is centered in its em-box (for Traditional Chinese
    /// fullwidth stops/commas when `GPOS` is absent). Cached per `(font, c)`.
    pub(super) fn char_punct_metrics_with_cjk_pref(
        &mut self,
        c: char,
        font: Font,
        prefer_cjk: bool,
    ) -> Option<PunctMetricsEntry> {
        let prefer = prefer_cjk && self.cjk_stacks.is_some();
        let key = (
            (u32::from(font.cjk) << 4) | (font.family() as u32) | if prefer { 8 } else { 0 },
            c,
        );
        if let Some(&cached) = self.box_metrics.get(&key) {
            return cached;
        }
        let (stack, order) = self.stack_for(font, prefer);
        let computed = stack.resolve_char(c).and_then(|(stack_idx, gid)| {
            let face_idx = *order.get(stack_idx)?;
            let face_entry = self.faces.get(face_idx)?;
            let data = face_entry.data.face();
            let upem = f64::from(data.units_per_em().max(1));
            let scale = face_entry.scale;
            let raw_adv = f64::from(data.advance(gid)) / upem;
            let adv = if scale == 1.0 {
                raw_adv
            } else {
                raw_adv * scale
            };
            let gpos_trims = data.punct_halfwidth_adjust(gid).map(|(xp, xa)| {
                let left = (f64::from(-xp) / upem).max(0.0);
                let right = (f64::from(xp.saturating_sub(xa)) / upem).max(0.0);
                if scale == 1.0 {
                    (left, right)
                } else {
                    (left * scale, right * scale)
                }
            });
            let centered_hint = if let Some(rect) = data.bbox(gid) {
                let left = (f64::from(rect.x_min) / upem).max(0.0);
                let right = (raw_adv - f64::from(rect.x_max) / upem).max(0.0);
                left >= 0.22 * raw_adv && right >= 0.22 * raw_adv
            } else {
                let left = (f64::from(data.lsb(gid)) / upem).max(0.0);
                left >= 0.22 * raw_adv && left <= 0.38 * raw_adv
            };
            Some((adv, gpos_trims, centered_hint))
        });
        if self.box_metrics.len() >= 4096 {
            self.box_metrics.clear();
        }
        self.box_metrics.insert(key, computed);
        computed
    }

    /// Returns the OpenType `GPOS` `chws` advance adjustment in em for adjacent
    /// punctuation characters `(a, b)` when both resolve in the same face and
    /// that face defines `chws` for the pair.
    pub(super) fn pair_chws_em(
        &self,
        a: char,
        b: char,
        font: Font,
        prefer_cjk: bool,
    ) -> Option<f64> {
        let prefer = prefer_cjk && self.cjk_stacks.is_some();
        let (stack, order) = self.stack_for(font, prefer);
        let (sa, ga) = stack.resolve_char(a)?;
        let (sb, gb) = stack.resolve_char(b)?;
        if sa != sb {
            return None;
        }
        let face_entry = self.faces.get(*order.get(sa)?)?;
        let data = face_entry.data.face();
        let adj = data.chws_adjust(ga, gb)?;
        Some(f64::from(adj) / f64::from(data.units_per_em().max(1)))
    }

    /// Fast single-character `(face_idx, gid, advance_em)` cache for plain
    /// BMP/non-combining LTR glyphs. Returns `None` for characters that need
    /// NFC composition, complex shaping, RTL mirroring, or fallback `?`.
    fn resolve_char_fast(
        &mut self,
        c: char,
        font: Font,
        prefer_cjk: bool,
    ) -> Option<(usize, u16, f64)> {
        self.resolve_char_fast_in_family(c, font, prefer_cjk, None)
    }

    /// [`Self::resolve_char_fast`] with the face `family` when it is set,
    /// which resolves the character in that face alone.
    fn resolve_char_fast_in_family(
        &mut self,
        c: char,
        font: Font,
        prefer_cjk: bool,
        family: Option<usize>,
    ) -> Option<(usize, u16, f64)> {
        let cp = u32::from(c);
        if c.is_control()
            || is_format(c)
            || matches!(
                cp,
                0x0300..=0x036F
                    | 0x0590..=0x08FF
                    | 0x1AB0..=0x1AFF
                    | 0x1DC0..=0x1DFF
                    | 0x20D0..=0x20FF
                    | 0x3099..=0x309A
                    | 0xFB1D..=0xFEFF
            )
            || needs_complex_shaper(c).is_some()
        {
            return None;
        }
        let prefer = prefer_cjk && self.cjk_stacks.is_some();
        let key = (
            (u32::from(font.cjk) << 4) | (font.family() as u32) | if prefer { 8 } else { 0 },
            c,
        );
        if family.is_none()
            && let Some(&cached) = self.char_fast.get(&key)
        {
            return cached;
        }
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        let computed = if matches!(normalize_nfc(s), Cow::Owned(_)) {
            None
        } else if let Some(index) = family {
            let face = self.family_face(index)?;
            let data = face.data.face();
            data.glyph(c).map(|gid| {
                let adv = f64::from(data.advance(gid)) / f64::from(data.units_per_em().max(1));
                (index, gid.0, adv)
            })
        } else {
            let (stack, order) = self.stack_for(font, prefer);
            stack.resolve_char(c).and_then(|(stack_idx, gid)| {
                let face_idx = *order.get(stack_idx)?;
                let data = self.faces.get(face_idx)?.data.face();
                let adv = f64::from(data.advance(gid)) / f64::from(data.units_per_em().max(1));
                Some((face_idx, gid.0, adv))
            })
        };
        if self.char_fast.len() >= 8192 {
            self.char_fast.clear();
        }
        self.char_fast.insert(key, computed);
        computed
    }

    /// Returns `true` when adjacent characters `(a, b)` in `(font, prefer_cjk)`
    /// have zero pairwise kerning, resolved in the face `family` when it is
    /// set. The check is O(1) when the resolved face has no `GPOS`/`kern`.
    pub(super) fn pair_has_zero_kern_in_family(
        &mut self,
        a: char,
        b: char,
        font: Font,
        prefer_cjk: bool,
        family: Option<usize>,
    ) -> bool {
        let Some((fa, ga, _)) = self.resolve_char_fast_in_family(a, font, prefer_cjk, family)
        else {
            return false;
        };
        let Some((fb, gb, _)) = self.resolve_char_fast_in_family(b, font, prefer_cjk, family)
        else {
            return false;
        };
        if fa != fb {
            return true;
        }
        let Some(face_entry) = self.faces.get(fa) else {
            return false;
        };
        let data = face_entry.data.face();
        if !data.has_kerning() {
            return true;
        }
        data.kern(GlyphId(ga), GlyphId(gb)) == 0
    }

    /// Resolves a single plain LTR character directly to `(variant_idx, gid)`
    /// and records its glyph use without shaping or string formatting. Returns
    /// `None` when the character requires `/ActualText`, synthetic styling, or
    /// the general shaping path.
    pub(super) fn resolve_single_glyph_cjk(
        &mut self,
        c: char,
        font: Font,
        prefer_cjk: bool,
    ) -> Option<(usize, u16)> {
        self.resolve_single_glyph_in_family(c, font, prefer_cjk, None)
    }

    /// [`Self::resolve_single_glyph_cjk`] with the face `family` when it is
    /// set, which resolves the character in that face alone.
    pub(super) fn resolve_single_glyph_in_family(
        &mut self,
        c: char,
        font: Font,
        prefer_cjk: bool,
        family: Option<usize>,
    ) -> Option<(usize, u16)> {
        let (face_idx, gid, _) = self.resolve_char_fast_in_family(c, font, prefer_cjk, family)?;
        let face_entry = self.faces.get_mut(face_idx)?;
        match face_entry.used.get(&GlyphId(gid)) {
            Some(first) if first.len() != 1 || first[0] != c => return None,
            Some(_) => {}
            None => {
                face_entry.used.insert(GlyphId(gid), vec![c]);
            }
        }
        let variant_idx = self.variant(face_idx, font);
        let variant = self.variants.get(variant_idx)?;
        if variant.bold || variant.italic {
            return None;
        }
        Some((variant_idx, gid))
    }

    /// Returns the PDF resource name (e.g. `"F7"`) of a font variant.
    pub(super) fn variant_name(&self, variant_idx: usize) -> Option<&str> {
        self.variants.get(variant_idx).map(|v| v.name.as_str())
    }

    /// Returns the width of a text at size 1, resolving shared CJK punctuation
    /// from CJK fallback faces first when fallback faces are loaded.
    pub(super) fn measure_prefer_cjk(&mut self, text: &str, font: Font) -> f64 {
        if self.cjk_stacks.is_none() {
            return self.measure(text, font);
        }
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && let Some((_, _, adv)) = self.resolve_char_fast(c, font, true)
        {
            return adv;
        }
        let (placed, _, _) = self.place_with_cjk_pref(text, font, Direction::Ltr, true);
        placed.iter().map(|glyph| glyph.advance + glyph.kern).sum()
    }

    /// Returns the width, the ascent and the descent of a text at size 1.
    /// The call records no glyph use.
    pub(super) fn extent(&self, text: &str, font: Font) -> Extent {
        let (placed, _, _) = self.place(text, font, Direction::Ltr);
        let mut extent = Extent::default();
        for glyph in &placed {
            extent.width += glyph.advance + glyph.kern;
            let Some(face_entry) = self.faces.get(glyph.face) else {
                continue;
            };
            let data = face_entry.data.face();
            let upem = f64::from(data.units_per_em().max(1));
            if let Some(bbox) = data.bbox(GlyphId(glyph.glyph)) {
                let asc = f64::from(bbox.y_max) / upem;
                let desc = -f64::from(bbox.y_min) / upem;
                if glyph.scale == 1.0 {
                    extent.ascent = extent.ascent.max(asc);
                    extent.descent = extent.descent.max(desc);
                } else {
                    extent.ascent = extent.ascent.max(asc * glyph.scale);
                    extent.descent = extent.descent.max(desc * glyph.scale);
                }
            }
        }
        extent
    }

    /// Resolves a CSS `font-family` list to the first face of the first
    /// name that matches a face after the core faces, or to `None` when no
    /// name matches.
    pub(super) fn resolve_family(&self, names: &[String]) -> Option<usize> {
        names.iter().find_map(|name| {
            let key = normalize_font_key(name);
            self.families
                .iter()
                .find(|(known, _)| *known == key)
                .and_then(|(_, indexes)| indexes.first().copied())
        })
    }

    /// Returns the face `index` when it is a face after the core faces.
    pub(super) fn family_face(&self, index: usize) -> Option<&Face> {
        self.faces.get(index).filter(|_| index >= CORE_FACE_COUNT)
    }

    /// Returns the width of a text at size 1 in the face `index`, or the
    /// width in `font` when the index is not a face after the core faces.
    pub(super) fn measure_face(&mut self, text: &str, index: Option<usize>, font: Font) -> f64 {
        match index.and_then(|index| self.family_face(index).map(|_| index)) {
            Some(index) => self.measure_with_face(text, index),
            None => self.measure(text, font),
        }
    }

    /// [`Self::measure_face`] with the CJK-first stack for shared
    /// punctuation. A `font-family` face has no CJK-first stack, so it
    /// measures like [`Self::measure_face`].
    pub(super) fn measure_face_prefer_cjk(
        &mut self,
        text: &str,
        index: Option<usize>,
        font: Font,
    ) -> f64 {
        match index.and_then(|index| self.family_face(index).map(|_| index)) {
            Some(index) => self.measure_with_face(text, index),
            None => self.measure_prefer_cjk(text, font),
        }
    }

    /// Returns the width of a text at size 1 in the face `index`, from the
    /// same glyph placement as the drawing, so the width and the glyphs
    /// agree.
    fn measure_with_face(&self, text: &str, index: usize) -> f64 {
        let Some(face) = self.family_face(index) else {
            return 0.0;
        };
        let mut stack = FontStack::new();
        stack.push(Arc::clone(&face.data));
        let (placed, _, _) = self.place_in(normalize_nfc(text), &stack, &[index], Direction::Ltr);
        placed.iter().map(|glyph| glyph.advance + glyph.kern).sum()
    }

    /// Returns the width of a text at size 1 shaped in the given direction.
    /// The call records no glyph use.
    pub(super) fn measure_with_dir(&self, text: &str, font: Font, dir: Direction) -> f64 {
        let (placed, _, _) = self.place(text, font, dir);
        placed.iter().map(|glyph| glyph.advance + glyph.kern).sum()
    }

    /// Returns the width of a text at size 1, from a cache.
    pub(super) fn measure(&mut self, text: &str, font: Font) -> f64 {
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && let Some((_, _, adv)) = self.resolve_char_fast(c, font, false)
        {
            return adv;
        }
        let slot = usize::from(font.cjk) * 8 + font.index();
        if let Some(&width) = self.widths.get(slot).and_then(|cache| cache.get(text)) {
            return width;
        }
        let width = self.extent(text, font).width;
        if self.widths.len() <= slot {
            self.widths.resize_with(slot + 1, HashMap::new);
        }
        let cache = &mut self.widths[slot];
        if cache.len() >= MAX_CACHED_WIDTHS {
            cache.clear();
        }
        cache.insert(text.into(), width);
        width
    }

    /// Shapes a text, records its glyphs and returns the glyph runs.
    pub(super) fn runs(&mut self, text: &str, font: Font, dir: Direction) -> Vec<GlyphRun> {
        self.runs_with_cjk_pref(text, font, dir, false)
    }

    fn runs_with_cjk_pref(
        &mut self,
        text: &str,
        font: Font,
        dir: Direction,
        prefer_cjk: bool,
    ) -> Vec<GlyphRun> {
        self.runs_in(text, font, dir, prefer_cjk, None)
    }

    /// [`Self::runs_with_cjk_pref`] with the face `family` when it is set,
    /// which shapes the text with that face alone.
    fn runs_in(
        &mut self,
        text: &str,
        font: Font,
        dir: Direction,
        prefer_cjk: bool,
        family: Option<usize>,
    ) -> Vec<GlyphRun> {
        let chain = family.and_then(|index| self.family_chain(index));
        let (placed, missing, norm) = match &chain {
            Some((stack, order)) => self.place_in(normalize_nfc(text), stack, order, dir),
            None => self.place_with_cjk_pref(text, font, dir, prefer_cjk),
        };
        for c in missing {
            if !c.is_control()
                && !is_format(c)
                && !c.is_whitespace()
                && let Err(pos) = self.missing.binary_search(&c)
            {
                self.missing.insert(pos, c);
            }
        }
        let mut runs: Vec<GlyphRun> = Vec::new();
        for glyph in placed {
            let mut chars: Vec<char> = if glyph.substitute {
                vec!['?']
            } else {
                norm.get(glyph.cluster.clone())
                    .map(|s| s.chars().collect())
                    .unwrap_or_default()
            };
            // Only record a complex-shaper warning when at least one glyph of
            // that script actually rendered instead of falling back to `?`.
            if !glyph.substitute {
                for &c in &chars {
                    if let Some(script) = needs_complex_shaper(c)
                        && !self.complex.contains(&script)
                    {
                        self.complex.push(script);
                    }
                }
            }
            // In visual-order RTL PDF streams, multi-character ligatures (such
            // as lam-alef or Allah) must emit their Unicode characters in
            // visual left-to-right order so readers reversing the RTL span
            // recover the logical string cleanly.
            if dir == Direction::Rtl && !glyph.substitute && !glyph.mirrored && chars.len() > 1 {
                chars.reverse();
            }
            // `/ToUnicode` keeps the first text of a glyph. A glyph that a
            // font shares between characters, for example U+2044 and
            // U+2215 in Arimo, gets its other texts as `/ActualText`.
            // A mirrored RTL bracket keeps its visual character in `/ToUnicode`
            // (so LTR uses of the same glyph stay accurate) and always carries
            // its logical character in `/ActualText`.
            let Some(face_entry) = self.faces.get_mut(glyph.face) else {
                continue;
            };
            let used = &mut face_entry.used;
            let actual = if glyph.mirrored && !chars.is_empty() {
                let visual = mirror_bidi_char(chars[0]).unwrap_or(chars[0]);
                if used.get(&GlyphId(glyph.glyph)).is_none() {
                    used.insert(GlyphId(glyph.glyph), vec![visual]);
                }
                Some(chars.iter().collect::<String>())
            } else {
                match used.get(&GlyphId(glyph.glyph)) {
                    Some(first) if *first != chars && !chars.is_empty() => {
                        Some(chars.iter().collect::<String>())
                    }
                    Some(_) => None,
                    None => {
                        used.insert(GlyphId(glyph.glyph), chars);
                        None
                    }
                }
            };
            let variant = self.variant(glyph.face, font);
            let adjust = -(glyph.raw_kern * 1000.0).round() as i32;
            match runs.last_mut() {
                Some(run)
                    if run.variant == variant
                        && (run.scale - glyph.scale).abs() < 1e-6
                        && run.actual.is_none()
                        && actual.is_none() =>
                {
                    run.glyphs.push((glyph.glyph, adjust));
                }
                _ => runs.push(GlyphRun {
                    variant,
                    glyphs: vec![(glyph.glyph, adjust)],
                    scale: glyph.scale,
                    actual,
                }),
            }
        }
        runs
    }

    /// Writes a text object that shows `text` with its baseline origin at
    /// `(x, y)`. `stretch` scales the glyphs vertically.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(super) fn show(
        &mut self,
        out: &mut String,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
        stretch: f64,
    ) {
        self.show_inner(
            out, text, None, font, size, color, at, dir, stretch, false, None,
        );
    }

    /// Writes a text object like [`Fonts::show`] with the face `family` when
    /// it is set, which shapes the text with that face alone.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(super) fn show_in_family(
        &mut self,
        out: &mut String,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
        stretch: f64,
        family: Option<usize>,
    ) {
        self.show_inner(
            out, text, None, font, size, color, at, dir, stretch, false, family,
        );
    }

    /// Writes a text object like [`Fonts::show`], resolving shared CJK marks
    /// (`——`, `……`, `“”`, `‘’`, `·`) from the CJK fallback faces first.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(super) fn show_prefer_cjk(
        &mut self,
        out: &mut String,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
        stretch: f64,
    ) {
        self.show_inner(
            out, text, None, font, size, color, at, dir, stretch, true, None,
        );
    }

    /// Writes a text object that renders `text` visually while wrapping each
    /// glyph run in `/Span << /ActualText ... >> BDC ... EMC` with `actual`
    /// (for example `U+00AD` on discretionary line-break hyphens per ISO
    /// 32000-1 §14.8.2.2.3).
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(super) fn show_with_actual(
        &mut self,
        out: &mut String,
        text: &str,
        actual: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
        stretch: f64,
    ) {
        self.show_inner(
            out,
            text,
            Some(actual),
            font,
            size,
            color,
            at,
            dir,
            stretch,
            false,
            None,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    fn show_inner(
        &mut self,
        out: &mut String,
        text: &str,
        actual_override: Option<&str>,
        font: Font,
        size: f64,
        color: Rgb,
        (x, y): (f64, f64),
        dir: Direction,
        stretch: f64,
        prefer_cjk: bool,
        family: Option<usize>,
    ) {
        let runs = self.runs_in(text, font, dir, prefer_cjk, family);
        if runs.is_empty() {
            return;
        }
        let synthetic = runs
            .iter()
            .any(|run| self.variants.get(run.variant).is_some_and(|v| v.bold));
        let [r, g, b] = color;
        if synthetic {
            out.push_str("q ");
        }
        let _ = write!(out, "BT {} {} {} rg ", Num(r), Num(g), Num(b));
        if synthetic {
            let _ = write!(
                out,
                "{} {} {} RG {} w ",
                Num(r),
                Num(g),
                Num(b),
                Num((size * 0.03).max(0.1))
            );
        }
        let any_italic = runs
            .iter()
            .any(|run| self.variants.get(run.variant).is_some_and(|v| v.italic));
        let all_italic = runs
            .iter()
            .all(|run| self.variants.get(run.variant).is_some_and(|v| v.italic));
        let mixed_italic = any_italic && !all_italic;
        let initial_skew = if all_italic { OBLIQUE * stretch } else { 0.0 };
        if !mixed_italic {
            if initial_skew != 0.0 || (stretch - 1.0).abs() > 1e-6 {
                let _ = write!(
                    out,
                    "1 0 {} {} {} {} Tm ",
                    Num(initial_skew),
                    Num(stretch),
                    Num(x),
                    Num(y)
                );
            } else {
                let _ = write!(out, "{} {} Td ", Num(x), Num(y));
            }
        }
        if let Some(actual) = actual_override {
            let _ = write!(out, "/Span << /ActualText {} >> BDC ", text_string(actual));
        }
        let mut mode = 0;
        let mut cur_x = x;
        for run in &runs {
            let Some(variant) = self.variants.get(run.variant) else {
                continue;
            };
            if mixed_italic {
                let run_skew = if variant.italic {
                    OBLIQUE * stretch
                } else {
                    0.0
                };
                let _ = write!(
                    out,
                    "1 0 {} {} {} {} Tm ",
                    Num(run_skew),
                    Num(stretch),
                    Num(cur_x),
                    Num(y)
                );
            }
            let want = if variant.bold { 2 } else { 0 };
            if want != mode {
                let _ = write!(out, "{want} Tr ");
                mode = want;
            }
            let actual = if actual_override.is_none() {
                run.actual.as_deref()
            } else {
                None
            };
            if let Some(actual) = actual {
                let _ = write!(out, "/Span << /ActualText {} >> BDC ", text_string(actual));
            }
            let run_size = if run.scale == 1.0 {
                size
            } else {
                size * run.scale
            };
            let _ = write!(out, "/{} {} Tf ", variant.name, Num(run_size));
            push_glyphs(out, &run.glyphs);
            if actual.is_some() {
                out.push_str("EMC ");
            }
            if mixed_italic && let Some(face_entry) = self.faces.get(variant.face) {
                let data = face_entry.data.face();
                let upem = f64::from(data.units_per_em().max(1));
                for &(gid, adjust) in &run.glyphs {
                    let adv =
                        f64::from(data.advance(GlyphId(gid))) / upem - f64::from(adjust) / 1000.0;
                    cur_x += adv * size;
                }
            }
        }
        if actual_override.is_some() {
            out.push_str("EMC ");
        }
        out.push_str("ET");
        if synthetic {
            out.push_str(" Q");
        }
        out.push('\n');
    }

    /// Reports the missing glyphs and the scripts that need a complex
    /// shaper, each one time.
    pub(super) fn report(&self, context: &mut Context) {
        for script in &self.complex {
            context.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_SCRIPT_NEEDS_SHAPER",
                    format!("The embedded PDF engine has no complex shaper for {script} text. Rendered glyphs appear without reordering or conjuncts."),
                )
                .with_help("Use an external engine, for example --pdf-engine=lualatex, for this script."),
            );
        }
        type MissingGroup = ((Script, Option<&'static str>), Vec<char>);
        let mut groups: Vec<MissingGroup> = Vec::new();
        for &c in &self.missing {
            let script = Script::of(c);
            let pack = script.pack_for(c);
            let key = (script, pack);
            if let Some((_, chars)) = groups.iter_mut().find(|(k, _)| *k == key) {
                chars.push(c);
            } else {
                groups.push((key, vec![c]));
            }
        }
        groups.sort_cold_by_key(|&(k, _)| k);
        for ((script, pack), chars) in groups {
            let shown: Vec<String> = chars
                .iter()
                .take(8)
                .map(|c| format!("U+{:04X}", u32::from(*c)))
                .collect();
            let more = if chars.len() > 8 { ", ..." } else { "" };
            let count = chars.len();
            let noun = if count == 1 {
                "character"
            } else {
                "characters"
            };
            context.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_GLYPH_MISSING",
                    format!(
                        "No embedded font has a glyph for {count} distinct {} {noun} ({}{more}); missing font: {}. The PDF shows `?`.",
                        script.name(),
                        shown.join(", "),
                        script.missing_font_name()
                    ),
                )
                .with_help(script.help_for(pack)),
            );
        }
    }
}

/// Appends glyph IDs as a `Tj` hex string, or as a `TJ` array when a glyph
/// has an adjustment.
pub(super) fn push_glyphs(out: &mut String, glyphs: &[(u16, i32)]) {
    if glyphs.iter().all(|(_, adjust)| *adjust == 0) {
        out.push('<');
        for (glyph, _) in glyphs {
            let _ = write!(out, "{glyph:04X}");
        }
        out.push_str("> Tj ");
        return;
    }
    out.push_str("[<");
    for (index, (glyph, adjust)) in glyphs.iter().enumerate() {
        let _ = write!(out, "{glyph:04X}");
        if *adjust != 0 && index + 1 < glyphs.len() {
            let _ = write!(out, "> {adjust} <");
        }
    }
    out.push_str(">] TJ ");
}

/// Returns `true` for an invisible formatting character.
fn is_format(c: char) -> bool {
    matches!(u32::from(c), 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0xFEFF | 0xAD)
}

/// The script of a character that no embedded font has, for the warning
/// `W_PDF_GLYPH_MISSING`. A script with a font pack has only the blocks
/// that the pack fonts cover; the cmap tables of the pinned files show the
/// coverage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Script {
    /// Precomposed syllables and compatibility jamo: Nanum Gothic has them.
    Hangul,
    /// Standalone or archaic conjoining jamo that did not compose to Hangul syllables.
    HangulJamo,
    Kana,
    /// The CJK ideographs, radicals, strokes, Bopomofo, punctuation and
    /// fullwidth forms that Chocolate Classical Sans has.
    Han,
    /// The CJK ideographs of the supplementary planes and the DPRK
    /// compatibility ideographs: the packs have only a small part of them.
    RareHan,
    Arabic,
    Hebrew,
    Vietnamese,
    LatinExtended,
    Greek,
    Cyrillic,
    Devanagari,
    Bengali,
    Gurmukhi,
    Gujarati,
    Oriya,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    Sinhala,
    Thai,
    Lao,
    Tibetan,
    Myanmar,
    Khmer,
    Georgian,
    Armenian,
    Ethiopic,
    Math,
    Symbols,
    Emoji,
    Other,
}

impl Script {
    fn of(c: char) -> Script {
        match u32::from(c) {
            0x3131..=0x3163 | 0x3165..=0x318E | 0xAC00..=0xD7A3 => Script::Hangul,
            0x1100..=0x11FF | 0x3164 | 0xA960..=0xA97F | 0xD7B0..=0xD7FF | 0xFFA0..=0xFFDC => {
                Script::HangulJamo
            }
            0x3041..=0x3096 | 0x3099..=0x30FF | 0x31F0..=0x31FF | 0xFF61..=0xFF9F => Script::Kana,
            0x2E80..=0x2E99
            | 0x2E9B..=0x2EF3
            | 0x2F00..=0x2FD5
            | 0x2FF0..=0x2FFF
            | 0x3000..=0x303F
            | 0x3105..=0x312F
            | 0x3190..=0x31E3
            | 0x3200..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFA6D
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE4F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0xFFE8..=0xFFEE => Script::Han,
            0xFA70..=0xFAD9 | 0x20000..=0x3FFFF => Script::RareHan,
            0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF => Script::Arabic,
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => Script::Hebrew,
            0x1EA0..=0x1EF9 | 0x20AB => Script::Vietnamese,
            0x0180..=0x024F | 0x0300..=0x036F | 0x1E00..=0x1E9F | 0x1EFA..=0x1EFF => {
                Script::LatinExtended
            }
            0x0370..=0x03FF | 0x1F00..=0x1FFF => Script::Greek,
            0x0400..=0x052F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => Script::Cyrillic,
            0x0900..=0x097F | 0xA8E0..=0xA8FF => Script::Devanagari,
            0x0980..=0x09FF => Script::Bengali,
            0x0A00..=0x0A7F => Script::Gurmukhi,
            0x0A80..=0x0AFF => Script::Gujarati,
            0x0B00..=0x0B7F => Script::Oriya,
            0x0B80..=0x0BFF => Script::Tamil,
            0x0C00..=0x0C7F => Script::Telugu,
            0x0C80..=0x0CFF => Script::Kannada,
            0x0D00..=0x0D7F => Script::Malayalam,
            0x0D80..=0x0DFF => Script::Sinhala,
            0x0E00..=0x0E7F => Script::Thai,
            0x0E80..=0x0EFF => Script::Lao,
            0x0F00..=0x0FFF => Script::Tibetan,
            0x1000..=0x109F | 0xA9E0..=0xA9FF | 0xAA60..=0xAA7F => Script::Myanmar,
            0x1780..=0x17FF | 0x19E0..=0x19FF => Script::Khmer,
            0x10A0..=0x10FF | 0x1C90..=0x1CBF | 0x2D00..=0x2D2F => Script::Georgian,
            0x0530..=0x058F | 0xFB13..=0xFB17 => Script::Armenian,
            0x1200..=0x139F | 0x2D80..=0x2DDF | 0xAB00..=0xAB2F => Script::Ethiopic,
            0x2190..=0x21FF | 0x2500..=0x25FF | 0x27F0..=0x27FF | 0x2900..=0x297F => {
                Script::Symbols
            }
            0x2200..=0x22FF | 0x27C0..=0x27EF | 0x2980..=0x2AFF | 0x1D400..=0x1D7FF => Script::Math,
            0x2600..=0x27BF | 0x1F000..=0x1FAFF => Script::Emoji,
            _ => Script::Other,
        }
    }

    /// The name of the script in the warning.
    fn name(self) -> &'static str {
        match self {
            Script::Hangul => "Korean (Hangul)",
            Script::HangulJamo => "Korean (Hangul Jamo)",
            Script::Kana => "Japanese (kana)",
            Script::Han => "Chinese/Japanese (CJK)",
            Script::RareHan => "rare CJK ideograph",
            Script::Arabic => "Arabic",
            Script::Hebrew => "Hebrew",
            Script::Vietnamese => "Vietnamese",
            Script::LatinExtended => "Latin Extended",
            Script::Greek => "Greek",
            Script::Cyrillic => "Cyrillic",
            Script::Devanagari => "Devanagari",
            Script::Bengali => "Bengali",
            Script::Gurmukhi => "Gurmukhi",
            Script::Gujarati => "Gujarati",
            Script::Oriya => "Oriya",
            Script::Tamil => "Tamil",
            Script::Telugu => "Telugu",
            Script::Kannada => "Kannada",
            Script::Malayalam => "Malayalam",
            Script::Sinhala => "Sinhala",
            Script::Thai => "Thai",
            Script::Lao => "Lao",
            Script::Tibetan => "Tibetan",
            Script::Myanmar => "Myanmar",
            Script::Khmer => "Khmer",
            Script::Georgian => "Georgian",
            Script::Armenian => "Armenian",
            Script::Ethiopic => "Ethiopic",
            Script::Math => "math symbol",
            Script::Symbols => "arrow or box-drawing symbol",
            Script::Emoji => "emoji or pictograph",
            Script::Other => "other script or Unicode symbol",
        }
    }

    /// Names the font (or font pack / system family) that is missing for this
    /// script so the missing-glyph diagnostic identifies what to install or
    /// supply.
    fn missing_font_name(self) -> &'static str {
        match self {
            Script::Hangul | Script::HangulJamo => {
                "Nanum Gothic or a Korean font (Apple SD Gothic Neo / Malgun Gothic / Noto Sans KR)"
            }
            Script::Kana => "Kosugi or a Japanese font (Hiragino Sans / Meiryo / Noto Sans JP)",
            Script::Han | Script::RareHan => {
                "Chocolate Classical Sans or a CJK font (PingFang / STHeiti / Microsoft YaHei / Noto Sans CJK)"
            }
            Script::Arabic => {
                "Droid Naskh or an Arabic font (Geeza Pro / SF Arabic / Noto Sans Arabic)"
            }
            Script::Hebrew => "a Hebrew font (Arial Hebrew / Noto Sans Hebrew)",
            Script::Vietnamese | Script::LatinExtended => {
                "a Latin Extended font (Arimo / Noto Sans / Liberation Sans)"
            }
            Script::Greek => "a Greek font (Arimo / Times New Roman / Noto Sans)",
            Script::Cyrillic => "a Cyrillic font (Arimo / Times New Roman / Noto Sans)",
            Script::Devanagari => "a Devanagari font (Kohinoor Devanagari / Noto Sans Devanagari)",
            Script::Bengali => "a Bengali font (Kohinoor Bangla / Noto Sans Bengali)",
            Script::Gurmukhi => "a Gurmukhi font (Mukta Mahee / Noto Sans Gurmukhi)",
            Script::Gujarati => "a Gujarati font (Kohinoor Gujarati / Noto Sans Gujarati)",
            Script::Oriya => "an Oriya font (Noto Sans Oriya)",
            Script::Tamil => "a Tamil font (Tamil Sangam MN / Noto Sans Tamil)",
            Script::Telugu => "a Telugu font (Kohinoor Telugu / Noto Sans Telugu)",
            Script::Kannada => "a Kannada font (Noto Sans Kannada)",
            Script::Malayalam => "a Malayalam font (Malayalam Sangam MN / Noto Sans Malayalam)",
            Script::Sinhala => "a Sinhala font (Sinhala Sangam MN / Noto Sans Sinhala)",
            Script::Thai => "a Thai font (Thonburi / Noto Sans Thai)",
            Script::Lao => "a Lao font (Lao Sangam MN / Noto Sans Lao)",
            Script::Tibetan => "a Tibetan font (Kailasa / Noto Serif Tibetan)",
            Script::Myanmar => "a Myanmar font (Noto Sans Myanmar)",
            Script::Khmer => "a Khmer font (Khmer Sangam MN / Noto Sans Khmer)",
            Script::Georgian => "a Georgian font (SF Georgian / Noto Sans Georgian)",
            Script::Armenian => "an Armenian font (Noto Sans Armenian / Mshtakan)",
            Script::Ethiopic => "an Ethiopic font (Kefa / Noto Sans Ethiopic)",
            Script::Math => "STIX Two Math (or Cambria Math / Latin Modern Math)",
            Script::Symbols => {
                "a Unicode symbol font (Apple Symbols / DejaVu Sans / Noto Sans Symbols)"
            }
            Script::Emoji => "a vector emoji font (Noto Emoji / Segoe UI Emoji)",
            Script::Other => "a Unicode font covering these code points",
        }
    }

    /// The argument of `weavon setup --fonts` that installs a font for the
    /// script, if a font pack has the script.
    fn pack(self) -> Option<&'static str> {
        match self {
            Script::Hangul | Script::Kana | Script::Han => Some("cjk"),
            Script::Arabic => Some("arabic"),
            Script::Math => Some("math"),
            _ => None,
        }
    }

    /// The argument of `weavon setup --fonts` that installs a font for `c`,
    /// checked against the exact `cmap` coverage of the pinned pack fonts.
    fn pack_for(self, c: char) -> Option<&'static str> {
        self.pack()
            .filter(|pack| super::pack_coverage::covers(pack, c))
    }

    /// The help text of the warning.
    fn help_for(self, pack: Option<&'static str>) -> String {
        match pack {
            Some(pack) => format!(
                "Run `weavon setup --fonts {pack}`, set `pdf-font` metadata to a local TTF/OTF/TTC, or use `--pdf-engine=lualatex`."
            ),
            None if self == Script::HangulJamo => "Modern decomposed Hangul composes automatically to syllables. For standalone or archaic Hangul Jamo, set `pdf-font` metadata to a local TTF/OTF/TTC with jamo glyphs, or use `--pdf-engine=lualatex`.".to_owned(),
            None => "Set `pdf-font` metadata to a local TTF/OTF/TTC with these characters, or use `--pdf-engine=lualatex`.".to_owned(),
        }
    }
}

/// A font file that a `mainfont`, `monofont`, `CJKmainfont`, `pdf-font`
/// value or the system font discovery names: a path, an optional face index
/// and, for a collection without an index, the language of the face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FontFile {
    pub(super) path: String,
    /// The face of a collection (`path#N`). `None` selects the faces by
    /// style.
    pub(super) index: Option<usize>,
    /// The language of the face to choose in a collection, for a system font
    /// that holds one face for each CJK language, for example Noto Sans CJK.
    pub(super) lang: Option<CjkLang>,
}

/// The faces that one font file contributes to the fallback chain.
type LoadedFaces = Vec<(Role, Arc<FaceData>)>;

/// The paths of the font packs in the user data folder, in default fallback
/// order (Japanese, Chinese, Korean, Arabic, math).
pub(super) fn font_pack_paths(user_data_dir: &str) -> Vec<String> {
    font_pack_paths_for_lang(user_data_dir, None)
}

/// The paths of the font packs in the user data folder, ordered for `lang`:
/// Chinese first for Chinese, Korean first for Korean, and default
/// `FONT_PACKS` order otherwise.
pub(super) fn font_pack_paths_for_lang(user_data_dir: &str, lang: Option<CjkLang>) -> Vec<String> {
    let preferred = lang.map(CjkLang::preferred_packs).unwrap_or(&[]);
    if preferred.is_empty() {
        return FONT_PACKS
            .iter()
            .map(|pack| font_pack_path(user_data_dir, pack))
            .collect();
    }
    let mut out = Vec::with_capacity(FONT_PACKS.len());
    for &id in preferred {
        if let Some(pack) = FONT_PACKS.iter().find(|pack| pack.id == id) {
            out.push(font_pack_path(user_data_dir, pack));
        }
    }
    for pack in FONT_PACKS {
        let path = font_pack_path(user_data_dir, pack);
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// The path of one font pack in the user data folder.
fn font_pack_path(user_data_dir: &str, pack: &FontPackSpec) -> String {
    let dir = user_data_dir.trim_end_matches('/');
    format!("{dir}/fonts/{}", pack.filename)
}

/// Returns `true` when the font pack for `lang` exists and matches `class`.
/// All pinned CJK font packs (`Kosugi`, `ChocolateClassicalSans`, `NanumGothic`)
/// are sans-serif, so a serif body font still discovers a serif system font.
fn primary_pack_matches_class(
    context: &mut Context,
    dir: Option<&str>,
    lang: CjkLang,
    class: FontClass,
) -> bool {
    if class != FontClass::Sans {
        return false;
    }
    primary_pack_exists(context, dir, lang)
}

/// Returns `true` when the font pack for `lang` is in the user data folder.
fn primary_pack_exists(context: &mut Context, dir: Option<&str>, lang: CjkLang) -> bool {
    let Some(dir) = dir else {
        return false;
    };
    let Some(pack) = FONT_PACKS.iter().find(|pack| pack.id == lang.pack()) else {
        return false;
    };
    context.host().file_exists(&font_pack_path(dir, pack))
}

/// Returns the fallback font files in order: the pack of the document's
/// CJK language first, then its system fonts, then the other packs. A
/// missing file is still listed, so the caller tries the next one.
fn fallback_files(
    dir: Option<&str>,
    lang: Option<CjkLang>,
    system: Vec<FontFile>,
) -> Vec<FontFile> {
    let mut files: Vec<FontFile> = dir
        .map(|dir| font_pack_paths_for_lang(dir, lang))
        .unwrap_or_default()
        .into_iter()
        .map(|path| FontFile {
            path,
            index: None,
            lang: None,
        })
        .collect();
    let at = files.len().min(1);
    files.splice(at..at, system);
    files
}

/// Returns the best discovered font file that loads for `body_class`, with its
/// faces. Priority order:
/// 1. Matches `body_class` (`Sans` with sans, `Serif` with serif).
/// 2. Dedicated CJK family ahead of generic pan-Unicode fallbacks (`Arial Unicode`).
///
/// Discovery is opportunistic, so a file that does not load gives no warning.
fn choose_system_font(
    context: &mut Context,
    files: &[FontFile],
    body_class: FontClass,
) -> Option<(FontFile, LoadedFaces)> {
    let mut best: Option<((bool, bool), FontFile, LoadedFaces)> = None;
    let read_limit = FontLimits::default().max_collection_bytes;
    for file in files {
        let Ok(faces) = read_faces(context, Role::Fallback, file, false, true, read_limit) else {
            continue;
        };
        let Some((_, primary)) = faces.first() else {
            continue;
        };
        let rank = (
            classify_face(primary) == body_class,
            !is_generic_unicode_fallback(primary),
        );
        if rank == (true, true) {
            return Some((file.clone(), faces));
        }
        if best
            .as_ref()
            .is_none_or(|(best_rank, _, _)| rank > *best_rank)
        {
            best = Some((rank, file.clone(), faces));
        }
    }
    best.map(|(_, file, faces)| (file, faces))
}

/// Loads the first companion bold face of `body_class`.
fn choose_system_bold_face(
    context: &mut Context,
    files: &[FontFile],
    body_class: FontClass,
) -> Option<Arc<FaceData>> {
    let read_limit = FontLimits::default().max_collection_bytes;
    for file in files {
        let Ok(faces) = read_faces(context, Role::FallbackBold, file, false, true, read_limit)
        else {
            continue;
        };
        for (_, face) in faces {
            let name = face.postscript_name().unwrap_or("").to_ascii_lowercase();
            let is_bold = face.face().style().is_bold() || name.contains("bold");
            if is_bold && classify_face(&face) == body_class {
                return Some(face);
            }
        }
    }
    None
}

/// The CJK language of a document, which selects the first font pack and
/// the face of a collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CjkLang {
    ChineseSimplified,
    ChineseTraditional,
    Japanese,
    Korean,
}

impl CjkLang {
    /// Returns the language of a BCP-47 tag, for example `zh-Hans` or
    /// `ko-KR`, or `None` for another language. A `zh` tag without a script
    /// or region subtag is Simplified Chinese.
    fn from_tag(tag: &str) -> Option<Self> {
        let mut parts = tag.split(['-', '_']);
        let primary = parts.next()?.to_ascii_lowercase();
        match primary.as_str() {
            "zh" => {
                let subtag = parts.next().unwrap_or("").to_ascii_lowercase();
                Some(match subtag.as_str() {
                    "hant" | "tw" | "hk" | "mo" => Self::ChineseTraditional,
                    _ => Self::ChineseSimplified,
                })
            }
            "ja" => Some(Self::Japanese),
            "ko" => Some(Self::Korean),
            _ => None,
        }
    }

    /// The id of the font pack for the language, as in `FONT_PACKS`.
    fn pack(self) -> &'static str {
        match self {
            Self::ChineseSimplified | Self::ChineseTraditional => "chinese",
            Self::Japanese => "japanese",
            Self::Korean => "korean",
        }
    }

    /// The pack ids in preference order. Japanese is already first in
    /// `FONT_PACKS`, so it keeps the default order.
    fn preferred_packs(self) -> &'static [&'static str] {
        match self {
            Self::ChineseSimplified | Self::ChineseTraditional => {
                &["chinese", "japanese", "korean", "arabic", "math"]
            }
            Self::Korean => &["korean", "chinese", "japanese", "arabic", "math"],
            Self::Japanese => &[],
        }
    }
}

/// Returns the CJK language of `doc`: the language tag when it names one,
/// else the script of the text.
///
/// Hiragana decides first, then Hangul, then Han. Katakana alone does not
/// select Japanese, because a Chinese document often quotes Japanese names
/// in katakana.
/// `true` for a character of a run of Chinese or Japanese text: a Han
/// ideograph, a kana letter or a CJK punctuation mark. Hangul is not in the
/// set, as a Korean face, and not the Chinese or Japanese face of the run,
/// gives it.
pub(super) fn is_han_run_char(c: char) -> bool {
    super::cjk::is_unambiguous_cjk(c)
        && super::cjk::classify_char(c) != super::cjk::CjkClass::Hangul
}

/// `true` when the language tag `tag` names Chinese, Japanese or Korean.
pub(super) fn is_cjk_lang_tag(tag: &str) -> bool {
    CjkLang::from_tag(tag).is_some()
}

pub(super) fn document_cjk_lang(doc: &Pandoc, tag: &str) -> Option<CjkLang> {
    if let Some(lang) = CjkLang::from_tag(tag) {
        return Some(lang);
    }
    #[derive(Default)]
    struct Counts {
        hiragana: usize,
        hangul: usize,
        han: usize,
    }
    impl Counts {
        fn add(&mut self, text: &str) {
            for c in text.chars() {
                match u32::from(c) {
                    0x3040..=0x309F => self.hiragana += 1,
                    0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF => {
                        self.hangul += 1;
                    }
                    0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF => {
                        self.han += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    impl Visitor for Counts {
        fn inline(&mut self, inline: &Inline) {
            match inline {
                Inline::Str(text) => self.add(text.as_str()),
                Inline::Code(content) => self.add(content.1.as_str()),
                _ => {}
            }
        }
        fn block(&mut self, block: &Block) {
            if let Block::CodeBlock(content) = block {
                self.add(content.1.as_str());
            }
        }
    }
    let mut counts = Counts::default();
    query(doc, &mut counts);
    if counts.hiragana > 0 {
        Some(CjkLang::Japanese)
    } else if counts.hangul > 0 {
        Some(CjkLang::Korean)
    } else if counts.han > 0 {
        Some(CjkLang::ChineseSimplified)
    } else {
        None
    }
}

/// Adds the normalised family and PostScript names of `face` to `keys`,
/// without a duplicate.
fn push_face_keys(face: &FaceData, keys: &mut Vec<String>) {
    for name in [face.family_name(), face.postscript_name()]
        .into_iter()
        .flatten()
    {
        let key = normalize_font_key(name);
        if !key.is_empty() && !keys.contains(&key) {
            keys.push(key);
        }
    }
}

/// The number of core faces: Arimo regular, Arimo bold, and Cousine.
const CORE_FACE_COUNT: usize = 3;

/// The most families that CSS `font-family` names may add to one document.
const MAX_CSS_FAMILIES: usize = 16;

/// Adds the installed system font of each CSS `font-family` name that no
/// loaded face covers. A generic family, a name that no installed family
/// matches, a file that does not load and a file larger than what is left of
/// `budget` bytes add nothing.
fn add_css_family_faces(
    context: &mut Context,
    names: &[String],
    extras: &mut Vec<(Role, Arc<FaceData>)>,
    mut budget: usize,
) {
    if names.is_empty() || font_index::system_fonts_disabled(context) {
        return;
    }
    let mut covered: Vec<String> = Vec::new();
    for (_, face) in extras.iter() {
        push_face_keys(face, &mut covered);
    }
    let mut index: Option<Arc<font_index::FontIndex>> = None;
    let mut loaded: Vec<(String, Option<usize>)> = Vec::new();
    let mut added = 0usize;
    for name in names {
        if added >= MAX_CSS_FAMILIES {
            break;
        }
        if is_bundled_core_family(Role::Family, name) || super::css::is_generic_family(name) {
            continue;
        }
        let key = normalize_font_key(name);
        if key.is_empty() || covered.contains(&key) {
            continue;
        }
        let index = index.get_or_insert_with(|| font_index::load_or_build(context).0);
        let Some(file) = index.family_file(name) else {
            continue;
        };
        if loaded
            .iter()
            .any(|(path, face)| *path == file.path && *face == file.index)
        {
            continue;
        }
        let Ok(faces) = read_faces(context, Role::Family, &file, false, true, budget) else {
            continue;
        };
        let Some(size) = faces.first().map(|(_, face)| face.bytes().len()) else {
            continue;
        };
        budget = budget.saturating_sub(size);
        for (_, face) in &faces {
            push_face_keys(face, &mut covered);
        }
        loaded.push((file.path.clone(), file.index));
        added += 1;
        extras.extend(faces);
    }
}

pub(super) fn normalize_font_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Returns `true` when `family` explicitly requests one of the core fonts
/// already bundled with the embedded PDF engine for `role` (Arimo for main/fallback,
/// Cousine for mono/fallback), so it resolves cleanly even under `--sandbox`.
pub(super) fn is_bundled_core_family(role: Role, family: &str) -> bool {
    let key = normalize_font_key(family);
    match role {
        Role::Main | Role::MainBold => {
            matches!(key.as_str(), "arimo" | "arimoregular" | "arimobold")
        }
        Role::Mono => matches!(key.as_str(), "cousine" | "cousineregular"),
        Role::Fallback
        | Role::FallbackBold
        | Role::StyledFallback
        | Role::StyledFallbackBold
        | Role::Family => matches!(
            key.as_str(),
            "arimo" | "arimoregular" | "arimobold" | "cousine" | "cousineregular"
        ),
    }
}

pub(super) fn style_distance_regular(style: FaceStyle) -> u32 {
    let slope = if style.italic { 100_000 } else { 0 };
    let width = u32::from(style.width.abs_diff(FaceStyle::REGULAR.width)) * 1000;
    slope + width + u32::from(style.weight.abs_diff(FaceStyle::REGULAR.weight))
}

fn match_name_rank(name: &str, nid: u16, target: &str) -> Option<u8> {
    let key = normalize_font_key(name);
    if key.is_empty() {
        return None;
    }
    if key == target {
        return Some(match nid {
            16 | 1 => 0,
            _ => 1,
        });
    }
    if key
        .strip_prefix(target)
        .is_some_and(|rest| rest == "regular" || rest == "roman")
    {
        return Some(2);
    }
    // macOS system UI collections (such as `.PingFang UI SC`) insert `ui` into
    // the family name; accept them as a lower-priority fallback match.
    if matches!(nid, 16 | 1) && key.contains("ui") && key.replace("ui", "") == target {
        return Some(3);
    }
    None
}

/// Attempts to locate an installed system font file matching a logical family
/// name (such as `"Georgia"`, `"PingFang SC"`, or `"Hiragino Sans"`). Routes
/// all environment, directory, and font reads through `context.host()` and
/// never touches the filesystem when the host is sandboxed or in compat mode.
pub(super) fn resolve_system_font_family(context: &mut Context, family: &str) -> Option<FontFile> {
    const MAX_NAME_SCAN_FILES: usize = 64;
    if !context.compat_mode().is_native() || font_index::system_fonts_disabled(context) {
        return None;
    }
    let target = normalize_font_key(family);
    if target.is_empty() {
        return None;
    }
    #[allow(
        unused_mut,
        reason = "only macOS, Linux and Windows builds push to the list"
    )]
    let mut dirs: Vec<String> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = context.host().environment_variable("HOME")
            && !home.is_empty()
        {
            dirs.push(format!("{}/Library/Fonts", home.trim_end_matches('/')));
        }
        dirs.push("/Library/Fonts".to_owned());
        dirs.push("/System/Library/Fonts".to_owned());
        dirs.push("/System/Library/Fonts/Supplemental".to_owned());
        dirs.push(
            "/System/Library/PrivateFrameworks/FontServices.framework/Resources/Reserved"
                .to_owned(),
        );
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = context.host().environment_variable("HOME")
            && !home.is_empty()
        {
            let base = home.trim_end_matches('/');
            dirs.push(format!("{base}/.local/share/fonts"));
            dirs.push(format!("{base}/.fonts"));
        }
        dirs.push("/usr/local/share/fonts".to_owned());
        dirs.push("/usr/share/fonts".to_owned());
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(windir) = context.host().environment_variable("WINDIR")
            && !windir.is_empty()
        {
            dirs.push(format!("{}/Fonts", windir.trim_end_matches(['/', '\\'])));
        }
    }

    let mut stack: Vec<(String, usize)> = dirs.into_iter().map(|d| (d, 0)).collect();
    let mut best_stem: Option<(u8, String)> = None;
    let mut candidates: Vec<(u8, String)> = Vec::new();
    let mut visited = 0usize;
    let prefix = target.get(..target.len().min(5)).unwrap_or("");
    while let Some((dir, depth)) = stack.pop() {
        if depth > 3 || visited > 4096 {
            continue;
        }
        let Ok(entries) = context.host().list_directory(&dir) else {
            continue;
        };
        let dir_prefix = dir.trim_end_matches(['/', '\\']);
        for entry in entries {
            visited += 1;
            if visited > 4096 {
                break;
            }
            let name = entry.as_str();
            let path = format!("{dir_prefix}/{name}");
            if context.host().path_kind(&path, true).ok() == Some(PathKind::Directory) {
                if depth < 3 {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let Some((stem, ext)) = name.rsplit_once('.') else {
                continue;
            };
            if !matches!(
                ext.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc" | "otc"
            ) {
                continue;
            }
            let key = normalize_font_key(stem);
            if key == target {
                return Some(FontFile {
                    path,
                    index: None,
                    lang: None,
                });
            }
            if key
                .strip_prefix(&target)
                .is_some_and(|rest| rest == "regular" || rest == "roman")
                && best_stem.as_ref().is_none_or(|(b, _)| 1 < *b)
            {
                best_stem = Some((1, path.clone()));
            }
            let priority = if !key.is_empty()
                && ((key.len() >= 4 && (target.contains(&key) || key.contains(&target)))
                    || (prefix.len() >= 4 && key.starts_with(prefix)))
            {
                0
            } else if !stem.is_ascii() {
                1
            } else {
                2
            };
            candidates.push((priority, path));
        }
    }

    if let Some((_, path)) = best_stem {
        return Some(FontFile {
            path,
            index: None,
            lang: None,
        });
    }

    // Fast filename pass did not match; inspect the OpenType `name` table
    // (IDs 16, 1, 4, 6) of a bounded set of prioritized candidate font files.
    candidates.sort_cold_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let limits = FontLimits::default();
    let mut best_face: Option<(u8, u32, FontFile)> = None;
    for (_, path) in candidates.into_iter().take(MAX_NAME_SCAN_FILES) {
        let Ok(bytes) = context.host().read_font(&path, limits.max_collection_bytes) else {
            continue;
        };
        let Ok(collection) = Collection::parse(&bytes, &limits) else {
            continue;
        };
        for face_idx in 0..collection.len() {
            let Ok(face) = collection.face(face_idx) else {
                continue;
            };
            let Some(rank) = face
                .lookup_names()
                .iter()
                .filter_map(|(nid, name)| match_name_rank(name, *nid, &target))
                .min()
            else {
                continue;
            };
            let dist = style_distance_regular(face.style());
            let file = FontFile {
                path: path.clone(),
                index: collection.is_collection().then_some(face_idx),
                lang: None,
            };
            if best_face
                .as_ref()
                .is_none_or(|(br, bd, _)| (rank, dist) < (*br, *bd))
            {
                best_face = Some((rank, dist, file));
            }
        }
        if best_face
            .as_ref()
            .is_some_and(|(rank, dist, _)| *rank == 0 && *dist == 0)
        {
            break;
        }
    }
    best_face.map(|(_, _, file)| file)
}

/// Why a font file does not load.
struct FontLoadError {
    /// The reason, for the warning.
    reason: String,
    /// True when the host does not find or does not permit the file.
    missing: bool,
    /// True when an explicitly requested font is bitmap-only (`sbix`/`CBDT`/`CBLC`)
    /// without usable vector outlines.
    bitmap_only: bool,
}

impl From<FontError> for FontLoadError {
    fn from(error: FontError) -> Self {
        Self {
            reason: error.to_string(),
            missing: false,
            bitmap_only: false,
        }
    }
}

/// Returns `true` when `face` is an internal macOS system UI/interface face
/// (PostScript or family name starts with `.`).
fn is_hidden_interface_face(face: &weavon_font::Face<'_>) -> bool {
    face.postscript_name()
        .is_some_and(|name| name.starts_with('.'))
        || face.family_name().is_some_and(|name| name.starts_with('.'))
}

fn style_distance_bold(style: FaceStyle) -> u32 {
    let slope = if style.italic { 100_000 } else { 0 };
    let width = u32::from(style.width.abs_diff(FaceStyle::BOLD.width)) * 1000;
    slope + width + u32::from(style.weight.abs_diff(FaceStyle::BOLD.weight))
}

/// Returns the regular face of a collection, preferring the face whose
/// name marks `lang`, for example `SC` in `Noto Sans CJK SC`. A single
/// font gives its face.
fn regular_face(collection: &Collection<'_>, lang: Option<CjkLang>) -> Option<usize> {
    if let Some(lang) = lang
        && collection.is_collection()
        && let Some((_, _, _, index)) = (0..collection.len())
            .filter_map(|index| {
                let face = collection.face(index).ok()?;
                let score = [face.postscript_name(), face.family_name()]
                    .into_iter()
                    .flatten()
                    .filter_map(|name| language_score(&name, lang))
                    .min()?;
                Some((
                    is_hidden_interface_face(&face),
                    score,
                    style_distance_regular(face.style()),
                    index,
                ))
            })
            .min()
    {
        return Some(index);
    }
    collection.best_match(FaceStyle::REGULAR)
}

/// Returns an upright bold face (`weight >= 600`) from `collection` matching
/// `lang` and distinct from `regular`. When `regular` is a valid index, the
/// chosen bold face must not have a worse language score than `regular` so a
/// Simplified Chinese bold face is never paired onto a Traditional Chinese
/// regular face.
fn bold_face(
    collection: &Collection<'_>,
    lang: Option<CjkLang>,
    regular: Option<usize>,
) -> Option<usize> {
    if let Some(lang) = lang
        && collection.is_collection()
    {
        let regular_score = regular.and_then(|idx| {
            let face = collection.face(idx).ok()?;
            [face.postscript_name(), face.family_name()]
                .into_iter()
                .flatten()
                .filter_map(|name| language_score(&name, lang))
                .min()
        });
        if let Some((_, _, _, index)) = (0..collection.len())
            .filter_map(|index| {
                if Some(index) == regular {
                    return None;
                }
                let face = collection.face(index).ok()?;
                let style = face.style();
                if style.italic || !style.is_bold() {
                    return None;
                }
                let score = [face.postscript_name(), face.family_name()]
                    .into_iter()
                    .flatten()
                    .filter_map(|name| language_score(&name, lang))
                    .min()?;
                if let Some(reg_score) = regular_score
                    && score > reg_score
                {
                    return None;
                }
                Some((
                    is_hidden_interface_face(&face),
                    score,
                    style_distance_bold(style),
                    index,
                ))
            })
            .min()
        {
            return Some(index);
        }
    }
    collection
        .best_match(FaceStyle::BOLD)
        .filter(|&bold| Some(bold) != regular)
        .filter(|&bold| {
            collection
                .face(bold)
                .is_ok_and(|face| !face.style().italic && face.style().is_bold())
        })
}

/// Returns the position of the first language marker in a face name, or
/// `None`. A smaller position is a better match. A face of the requested
/// Chinese variant comes before a generic Chinese family, and both come
/// before the other variant.
pub(super) fn language_score(name: &str, lang: CjkLang) -> Option<usize> {
    let lower = name.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let markers: &[&str] = match lang {
        CjkLang::ChineseSimplified => &[
            "sc",
            "cn",
            "gb",
            "hans",
            "sg",
            "simsun",
            "songti",
            "song",
            "hei",
            "simhei",
            "heiti",
            "yahei",
            "dengxian",
            "pingfang",
            "tc",
            "tw",
            "hk",
            "mo",
            "big5",
            "hant",
            "traditional",
            "jhenghei",
            "mingliu",
            "pmingliu",
            "ming",
            "kai",
        ],
        CjkLang::ChineseTraditional => &[
            "tc",
            "tw",
            "hk",
            "mo",
            "big5",
            "hant",
            "traditional",
            "jhenghei",
            "mingliu",
            "pmingliu",
            "ming",
            "songti",
            "song",
            "kai",
            "hei",
            "simhei",
            "heiti",
            "yahei",
            "dengxian",
            "pingfang",
            "simsun",
            "sc",
            "cn",
            "gb",
            "hans",
            "sg",
        ],
        CjkLang::Japanese => &[
            "jp",
            "japan",
            "gothic",
            "mincho",
            "meiryo",
            "hiragino",
            "hiraginosans",
            "hirakaku",
            "hiramin",
            "ipag",
            "ipam",
            "takao",
        ],
        CjkLang::Korean => &[
            "kr",
            "korea",
            "gothic",
            "nanum",
            "malgun",
            "gulim",
            "batang",
            "dotum",
            "applegothic",
            "applesdgothic",
            "myungjo",
            "myeongjo",
            "applemyungjo",
            "gungsuh",
        ],
    };
    markers.iter().position(|marker| words.contains(marker))
}

/// Reads a font file and returns the faces that load for `role`.
///
/// A single font gives its face. A face index gives that face of a
/// collection. A collection without an index gives the face nearest to the
/// regular style and, for `mainfont`, also the nearest bold face as
/// [`Role::MainBold`], so bold text uses the real bold design.
fn read_faces(
    context: &mut Context,
    role: Role,
    file: &FontFile,
    explicit: bool,
    quiet: bool,
    max: usize,
) -> std::result::Result<LoadedFaces, FontLoadError> {
    // The parser applies the smaller limit of a single font to each face.
    let limits = FontLimits::default();
    let bytes = context
        .host()
        .read_font(&file.path, max)
        .map_err(|error| FontLoadError {
            reason: match error.kind() {
                std::io::ErrorKind::NotFound => "the file is not found or not permitted".to_owned(),
                std::io::ErrorKind::FileTooLarge => format!("the file is larger than {max} bytes"),
                _ => error.to_string(),
            },
            missing: error.kind() == std::io::ErrorKind::NotFound,
            bitmap_only: false,
        })?;
    let bytes = Arc::new(bytes);
    let collection = Collection::parse(bytes.as_slice(), &limits)?;
    let regular = match file.index {
        Some(index) => index,
        None if role == Role::FallbackBold => match bold_face(&collection, file.lang, None)
            .or_else(|| regular_face(&collection, file.lang))
        {
            Some(index) => index,
            None => {
                let error = collection
                    .face(0)
                    .err()
                    .unwrap_or(FontError::BadCollection("no face parses"));
                return Err(error.into());
            }
        },
        None => match regular_face(&collection, file.lang) {
            Some(index) => index,
            None => {
                let error = collection
                    .face(0)
                    .err()
                    .unwrap_or(FontError::BadCollection("no face parses"));
                return Err(error.into());
            }
        },
    };
    let mut picks = vec![(role, regular)];
    if file.index.is_none() && collection.is_collection() {
        if role == Role::Main
            && let Some(bold) = collection
                .best_match(FaceStyle::BOLD)
                .filter(|&bold| bold != regular)
                .filter(|&bold| {
                    collection
                        .face(bold)
                        .is_ok_and(|face| face.style().is_bold())
                })
        {
            picks.push((Role::MainBold, bold));
        } else if role == Role::Fallback
            && let Some(bold) = bold_face(&collection, file.lang, Some(regular))
        {
            picks.push((Role::FallbackBold, bold));
        }
    }
    let mut out = Vec::with_capacity(picks.len());
    for (role, index) in picks {
        let face = FaceData::from_arc_index(Arc::clone(&bytes), index, &limits)?;
        let name = if collection.is_collection() {
            format!("{}#{index}", file.path)
        } else {
            file.path.clone()
        };
        if face.is_bitmap_only() {
            let reason = format!(
                "The font file {name} is a bitmap-only color/bitmap font (sbix/CBDT/CBLC) without embeddable vector outlines (glyf/CFF) and cannot be embedded in PDF."
            );
            if explicit {
                return Err(FontLoadError {
                    reason,
                    missing: false,
                    bitmap_only: true,
                });
            }
            if !quiet {
                context.emit_diagnostic(
                    Diagnostic::warning("W_PDF_FONT_BITMAP_ONLY", reason).with_help(
                        "Use a TrueType (`glyf`) or OpenType (`CFF`) vector font for PDF embedding.",
                    ),
                );
            }
            if role == Role::Main {
                break;
            }
            continue;
        }
        out.push((role, Arc::new(face)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut out = String::new();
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
        assert!(out.contains("/F3 10 Tf"), "{out}");
        assert!(out.contains("Tm"), "{out}");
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
        assert!(out.contains("/F6 10 Tf") && out.contains("2 Tr"), "{out}");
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
        let mut out = String::new();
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
        assert_eq!(out.matches(" BDC ").count(), 1, "{out}");
        assert_eq!(out.matches("EMC ").count(), 1, "{out}");
        assert!(
            out.contains("/Span << /ActualText <FEFF2215> >> BDC "),
            "{out}"
        );
        let glyph = fraction.unwrap().0;
        assert_eq!(
            fonts.faces[0].used.get(&GlyphId(glyph)),
            Some(&vec!['\u{2044}'])
        );
        // The same character again needs no `/ActualText`.
        let mut again = String::new();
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
        assert!(!again.contains("BDC"), "{again}");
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
            include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-serif.otf");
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
