//! Font fallback and minimal shaping: character mapping, Arabic joining,
//! lam-alef ligatures and kerning.

use std::ops::Range;
use std::sync::Arc;
use weavon_ast::slicing::SliceExt as _;

use crate::emoji::{is_sequence_part, sequence_glyphs};
use crate::face::{Face, GlyphId};
use crate::facedata::FaceData;
use crate::fallback::{
    grapheme_clusters, is_ignorable_char, is_preserved_variation_or_tag, picture_form,
    resolve_cluster_in_faces,
};
use crate::grapheme::is_extended_pictographic;
use crate::nfc::nfc_clusters;
use crate::otl;
use crate::text::{Direction, needs_complex_shaper};

/// An ordered list of fonts. Lookup prefers the first font matching the
/// character's or cluster's presentation (picture or text) and falls back to
/// the first covering font.
#[derive(Clone, Debug, Default)]
pub struct FontStack {
    /// The fonts in fallback order.
    pub faces: Vec<Arc<FaceData>>,
}

impl FontStack {
    /// Returns an empty stack.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a font at the end of the fallback chain.
    pub fn push(&mut self, face: Arc<FaceData>) {
        self.faces.push(face);
    }

    /// Returns the index of the preferred font that maps `c`, and its glyph.
    ///
    /// Prefers the first covering font whose picture or text presentation
    /// matches [`picture_form`], falling back to the first covering font.
    /// A font of images also maps characters that are only a part of a
    /// sequence, for example a digit of a keycap. The function ignores a glyph
    /// without an image, unless `c` is a space.
    pub fn resolve_char(&self, c: char) -> Option<(usize, GlyphId)> {
        let picture = picture_form(c.encode_utf8(&mut [0; 4]));
        let mut fallback = None;
        for (i, f) in self.faces.iter().enumerate() {
            let face = f.face();
            let Some(glyph) = face.glyph(c) else {
                continue;
            };
            let visible = !face.is_bitmap_only()
                || c.is_whitespace()
                || face.glyph_bitmap(glyph, 0).is_some();
            if !visible {
                continue;
            }
            if picture.is_none_or(|picture| face.has_pictures() == picture) {
                return Some((i, glyph));
            }
            fallback.get_or_insert((i, glyph));
        }
        fallback
    }

    /// Returns the index of the preferred font that covers every visible
    /// (non-ignorable) code point of the grapheme cluster `cluster`, matching
    /// [`picture_form`] when possible and falling back to the first
    /// covering font.
    pub fn resolve_cluster(&self, cluster: &str) -> Option<usize> {
        resolve_cluster_in_faces(self.faces.iter(), cluster)
    }
}

/// One positioned glyph of a shaped run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapedGlyph {
    /// The index of the font in the [`FontStack`].
    pub face: usize,
    /// The glyph in that font.
    pub glyph: GlyphId,
    /// The byte range of the source text of the glyph in the run.
    pub cluster: Range<usize>,
    /// The advance width in font units of that font.
    pub advance: u16,
    /// The kerning in font units between this glyph and the next glyph in
    /// visual order (negative moves the next glyph closer).
    pub kern: i16,
    /// `true` when an RTL paired bracket or symbol was mirrored to its
    /// `Bidi_Mirroring_Glyph` while [`ShapedGlyph::cluster`] keeps the
    /// logical character.
    pub mirrored: bool,
}

/// One glyph of a [`PlacedRun`], pairing [`ShapedGlyph`] with OpenType `GPOS`
/// pen offsets in font units.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlacedGlyph {
    /// The shaped glyph metrics and cluster range.
    pub glyph: ShapedGlyph,
    /// Horizontal offset from the current pen position, in font units.
    pub x_offset: i16,
    /// Vertical offset from the baseline, in font units.
    pub y_offset: i16,
}

/// The result of [`shape_placed`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlacedRun {
    /// The direction of the run.
    pub direction: Direction,
    /// The glyphs with their offsets in visual order (left to right).
    pub glyphs: Vec<PlacedGlyph>,
    /// The characters that no font has, each once. They use `.notdef` of
    /// the first font.
    pub missing_chars: Vec<char>,
    /// The scripts in the run that need a complex shaper, each once.
    pub complex_scripts: Vec<&'static str>,
}

