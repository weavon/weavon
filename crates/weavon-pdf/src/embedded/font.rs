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
pub(crate) enum Font {
    Regular,
    Bold,
    Oblique,
    BoldOblique,
    Mono,
    MonoBold,
    MonoOblique,
    MonoBoldOblique,
}

impl Font {
    /// Selects the style.
    pub(super) fn pick(bold: bool, italic: bool, mono: bool) -> Font {
        match (mono, bold, italic) {
            (true, false, false) => Font::Mono,
            (true, true, false) => Font::MonoBold,
            (true, false, true) => Font::MonoOblique,
            (true, true, true) => Font::MonoBoldOblique,
            (false, false, false) => Font::Regular,
            (false, true, false) => Font::Bold,
            (false, false, true) => Font::Oblique,
            (false, true, true) => Font::BoldOblique,
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    /// The fallback chain: 0 regular, 1 bold, 2 monospaced.
    fn family(self) -> usize {
        match self {
            Font::Regular | Font::Oblique => 0,
            Font::Bold | Font::BoldOblique => 1,
            Font::Mono | Font::MonoBold | Font::MonoOblique | Font::MonoBoldOblique => 2,
        }
    }

    fn bold(self) -> bool {
        matches!(
            self,
            Font::Bold | Font::BoldOblique | Font::MonoBold | Font::MonoBoldOblique
        )
    }

    fn italic(self) -> bool {
        matches!(
            self,
            Font::Oblique | Font::BoldOblique | Font::MonoOblique | Font::MonoBoldOblique
        )
    }

    /// The advance width of one WinAnsi byte, in 1/1000 of the font size.
    /// The PDF reader uses these widths for the standard fonts without
    /// widths in the file.
    pub(crate) fn glyph_width(self, byte: u8) -> u16 {
        let bold = match self {
            Font::Mono | Font::MonoBold | Font::MonoOblique | Font::MonoBoldOblique => return 600,
            Font::Regular | Font::Oblique => false,
            Font::Bold | Font::BoldOblique => true,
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
            return Font::Regular.glyph_width_ascii(base, bold);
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
    /// The text of a glyph that an earlier character already maps to in
    /// `/ToUnicode`. The run has only this glyph, and the content stream
    /// gives the text as `/ActualText`.
    pub(super) actual: Option<String>,
}

/// One positioned glyph before it goes into a run.
struct Placed {
    face: usize,
    glyph: u16,
    /// The advance plus the kerning, in em.
    advance: f64,
    kern: f64,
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

/// The faces, the fallback chains and the glyph use of one document.
pub(super) struct Fonts {
    pub(super) faces: Vec<Face>,
    /// For each family: the stack and the face index of each stack entry.
    stacks: [(FontStack, Vec<usize>); 3],
    pub(super) variants: Vec<Variant>,
    by_variant: Vec<((usize, bool, bool), usize)>,
    widths: [HashMap<String, f64>; 8],
    missing: Vec<char>,
    complex: Vec<&'static str>,
    /// The number of resource names after `F6`.
    extra_names: usize,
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
    pub(super) fn load(
        context: &mut Context,
        explicit: &[(Role, FontFile)],
        lang: Option<CjkLang>,
    ) -> Result<Self> {
        let mut extras: Vec<(Role, Arc<FaceData>)> = Vec::new();
        if !context.compat_mode().is_native() {
            return Self::core();
        }
        for (role, file) in explicit {
            match read_faces(context, *role, file, true, false) {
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
        let user_data_dir = context.state.user_data_dir.clone();
        // A pack for the document's language makes system discovery
        // unnecessary. Discovery stays in native mode and never reads a file
        // under `--sandbox`.
        let discovered = match lang {
            Some(lang) if !primary_pack_exists(context, user_data_dir.as_deref(), lang) => {
                system_fonts::discover(context, lang)
            }
            _ => Vec::new(),
        };
        // A TrueType system font keeps the PDF subsettable, so it wins over a
        // CFF collection that embeds whole. The first CFF candidate stays as
        // a fallback for a machine without a TrueType font for the language.
        let (system, mut system_faces) = match choose_system_font(context, &discovered) {
            Some((file, faces)) => (vec![file], Some(faces)),
            None => (Vec::new(), None),
        };
        // Optional packs load in language-aware fallback order, with the
        // discovered system font after the pack of the document language. A
        // missing pack is silent, while an existing pack that fails to read
        // or parse emits `W_PDF_FONT_UNAVAILABLE`.
        for file in fallback_files(user_data_dir.as_deref(), lang, system) {
            if file.lang.is_some() {
                if let Some(faces) = system_faces.take() {
                    extras.extend(faces);
                }
                continue;
            }
            match read_faces(context, Role::Fallback, &file, false, false) {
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
        Self::with_extras(extras)
    }

    /// Makes the font set from the core faces and extra faces.
    pub(super) fn with_extras(extras: Vec<(Role, Arc<FaceData>)>) -> Result<Self> {
        let core = core_faces()?;
        let mut faces: Vec<Face> = core
            .iter()
            .enumerate()
            .map(|(index, data)| Face {
                data: Arc::clone(data),
                used: GlyphSet::new(),
                bold: index == 1,
                mono: index == 2,
            })
            .collect();
        let mut main = None;
        let mut main_bold = None;
        // True while the faces come from the file of the selected `mainfont`:
        // only that file gives the bold face of `mainfont`.
        let mut in_main_file = false;
        let mut mono = None;
        let mut fallbacks = Vec::new();
        for (role, data) in extras {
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
            faces.push(Face {
                data,
                used: GlyphSet::new(),
                bold,
                mono: fixed,
            });
            let index = faces.len() - 1;
            let selects_main = role == Role::Main && main.is_none();
            match role {
                Role::Main if selects_main => main = Some(index),
                Role::MainBold if in_main_file && main_bold.is_none() => main_bold = Some(index),
                Role::Mono if mono.is_none() => mono = Some(index),
                Role::MainBold => {}
                _ => fallbacks.push(index),
            }
            in_main_file = selects_main || (in_main_file && role == Role::MainBold);
        }
        let chain = |first: &[Option<usize>], core: &[usize]| -> Vec<usize> {
            first
                .iter()
                .flatten()
                .copied()
                .chain(core.iter().copied())
                .chain(fallbacks.iter().copied())
                .collect()
        };
        let orders = [
            chain(&[main], &[0]),
            chain(&[main_bold, main], &[1, 0]),
            chain(&[mono], &[2, 0]),
        ];
        let stacks = orders.map(|order| {
            let mut stack = FontStack::new();
            for &index in &order {
                if let Some(face) = faces.get(index) {
                    stack.push(Arc::clone(&face.data));
                }
            }
            (stack, order)
        });
        Ok(Fonts {
            faces,
            stacks,
            variants: Vec::new(),
            by_variant: Vec::new(),
            widths: Default::default(),
            missing: Vec::new(),
            complex: Vec::new(),
            extra_names: 0,
        })
    }

    /// Returns the font resource of a face in a style, and makes it on
    /// first use. The core resources keep fixed names: `F1` Arimo, `F2`
    /// Arimo Bold, `F3` and `F4` their oblique forms, `F5` Cousine and `F6`
    /// Cousine with synthetic bold.
    fn variant(&mut self, face: usize, font: Font) -> usize {
        let bold = font.bold() && !self.faces.get(face).is_some_and(|f| f.bold);
        let italic = font.italic();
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
        let norm = normalize_nfc(text);
        let (stack, order) = &self.stacks[font.family()];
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
            let mut entry = Placed {
                face,
                glyph: glyph.glyph.0,
                advance: 0.0,
                kern: 0.0,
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
                entry.substitute = true;
                entry.mirrored = false;
                entry.advance = f64::from(primary_face.advance(question))
                    / f64::from(primary_face.units_per_em().max(1));
            } else {
                entry.advance = f64::from(glyph.advance) / upem;
                entry.kern = f64::from(glyph.kern) / upem;
            }
            placed.push(entry);
        }
        (placed, shaped.missing_chars, norm)
    }

    /// Returns `true` when a face of the fallback chain of `font` has `c`.
    pub(super) fn covers(&self, c: char, font: Font) -> bool {
        self.stacks[font.family()].0.resolve_char(c).is_some()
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
                extent.ascent = extent.ascent.max(f64::from(bbox.y_max) / upem);
                extent.descent = extent.descent.max(-f64::from(bbox.y_min) / upem);
            }
        }
        extent
    }

    /// Returns the width of a text at size 1 shaped in the given direction.
    /// The call records no glyph use.
    pub(super) fn measure_with_dir(&self, text: &str, font: Font, dir: Direction) -> f64 {
        let (placed, _, _) = self.place(text, font, dir);
        placed.iter().map(|glyph| glyph.advance + glyph.kern).sum()
    }

    /// Returns the width of a text at size 1, from a cache.
    pub(super) fn measure(&mut self, text: &str, font: Font) -> f64 {
        if let Some(&width) = self.widths[font.index()].get(text) {
            return width;
        }
        let width = self.extent(text, font).width;
        let cache = &mut self.widths[font.index()];
        if cache.len() >= MAX_CACHED_WIDTHS {
            cache.clear();
        }
        cache.insert(text.into(), width);
        width
    }

    /// Shapes a text, records its glyphs and returns the glyph runs.
    pub(super) fn runs(&mut self, text: &str, font: Font, dir: Direction) -> Vec<GlyphRun> {
        let (placed, missing, norm) = self.place(text, font, dir);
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
            let adjust = -(glyph.kern * 1000.0).round() as i32;
            match runs.last_mut() {
                Some(run) if run.variant == variant && run.actual.is_none() && actual.is_none() => {
                    run.glyphs.push((glyph.glyph, adjust));
                }
                _ => runs.push(GlyphRun {
                    variant,
                    glyphs: vec![(glyph.glyph, adjust)],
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
        self.show_inner(out, text, None, font, size, color, at, dir, stretch);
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
        self.show_inner(out, text, Some(actual), font, size, color, at, dir, stretch);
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
    ) {
        let runs = self.runs(text, font, dir);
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
        let skew = if font.italic() {
            OBLIQUE * stretch
        } else {
            0.0
        };
        if skew != 0.0 || (stretch - 1.0).abs() > 1e-6 {
            let _ = write!(
                out,
                "1 0 {} {} {} {} Tm ",
                Num(skew),
                Num(stretch),
                Num(x),
                Num(y)
            );
        } else {
            let _ = write!(out, "{} {} Td ", Num(x), Num(y));
        }
        if let Some(actual) = actual_override {
            let _ = write!(out, "/Span << /ActualText {} >> BDC ", text_string(actual));
        }
        let mut mode = 0;
        for run in &runs {
            let Some(variant) = self.variants.get(run.variant) else {
                continue;
            };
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
            let _ = write!(out, "/{} {} Tf ", variant.name, Num(size));
            push_glyphs(out, &run.glyphs);
            if actual.is_some() {
                out.push_str("EMC ");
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
                        "No embedded font has a glyph for {count} distinct {} {noun} ({}{more}). The PDF shows `?`.",
                        script.name(),
                        shown.join(", ")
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
            0x2200..=0x22FF | 0x27C0..=0x27EF | 0x2980..=0x2AFF | 0x1D400..=0x1D7FF => Script::Math,
            0x2600..=0x27BF | 0x1F300..=0x1FAFF => Script::Emoji,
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
            Script::Emoji => "emoji or pictograph",
            Script::Other => "other script or Unicode symbol",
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

/// Returns the first discovered font file that loads, with its faces. A
/// TrueType face wins because it subsets; the first CFF collection is kept
/// only when every candidate is CFF. Discovery is opportunistic, so a file
/// that does not load gives no warning.
fn choose_system_font(
    context: &mut Context,
    files: &[FontFile],
) -> Option<(FontFile, LoadedFaces)> {
    let mut cff = None;
    for file in files {
        let Ok(faces) = read_faces(context, Role::Fallback, file, false, true) else {
            continue;
        };
        if faces.is_empty() {
            continue;
        }
        if faces.iter().all(|(_, face)| !face.is_cff()) {
            return Some((file.clone(), faces));
        }
        if cff.is_none() {
            cff = Some((file.clone(), faces));
        }
    }
    cff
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

fn normalize_font_key(text: &str) -> String {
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
        Role::Fallback => matches!(
            key.as_str(),
            "arimo" | "arimoregular" | "arimobold" | "cousine" | "cousineregular"
        ),
    }
}

fn style_distance_regular(style: FaceStyle) -> u32 {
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
    if !context.compat_mode().is_native() || context.host().is_sandboxed() {
        return None;
    }
    let target = normalize_font_key(family);
    if target.is_empty() {
        return None;
    }
    #[allow(unused_mut)]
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

/// Returns the regular face of a collection, preferring the face whose
/// name marks `lang`, for example `SC` in `Noto Sans CJK SC`. A single
/// font gives its face.
fn regular_face(collection: &Collection<'_>, lang: Option<CjkLang>) -> Option<usize> {
    if let Some(lang) = lang
        && collection.is_collection()
        && let Some((_, _, index)) = (0..collection.len())
            .filter_map(|index| {
                let face = collection.face(index).ok()?;
                let score = [face.postscript_name(), face.family_name()]
                    .into_iter()
                    .flatten()
                    .filter_map(|name| language_score(&name, lang))
                    .min()?;
                Some((score, style_distance_regular(face.style()), index))
            })
            .min()
    {
        return Some(index);
    }
    collection.best_match(FaceStyle::REGULAR)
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
            "jp", "japan", "gothic", "mincho", "meiryo", "hiragino", "ipag", "ipam", "takao",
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
) -> std::result::Result<LoadedFaces, FontLoadError> {
    // A collection can hold many faces, so the read limit is the collection
    // limit. The parser applies the smaller limit of a single font.
    let limits = FontLimits::default();
    let max = limits.max_collection_bytes;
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
    if file.index.is_none()
        && role == Role::Main
        && collection.is_collection()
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
        if let Some(face) = usable_face(context, &name, face, quiet) {
            out.push((role, face));
        } else if role == Role::Main {
            break;
        }
    }
    Ok(out)
}

/// Returns the face when the PDF can embed it. A CID-keyed CFF font whose
/// charset does not give one CID for each glyph gives `W_PDF_FONT_CID_KEYED`
/// and does not load: the PDF selects the glyphs of such a font by CID, so
/// without the map its glyphs would show wrong.
fn usable_face(
    context: &mut Context,
    path: &str,
    face: FaceData,
    quiet: bool,
) -> Option<Arc<FaceData>> {
    if face.is_cid_keyed_cff() && face.face().cid_map().is_none() {
        if !quiet {
            context.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_FONT_CID_KEYED",
                    format!(
                        "The font file {path} has CID-keyed CFF outlines with a charset that the embedded PDF engine cannot map. It uses the other fonts."
                    ),
                )
                .with_help("Use a TrueType font, a name-keyed OpenType CFF font or a CID-keyed font with a valid charset."),
            );
        }
        return None;
    }
    Some(Arc::new(face))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_the_core_faces_like_helvetica_and_courier() {
        let mut fonts = Fonts::core().unwrap();
        assert!((fonts.measure("Hi", Font::Regular) - 0.944).abs() < 0.01);
        assert!((fonts.measure("Hi!", Font::Mono) - 1.8).abs() < 0.01);
        assert!(fonts.measure("Hi", Font::Bold) > fonts.measure("Hi", Font::Regular) - 0.01);
    }

    #[test]
    fn names_the_core_resources_and_records_glyphs() {
        let mut fonts = Fonts::core().unwrap();
        let mut out = String::new();
        fonts.show(
            &mut out,
            "Ab",
            Font::Oblique,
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
            Font::MonoBold,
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
            Font::Regular,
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
            Font::Regular,
            10.0,
            [0.0; 3],
            (0.0, 0.0),
            Direction::Ltr,
            1.0,
        );
        assert!(!again.contains("BDC"), "{again}");
    }

    /// Returns a font file with one glyph and a `CFF ` table whose Top
    /// DICT is `top`.
    fn cff_font(top: &[u8]) -> Vec<u8> {
        let be =
            |values: &[u16]| -> Vec<u8> { values.iter().flat_map(|v| v.to_be_bytes()).collect() };
        let mut cff = vec![1, 0, 4, 1];
        cff.extend([0, 1, 1, 1, 2, b'A']);
        cff.extend([0, 1, 1, 1, 1 + u8::try_from(top.len()).unwrap()]);
        cff.extend(top);
        cff.extend([0, 0, 0, 0]);
        let mut head = vec![0u8; 54];
        head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        let mut hhea = vec![0u8; 36];
        hhea[34..36].copy_from_slice(&1u16.to_be_bytes());
        let mut maxp = be(&[0, 0x5000, 1]);
        maxp.extend([0, 0]);
        let tables: [(&[u8; 4], Vec<u8>); 5] = [
            (b"CFF ", cff),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", be(&[500, 0])),
            (b"maxp", maxp),
        ];
        let mut out = b"OTTO".to_vec();
        out.extend(be(&[5, 64, 2, 16]));
        let mut offset = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, data) in &tables {
            out.extend(*tag);
            out.extend([0; 4]);
            out.extend(u32::try_from(offset).unwrap().to_be_bytes());
            out.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
            body.extend(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            offset = 12 + 16 * tables.len() + body.len();
        }
        out.extend(body);
        out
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
    fn a_cid_keyed_cff_font_does_not_load() {
        // `ROS` (Adobe, Identity, 0) after a real number, then CharStrings.
        let cid = cff_font(&[139, 139, 139, 12, 30, 30, 0x1A, 0x2F, 12, 31, 139, 17]);
        let face = FaceData::new(cid, &FontLimits::default()).unwrap();
        assert!(face.is_cff() && face.is_cid_keyed_cff());
        let mut context = Context::pure();
        assert!(usable_face(&mut context, "cid.otf", face, false).is_none());
        let codes: Vec<&str> = context
            .diagnostics()
            .iter()
            .map(|d| d.code.as_str())
            .collect();
        assert_eq!(codes, ["W_PDF_FONT_CID_KEYED"]);

        let named = cff_font(&[30, 0x1A, 0x2F, 12, 31, 139, 17]);
        let face = FaceData::new(named, &FontLimits::default()).unwrap();
        assert!(face.is_cff() && !face.is_cid_keyed_cff());
        let mut context = Context::pure();
        assert!(usable_face(&mut context, "named.otf", face, false).is_some());
        assert!(context.diagnostics().is_empty());
    }

    #[test]
    fn a_missing_glyph_becomes_a_question_mark_and_a_warning() {
        let mut fonts = Fonts::core().unwrap();
        let runs = fonts.runs("\u{4E2D}", Font::Regular, Direction::Ltr);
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
        fonts.runs(text, Font::Regular, Direction::Ltr);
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
            Font::Regular,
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
        )
        .expect("the loadable font");
        assert_eq!(chosen.0.path, "/fonts/arimo.ttf");
        assert_eq!(chosen.1.len(), 1);
        assert!(
            choose_system_font(&mut context, &[file("/fonts/missing.ttf")]).is_none(),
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
            Font::Regular,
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
        fonts.runs(&sample, Font::Regular, Direction::Ltr);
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