/// Returns the Unicode `Bidi_Mirroring_Glyph` for common paired brackets,
/// parentheses, guillemets, and directional math relations in RTL runs
/// (UAX #9 rule L4).
pub fn mirror_bidi_char(c: char) -> Option<char> {
    let cp = u16::try_from(u32::from(c)).ok()?;
    if cp < b'(' as u16 || (0x00BC..0x2039).contains(&cp) {
        return None;
    }
    let &[a, b] = MIRRORED.iter().find(|&&[a, b]| cp == a || cp == b)?;
    char::from_u32(u32::from(if a == cp { b } else { a }))
}

const MIRRORED: [[u16; 2]; 20] = [
    [0x0028, 0x0029],
    [0x003C, 0x003E],
    [0x005B, 0x005D],
    [0x007B, 0x007D],
    [0x00AB, 0x00BB],
    [0x2039, 0x203A],
    [0x2208, 0x220B],
    [0x2209, 0x220C],
    [0x2264, 0x2265],
    [0x226A, 0x226B],
    [0x2282, 0x2283],
    [0x2286, 0x2287],
    [0x2308, 0x2309],
    [0x230A, 0x230B],
    [0x27E8, 0x27E9],
    [0x27EA, 0x27EB],
    [0xFF08, 0xFF09],
    [0xFF1C, 0xFF1E],
    [0xFF3B, 0xFF3D],
    [0xFF5B, 0xFF5D],
];

/// The result of [`shape`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapedRun {
    /// The direction of the run.
    pub direction: Direction,
    /// The glyphs in visual order (left to right).
    pub glyphs: Vec<ShapedGlyph>,
    /// The characters that no font has, each once. They use `.notdef` of
    /// the first font.
    pub missing_chars: Vec<char>,
    /// The scripts in the run that need a complex shaper, each once.
    pub complex_scripts: Vec<&'static str>,
}

/// The Arabic joining type of a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Joining {
    /// Non-joining.
    U,
    /// Right-joining: joins only to the previous character.
    R,
    /// Dual-joining.
    D,
    /// Join-causing (tatweel and zero width joiner).
    C,
    /// Transparent (combining marks).
    T,
}

/// The positional form of an Arabic letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Isol,
    Fina,
    Init,
    Medi,
}

/// Returns the Unicode `Joining_Type` of `c` for the Arabic blocks.
fn joining(c: char) -> Joining {
    use Joining::{C, D, R, T, U};
    let cp = u32::from(c);
    if !(0x0300..=0xFE2F).contains(&cp) {
        return U;
    }
    if cp == 0x200D {
        return C;
    }
    if (0x0300..=0x036F).contains(&cp) || (0xFE20..=0xFE2F).contains(&cp) {
        return T;
    }
    if !(0x0610..=0x08FF).contains(&cp) {
        return U;
    }
    let off = (cp - 0x0610) as u16;
    // Packed (start_off, end_off | (kind << 10)) for 0x0610..=0x08FF (max off 0x2EF < 1024).
    const K_T: u16 = 1 << 10;
    const K_D: u16 = 2 << 10;
    const K_R: u16 = 3 << 10;
    const K_C: u16 = 4 << 10;
    const RANGES: [(u16, u16); 54] = [
        (0x000, 0x00A | K_T),
        (0x010, 0x010 | K_D),
        (0x012, 0x015 | K_R),
        (0x016, 0x016 | K_D),
        (0x017, 0x017 | K_R),
        (0x018, 0x018 | K_D),
        (0x019, 0x019 | K_R),
        (0x01A, 0x01E | K_D),
        (0x01F, 0x022 | K_R),
        (0x023, 0x02F | K_D),
        (0x030, 0x030 | K_C),
        (0x031, 0x037 | K_D),
        (0x038, 0x038 | K_R),
        (0x039, 0x03A | K_D),
        (0x03B, 0x04F | K_T),
        (0x05E, 0x05F | K_D),
        (0x060, 0x060 | K_T),
        (0x061, 0x063 | K_R),
        (0x065, 0x067 | K_R),
        (0x068, 0x077 | K_D),
        (0x078, 0x089 | K_R),
        (0x08A, 0x0A9 | K_D),
        (0x0AA, 0x0AA | K_R),
        (0x0AB, 0x0AF | K_D),
        (0x0B0, 0x0B0 | K_R),
        (0x0B1, 0x0B2 | K_D),
        (0x0B3, 0x0BB | K_R),
        (0x0BC, 0x0BC | K_D),
        (0x0BD, 0x0BD | K_R),
        (0x0BE, 0x0BE | K_D),
        (0x0BF, 0x0BF | K_R),
        (0x0C0, 0x0C1 | K_D),
        (0x0C2, 0x0C3 | K_R),
        (0x0C5, 0x0C5 | K_R),
        (0x0C6, 0x0CC | K_T),
        (0x0CF, 0x0D4 | K_T),
        (0x0D7, 0x0D8 | K_T),
        (0x0DA, 0x0DD | K_T),
        (0x0DE, 0x0DF | K_R),
        (0x0EA, 0x0EC | K_D),
        (0x0EF, 0x0EF | K_D),
        (0x140, 0x148 | K_D),
        (0x149, 0x14B | K_R),
        (0x14C, 0x15A | K_D),
        (0x15B, 0x15C | K_R),
        (0x15D, 0x160 | K_D),
        (0x161, 0x161 | K_R),
        (0x162, 0x162 | K_D),
        (0x163, 0x164 | K_R),
        (0x165, 0x167 | K_D),
        (0x168, 0x169 | K_R),
        (0x16A, 0x16F | K_D),
        (0x2C3, 0x2D1 | K_T),
        (0x2D3, 0x2EF | K_T),
    ];
    let idx = RANGES.partition_point(|&(start, _)| start <= off);
    let Some(&(start, tagged)) = idx.checked_sub(1).and_then(|i| RANGES.get(i)) else {
        return U;
    };
    if off < start || off > (tagged & 0x3FF) {
        return U;
    }
    match tagged >> 10 {
        1 => T,
        2 => D,
        3 => R,
        4 => C,
        _ => U,
    }
}

/// Returns true for characters that never have a visible glyph: controls,
/// format characters and variation selectors.
fn ignorable(c: char) -> bool {
    is_ignorable_char(c)
}

/// Arabic Presentation Forms-B and Forms-A (for Persian and Urdu): the base
/// letter, the first form, and the number of forms (isolated, final, initial,
/// medial).
const PRESENTATION_FORMS: &[(u16, u16, u8)] = &[
    (0x0621, 0xFE80, 1),
    (0x0622, 0xFE81, 2),
    (0x0623, 0xFE83, 2),
    (0x0624, 0xFE85, 2),
    (0x0625, 0xFE87, 2),
    (0x0626, 0xFE89, 4),
    (0x0627, 0xFE8D, 2),
    (0x0628, 0xFE8F, 4),
    (0x0629, 0xFE93, 2),
    (0x062A, 0xFE95, 4),
    (0x062B, 0xFE99, 4),
    (0x062C, 0xFE9D, 4),
    (0x062D, 0xFEA1, 4),
    (0x062E, 0xFEA5, 4),
    (0x062F, 0xFEA9, 2),
    (0x0630, 0xFEAB, 2),
    (0x0631, 0xFEAD, 2),
    (0x0632, 0xFEAF, 2),
    (0x0633, 0xFEB1, 4),
    (0x0634, 0xFEB5, 4),
    (0x0635, 0xFEB9, 4),
    (0x0636, 0xFEBD, 4),
    (0x0637, 0xFEC1, 4),
    (0x0638, 0xFEC5, 4),
    (0x0639, 0xFEC9, 4),
    (0x063A, 0xFECD, 4),
    (0x0641, 0xFED1, 4),
    (0x0642, 0xFED5, 4),
    (0x0643, 0xFED9, 4),
    (0x0644, 0xFEDD, 4),
    (0x0645, 0xFEE1, 4),
    (0x0646, 0xFEE5, 4),
    (0x0647, 0xFEE9, 4),
    (0x0648, 0xFEED, 2),
    (0x0649, 0xFEEF, 2),
    (0x064A, 0xFEF1, 4),
    // Arabic Presentation Forms-A (Persian and Urdu letters).
    (0x0671, 0xFB50, 2), // alef wasla
    (0x0679, 0xFB66, 4), // tteh
    (0x067E, 0xFB56, 4), // peh
    (0x0686, 0xFB7A, 4), // tcheh
    (0x0688, 0xFB88, 2), // ddal
    (0x0691, 0xFB8C, 2), // rreh
    (0x0698, 0xFB8A, 2), // jeh
    (0x06A9, 0xFB8E, 4), // keheh
    (0x06AF, 0xFB92, 4), // gaf
    (0x06BA, 0xFB9E, 2), // noon ghunna
    (0x06BE, 0xFBAA, 4), // heh doachashmee
    (0x06C0, 0xFBA4, 2), // heh with yeh above
    (0x06C1, 0xFBA6, 4), // heh goal
    (0x06CC, 0xFBFC, 4), // farsi yeh
    (0x06D2, 0xFBAE, 2), // yeh barree
    (0x06D3, 0xFBB0, 2), // yeh barree with hamza above
];

/// Returns the presentation form of an Arabic letter.
fn presentation_form(c: char, form: Form) -> Option<char> {
    let cp = u16::try_from(u32::from(c)).ok()?;
    let &(_, first, count) = PRESENTATION_FORMS.iter().find(|(b, _, _)| *b == cp)?;
    let index = match (form, count) {
        (_, 1) | (Form::Isol, _) => 0,
        (Form::Fina, _) => 1,
        (Form::Init, 2) => 0,
        (Form::Medi, 2) => 1,
        (Form::Init, _) => 2,
        (Form::Medi, _) => 3,
    };
    char::from_u32(u32::from(first) + index)
}

/// Returns `true` when a non-GSUB face has at least one joined presentation
/// form (or lam-alef ligature) for `c`.
fn has_presentation_joining(face: &Face<'_>, c: char) -> bool {
    let has_glyph = |form: Option<char>| form.and_then(|form| face.glyph(form)).is_some();
    let mut forms = [Form::Fina, Form::Init, Form::Medi].into_iter();
    let cp = u32::from(c);
    let mut alefs = ALEFS
        .into_iter()
        .filter(|&(alef, _)| c == LAM || cp == u32::from(alef))
        .flat_map(|(alef, _)| {
            let a = char::from_u32(u32::from(alef));
            [
                a.and_then(|a| lam_alef(a, false)),
                a.and_then(|a| lam_alef(a, true)),
            ]
        });
    forms.any(|form| has_glyph(presentation_form(c, form))) || alefs.any(has_glyph)
}

const LAM: char = '\u{0644}';

/// Each alef, and its ligature with a lam that does not join the letter
/// before.
const ALEFS: [(u16, u16); 4] = [
    (0x0622, 0xFEF5),
    (0x0623, 0xFEF7),
    (0x0625, 0xFEF9),
    (0x0627, 0xFEFB),
];

/// Returns the lam-alef ligature of the presentation forms for `alef`.
/// `joined` is true when the lam joins the previous letter.
fn lam_alef(alef: char, joined: bool) -> Option<char> {
    let cp = u16::try_from(u32::from(alef)).ok()?;
    let (_, ligature) = ALEFS.into_iter().find(|&(known, _)| known == cp)?;
    char::from_u32(u32::from(ligature) + u32::from(joined))
}

/// Computes the positional form of each character from its effective joining
/// type (logical order).
fn arabic_forms_from_types(types: &[Joining]) -> Vec<Option<Form>> {
    let mut joins = vec![(false, false); types.len()];
    let mut last: Option<(usize, Joining)> = None;
    for (i, &joining) in types.iter().enumerate() {
        if joining == Joining::T {
            continue;
        }
        if let Some((last, Joining::D | Joining::C)) = last
            && matches!(joining, Joining::R | Joining::D | Joining::C)
        {
            joins.at_mut(last).1 = true;
            joins.at_mut(i).0 = true;
        }
        last = Some((i, joining));
    }
    let letter = |&joining: &Joining| matches!(joining, Joining::R | Joining::D);
    let forms = joins.into_iter().map(|joins| match joins {
        (true, true) => Form::Medi,
        (true, false) => Form::Fina,
        (false, true) => Form::Init,
        (false, false) => Form::Isol,
    });
    let forms = types.iter().zip(forms);
    forms.map(|(t, form)| letter(t).then_some(form)).collect()
}

/// A glyph during shaping, in logical order.
struct Item {
    face: usize,
    glyph: GlyphId,
    cluster: Range<usize>,
    ch: char,
    form: Option<Form>,
    ligature_group: usize,
    x_offset: i16,
    y_offset: i16,
    zero_advance: bool,
    mirrored: bool,
}

/// Returns the kerning between two glyphs of one face with cached `GPOS`
/// lookups.
fn kern_with(face: &Face<'_>, lookups: &[u16], a: GlyphId, b: GlyphId) -> i16 {
    let gpos = face.opt_table(face.idx.gpos);
    if !lookups.is_empty()
        && let Some(v) = otl::pair_adjust(gpos, lookups, a.0, b.0)
    {
        return v;
    }
    face.kern_table(a, b)
}

/// The Arabic `GSUB` lookups of one face.
struct ArabicLookups {
    forms: [Vec<u16>; 4],
    ligatures: [Vec<u16>; 2],
    has_joined_forms: bool,
}

impl ArabicLookups {
    fn new(face: &Face<'_>) -> Option<Self> {
        let gsub = face.opt_table(face.idx.gsub);
        let filter = otl::script_feature_filter(gsub, *b"arab");
        let lookups = |feature: &[u8; 4]| otl::feature_lookups_in(gsub, *feature, &filter);
        let forms = [b"isol", b"fina", b"init", b"medi"].map(lookups);
        let ligatures = [b"rlig", b"liga"].map(lookups);
        let [_, joined @ ..] = &forms;
        let has_joined_forms = joined.iter().any(|lookups| !lookups.is_empty());
        forms
            .iter()
            .chain(&ligatures)
            .any(|lookups| !lookups.is_empty())
            .then_some(Self {
                forms,
                ligatures,
                has_joined_forms,
            })
    }

    fn form(&self, form: Form) -> &[u16] {
        self.forms.at(form as usize)
    }
}

const LIGATURE_WINDOW: usize = 8;

/// Returns the ligature that starts at the first item of `window`, and the
/// number of items that it replaces.
fn ligature_at(
    face: &Face<'_>,
    gsub: Option<&ArabicLookups>,
    window: &[Item],
    form: Form,
) -> Option<(GlyphId, usize)> {
    let first = window.first()?;
    let end = window.partition_point(|item| item.ligature_group == first.ligature_group);
    let window = &window[..end];
    if let Some(lookups) = gsub {
        let joined = window
            .iter()
            .take_while(|x| x.face == first.face && x.form.is_some());
        let mut seq = [0; LIGATURE_WINDOW];
        let mut len = 0;
        for (glyph, item) in seq.iter_mut().zip(joined) {
            *glyph = item.glyph.0;
            len += 1;
        }
        let table = face.opt_table(face.idx.gsub);
        if let Some((g, n)) = lookups
            .ligatures
            .iter()
            .find_map(|lookups| otl::ligature_subst(table, lookups, &seq[..len]))
        {
            return Some((GlyphId(g), n));
        }
        if lookups.has_joined_forms {
            return None;
        }
    }
    let next = window.get(1).filter(|next| next.face == first.face)?;
    if first.ch != LAM {
        return None;
    }
    let joined = matches!(form, Form::Fina | Form::Medi);
    lam_alef(next.ch, joined)
        .and_then(|lig| face.glyph(lig))
        .map(|g| (g, 2))
}

/// Shapes one run of text with one direction.
///
/// The function segments `run` into extended grapheme clusters and resolves
/// each cluster atomically against `stack` so base letters with combining
/// marks, emoji modifier/ZWJ sequences, and variation sequences stay in one
/// font. It then gives Arabic letters their joining forms (`isol`, `init`,
/// `medi`, `fina` from `GSUB`, or Arabic presentation forms when the font has
/// no Arabic `init`, `medi`, or `fina` lookups in `GSUB`), applies `rlig` and
/// `liga` ligatures (or presentation lam-alef ligatures when the font has no
/// Arabic joining lookups), and applies the kerning of each font. `run` is in
/// logical order; the result is in visual order.
pub fn shape(run: &str, stack: &FontStack, dir: Direction) -> ShapedRun {
    let placed = shape_placed(run, stack, dir);
    ShapedRun {
        direction: placed.direction,
        glyphs: placed.glyphs.into_iter().map(|g| g.glyph).collect(),
        missing_chars: placed.missing_chars,
        complex_scripts: placed.complex_scripts,
    }
}

/// Shapes one run of text like [`shape`] and preserves OpenType `GPOS` glyph
/// offsets (`x_offset`, `y_offset`) for callers that position marks or
/// composite emoji glyphs directly.
pub fn shape_placed(run: &str, stack: &FontStack, dir: Direction) -> PlacedRun {
    let chars = nfc_clusters(run);
    let faces: Vec<Face<'_>> = stack.faces.iter().map(|f| f.face()).collect();
    let Itemized {
        mut items,
        char_to_item,
        missing_chars,
        complex_scripts,
        has_joining,
    } = itemize(run, &chars, &faces, stack, dir);

    // Arabic `GSUB` lookups per face, read once for the run. Faces without
    // `init`, `medi`, or `fina` keep presentation forms and still run `isol`,
    // `rlig`, and `liga` lookups when present.
    let items = if has_joining {
        let arabic: Vec<Option<ArabicLookups>> = faces.iter().map(ArabicLookups::new).collect();
        apply_arabic_joining(&chars, &char_to_item, &faces, &arabic, &mut items);
        merge_arabic_ligatures(items, &faces, &arabic)
    } else {
        items
    };
    let mut glyphs = position_glyphs(&items, &faces);
    if dir == Direction::Rtl {
        reverse_rtl(&items, &mut glyphs);
    }
    PlacedRun {
        direction: dir,
        glyphs,
        missing_chars,
        complex_scripts,
    }
}

struct Itemized {
    items: Vec<Item>,
    char_to_item: Vec<Option<usize>>,
    missing_chars: Vec<char>,
    complex_scripts: Vec<&'static str>,
    has_joining: bool,
}

fn itemize(
    run: &str,
    chars: &[(Range<usize>, char)],
    faces: &[Face<'_>],
    stack: &FontStack,
    dir: Direction,
) -> Itemized {
    let clusters = grapheme_clusters(run);
    let mut missing_chars = Vec::new();
    let mut complex_scripts = Vec::new();
    let mut items: Vec<Item> = Vec::with_capacity(chars.len());
    let mut char_to_item: Vec<Option<usize>> = Vec::with_capacity(chars.len());
    let mut ligature_group = 0;
    let mut has_joining = false;
    let mut char_cursor = 0usize;

    for cluster_range in clusters {
        let group_start = char_cursor;
        while char_cursor < chars.len() && chars[char_cursor].0.start < cluster_range.end {
            char_cursor += 1;
        }
        let group = chars.at(group_start..char_cursor);
        if group.is_empty() {
            continue;
        }
        let cluster_has_pictograph = group.iter().any(|(_, c)| is_extended_pictographic(*c));

        // When a grapheme cluster has multiple visible code points (such as a
        // base letter plus combining mark or an emoji sequence), pick the first
        // face in `stack` that covers every visible code point in the cluster.
        let visible_count = group.iter().filter(|(_, c)| !ignorable(*c)).count();
        let cluster_text = run.get(cluster_range.clone()).unwrap_or_default();
        let picture = picture_form(cluster_text);
        let is_emoji = group.len() > 1
            && (cluster_has_pictograph || group.iter().any(|(_, c)| is_sequence_part(*c)));
        let atomic_face = if visible_count > 1 || is_emoji {
            let covers = |face: &Face<'_>| {
                let mut visible = group.iter().filter(|(_, c)| !ignorable(*c));
                visible.all(|(_, c)| face.glyph(*c).is_some())
            };
            let preferred = |face: &Face<'_>| {
                covers(face) && picture.is_none_or(|picture| face.has_pictures() == picture)
            };
            faces
                .iter()
                .position(preferred)
                .or_else(|| faces.iter().position(covers))
        } else {
            None
        };

        if is_emoji
            && let Some(face) = atomic_face
            && let Some(data) = faces.get(face)
        {
            let sequence: Vec<char> = group.iter().map(|(_, c)| *c).collect();
            if let Some(glyphs) = sequence_glyphs(data, &sequence) {
                char_to_item.push(Some(items.len()));
                char_to_item.resize(char_cursor, None);
                for (k, seq) in glyphs.iter().enumerate() {
                    let next = glyphs.get(k + 1).and_then(|next| group.get(next.index));
                    let end = next.map_or(cluster_range.end, |(span, _)| span.start);
                    items.push(Item {
                        face,
                        glyph: seq.glyph,
                        cluster: group.at(seq.index).0.start..end,
                        ch: group.at(seq.index).1,
                        ligature_group,
                        form: None,
                        x_offset: seq.x_offset,
                        y_offset: seq.y_offset,
                        zero_advance: seq.zero_advance,
                        mirrored: false,
                    });
                }
                continue;
            }
        }

        let mut last_item_in_cluster: Option<usize> = None;
        for (span, c) in group {
            let c = *c;
            if matches!(joining(c), Joining::R | Joining::D) {
                has_joining = true;
            }
            if let Some(script) = needs_complex_shaper(c)
                && !complex_scripts.contains(&script)
            {
                complex_scripts.push(script);
            }
            if ignorable(c) {
                // Both join controls interrupt Arabic ligatures, even though neither draws a glyph.
                if matches!(c, '\u{200c}' | '\u{200d}') {
                    ligature_group += 1;
                }
                // Preserve cluster-internal variation selectors, tags, and emoji
                // ZWJ in the preceding glyph's cluster range so PDF `/ToUnicode`
                // recovers the exact source text.
                let preserve_in_cluster =
                    is_preserved_variation_or_tag(c) || (c == '\u{200D}' && cluster_has_pictograph);
                if preserve_in_cluster
                    && let Some(prev_idx) = last_item_in_cluster
                    && let Some(prev_item) = items.get_mut(prev_idx)
                    && prev_item.cluster.end == span.start
                {
                    prev_item.cluster.end = span.end;
                }
                char_to_item.push(None);
                continue;
            }
            let mirrored_char = if dir == Direction::Rtl && visible_count == 1 {
                mirror_bidi_char(c)
            } else {
                None
            };
            let (face, glyph, mirrored) = if let Some(f) = atomic_face {
                let glyph = faces.get(f).and_then(|face| face.glyph(c));
                (f, glyph.unwrap_or_default(), false)
            } else {
                match mirrored_char.and_then(|m| stack.resolve_char(m)) {
                    Some((f, g)) => (f, g, true),
                    None => match stack.resolve_char(c) {
                        Some((f, g)) => (f, g, false),
                        None => {
                            if !missing_chars.contains(&c) {
                                missing_chars.push(c);
                            }
                            if faces.is_empty() {
                                char_to_item.push(None);
                                continue;
                            }
                            (0, GlyphId(0), false)
                        }
                    },
                }
            };
            let idx = items.len();
            items.push(Item {
                face,
                glyph,
                cluster: span.clone(),
                ch: c,
                ligature_group,
                form: None,
                x_offset: 0,
                y_offset: 0,
                zero_advance: false,
                mirrored,
            });
            last_item_in_cluster = Some(idx);
            char_to_item.push(Some(idx));
        }
    }
    Itemized {
        items,
        char_to_item,
        missing_chars,
        complex_scripts,
        has_joining,
    }
}

fn arabic_gsub(arabic: &[Option<ArabicLookups>], face: usize) -> Option<&ArabicLookups> {
    arabic.get(face)?.as_ref()
}

#[inline(never)]
fn apply_arabic_joining(
    chars: &[(Range<usize>, char)],
    char_to_item: &[Option<usize>],
    faces: &[Face<'_>],
    arabic: &[Option<ArabicLookups>],
    items: &mut [Item],
) {
    let types: Vec<Joining> = chars
        .iter()
        .enumerate()
        .map(|(k, &(_, c))| {
            let t = joining(c);
            if !matches!(t, Joining::R | Joining::D) {
                return t;
            }
            let Some(item_idx) = char_to_item.get(k).copied().flatten() else {
                return Joining::U;
            };
            let item = items.at(item_idx);
            if item.glyph.0 == 0 {
                return Joining::U;
            }
            if arabic_gsub(arabic, item.face).is_none() {
                let has_pf = faces
                    .get(item.face)
                    .is_some_and(|face| has_presentation_joining(face, item.ch));
                if !has_pf {
                    return Joining::U;
                }
            }
            t
        })
        .collect();
    let forms = arabic_forms_from_types(&types);
    for (k, form) in forms.into_iter().enumerate() {
        if let Some(item_idx) = char_to_item.get(k).copied().flatten() {
            items[item_idx].form = form;
        }
    }

    // Positional forms.
    for item in items.iter_mut() {
        let (Some(form), Some(face)) = (item.form, faces.get(item.face)) else {
            continue;
        };
        let lookups = arabic_gsub(arabic, item.face);
        let use_presentation = !lookups.is_some_and(|l| l.has_joined_forms);
        if use_presentation
            && let Some(g) = presentation_form(item.ch, form).and_then(|pf| face.glyph(pf))
        {
            item.glyph = g;
        } else if let Some(lookups) = lookups {
            let gsub = face.opt_table(face.idx.gsub);
            if let Some(g) = otl::single_subst(gsub, lookups.form(form), item.glyph.0) {
                item.glyph = GlyphId(g);
            }
        }
    }
}

#[inline(never)]
fn merge_arabic_ligatures(
    items: Vec<Item>,
    faces: &[Face<'_>],
    arabic: &[Option<ArabicLookups>],
) -> Vec<Item> {
    let mut merged: Vec<Item> = Vec::with_capacity(items.len());
    let mut rest = items.into_iter();
    let mut window: Vec<Item> = Vec::with_capacity(LIGATURE_WINDOW);
    loop {
        while window.len() < LIGATURE_WINDOW
            && let Some(next) = rest.next()
        {
            window.push(next);
        }
        let Some(item) = window.first() else { break };
        let merge = match (faces.get(item.face), item.form) {
            (Some(face), Some(form)) => {
                ligature_at(face, arabic_gsub(arabic, item.face), &window, form)
                    .filter(|(_, n)| *n >= 2)
            }
            _ => None,
        };
        let n = merge.map_or(1, |(_, n)| n.min(window.len()));
        let mut consumed = window.drain(..n);
        let Some(mut first) = consumed.next() else {
            break;
        };
        if let Some((glyph, _)) = merge {
            first.glyph = glyph;
            if let Some(last) = consumed.next_back() {
                first.cluster.end = last.cluster.end;
            }
        }
        merged.push(first);
    }
    merged
}

fn position_glyphs(items: &[Item], faces: &[Face<'_>]) -> Vec<PlacedGlyph> {
    let mut kern_lookups: Vec<Option<Vec<u16>>> = Vec::new();
    let mut glyphs: Vec<PlacedGlyph> = Vec::with_capacity(items.len());
    for (k, item) in items.iter().enumerate() {
        let Some(face) = faces.get(item.face) else {
            continue;
        };
        let advance = face.advance(item.glyph);
        let kern = if item.zero_advance {
            (-i32::from(advance)).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
        } else {
            match items.get(k + 1) {
                Some(next) if next.face == item.face && !next.zero_advance => {
                    if kern_lookups.is_empty() {
                        kern_lookups.resize_with(faces.len(), || None);
                    }
                    let lookups = kern_lookups
                        .get_mut(item.face)
                        .map(|slot| {
                            slot.get_or_insert_with(|| {
                                let gpos = face.opt_table(face.idx.gpos);
                                if gpos.is_empty() {
                                    Vec::new()
                                } else {
                                    otl::feature_lookups(gpos, *b"kern")
                                }
                            })
                            .as_slice()
                        })
                        .unwrap_or(&[]);
                    kern_with(face, lookups, item.glyph, next.glyph)
                }
                _ => 0,
            }
        };
        glyphs.push(PlacedGlyph {
            glyph: ShapedGlyph {
                face: item.face,
                glyph: item.glyph,
                cluster: item.cluster.clone(),
                advance,
                kern,
                mirrored: item.mirrored,
            },
            x_offset: item.x_offset,
            y_offset: item.y_offset,
        });
    }
    glyphs
}

#[inline(never)]
fn reverse_rtl(items: &[Item], glyphs: &mut Vec<PlacedGlyph>) {
    if !items.iter().any(|item| item.zero_advance) || items.len() != glyphs.len() {
        glyphs.reverse();
        // The kerning of a logical pair now sits on its right glyph; move it
        // to the left glyph of the visual pair.
        let kerns: Vec<i16> = glyphs.iter().map(|g| g.glyph.kern).collect();
        for (j, g) in glyphs.iter_mut().enumerate() {
            g.glyph.kern = kerns.get(j + 1).copied().unwrap_or(0);
        }
        return;
    }
    let mut groups: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    for (idx, item) in items.iter().enumerate().skip(1) {
        if !item.zero_advance {
            groups.push(start..idx);
            start = idx;
        }
    }
    if start < glyphs.len() {
        groups.push(start..glyphs.len());
    }
    let pair_kerns: Vec<i16> = groups
        .iter()
        .map(|range| {
            if range.len() == 1 {
                glyphs[range.start].glyph.kern
            } else {
                0
            }
        })
        .collect();
    let mut visual = Vec::with_capacity(glyphs.len());
    for rev_idx in (0..groups.len()).rev() {
        let range = groups[rev_idx].clone();
        let next_kern = rev_idx
            .checked_sub(1)
            .and_then(|prev| pair_kerns.get(prev).copied())
            .unwrap_or(0);
        let single = range.len() == 1;
        for idx in range {
            let mut glyph = glyphs[idx].clone();
            if single {
                glyph.glyph.kern = next_kern;
            }
            visual.push(glyph);
        }
    }
    *glyphs = visual;
}
