//! The fonts that a Word, Excel or PowerPoint file names. A name takes the
//! font itself when it is installed, then an open font with the same advance
//! widths, then a core face at the size that gives the text the width of the
//! named font. Each line then breaks near the place where Office breaks it.

use weavon_data::fonts::office_font;
use weavon_scene::FontFace;

use super::system::{FamilyReader, MAX_CSS_FAMILIES};
use super::*;

/// The shape of the text of an Office font. The numbers are in 1/10,000 of
/// the font size.
#[derive(Clone, Copy)]
pub(crate) struct Metrics {
    mono: bool,
    /// The width of the regular and of the bold text, relative to Arimo, or
    /// to Cousine for a monospaced font.
    width: [u16; 2],
    /// The parts of a line with single spacing above and below the baseline,
    /// from the ascent, the descent and the line gap of the font.
    line: [u16; 2],
    digit: u16,
}

const fn shape(width: [u16; 2], line: [u16; 2], digit: u16) -> Metrics {
    Metrics {
        mono: false,
        width,
        line,
        digit,
    }
}

const fn mono(width: u16, line: [u16; 2], digit: u16) -> Metrics {
    Metrics {
        mono: true,
        ..shape([width; 2], line, digit)
    }
}

const ARIAL: Metrics = shape([10_000, 10_000], [9381, 2119], 5560);
const TIMES: Metrics = shape([9100, 9100], [9337, 2163], 5000);

/// The shape of each font whose name has a word of the row. The first row
/// that agrees applies. The widths are from the text of PDF files of Word.
#[rustfmt::skip]
const SHAPES: [(&str, Metrics); 16] = [
    ("aptosdisplay", shape([8920, 8860], [9390, 2820], 5230)),
    ("aptosnarrow calibri carlito candara corbel", shape([9150, 8640], [9521, 2686], 5070)),
    ("aptos", shape([9660, 9450], [9390, 2820], 5340)),
    ("cambria caladea", shape([9770, 9700], [9502, 2222], 5540)),
    ("consolas inconsolata", mono(9160, [9060, 2640], 5500)),
    ("verdana", shape([11_500, 11_800], [10_054, 2100], 6360)),
    ("tahoma", shape([10_100, 10_700], [10_005, 2065], 5460)),
    ("segoeui selawik", shape([9960, 9950], [10_791, 2510], 5390)),
    ("centurygothic", shape([10_950, 10_040], [10_054, 2207], 5540)),
    ("bookantiqua palatino", shape([9980, 9630], [9233, 2832], 5000)),
    ("georgia gelasio", shape([9950, 10_740], [9170, 2192], 6140)),
    ("trebuchet", shape([10_270, 10_300], [9390, 2222], 5240)),
    ("comicsans", shape([10_700, 10_740], [11_025, 2915], 6100)),
    ("gillsans", shape([9190, 9970], [9180, 2305], 5010)),
    ("narrow condensed", shape([8200, 8200], [9381, 2119], 4560)),
    ("courier mono menlo lucidaconsole", mono(10_000, [8325, 3003], 6000)),
];

fn share(part: u16) -> f64 {
    f64::from(part) / 10_000.0
}

impl Metrics {
    pub(crate) fn of(name: &str) -> Self {
        let key = normalize_font_key(name);
        let row = SHAPES
            .iter()
            .find(|(words, _)| words.split(' ').any(|word| key.contains(word)));
        match row {
            Some((_, metrics)) => *metrics,
            None if classify_font_name(name) == Some(FontClass::Serif) => TIMES,
            None => ARIAL,
        }
    }

    /// The parts of a line with single spacing above and below the baseline,
    /// as factors of the font size.
    pub(crate) fn line(self) -> (f64, f64) {
        let [above, below] = self.line.map(share);
        (above, below)
    }

    /// The width of the widest digit, as a factor of the font size.
    pub(crate) fn digit(self) -> f64 {
        share(self.digit)
    }

    /// The width of regular or of bold text, relative to the core face.
    pub(crate) fn width(self, bold: bool) -> f64 {
        share(self.width[usize::from(bold)])
    }
}

/// Tells whether the characters of the font `name` are pictures and no letters.
pub(crate) fn is_symbol_font(name: &str) -> bool {
    let key = normalize_font_key(name);
    let pictures = ["wingdings", "webdings", "zapfdingbats"];
    key == "symbol" || pictures.iter().any(|prefix| key.starts_with(prefix))
}

/// The name of an Office font for each name of nearly the same design.
const ALIASES: [(&str, &str); 4] = [
    ("Calibri Light", "Calibri"),
    ("Courier", "Courier New"),
    ("Helvetica", "Arial"),
    ("Times", "Times New Roman"),
];

/// The font that `name` names. A file from a web page can have a list of
/// CSS families as the name, and Word then uses the first family.
pub(crate) fn first_name(name: &str) -> &str {
    let first = name.split(',').next().unwrap_or(name);
    first.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\''))
}

/// Returns `true` when `drawn` has the advance widths of the font `name`.
pub(crate) fn has_widths_of(drawn: &str, name: &str) -> bool {
    let open = office_font(name).map(|font| font.open);
    let same = |other: &str| drawn.eq_ignore_ascii_case(other);
    same(name) || open.is_some_and(same) || tinos(name).is_some_and(same)
}

fn tinos(name: &str) -> Option<&'static str> {
    name.eq_ignore_ascii_case("Times New Roman")
        .then_some("Tinos")
}

/// The families that can draw the text of `font`, the best one first.
fn families(font: &FontFace) -> impl Iterator<Item = &str> {
    let name = first_name(&font.name);
    let alias = ALIASES
        .iter()
        .find(|(from, _)| name.eq_ignore_ascii_case(from));
    let office = alias.map(|(_, office)| *office);
    let known = office.unwrap_or(name);
    let open = office_font(known).map(|font| font.open);
    let names = [
        Some(name),
        font.alt_name.as_deref(),
        office,
        open,
        tinos(known),
    ];
    names.into_iter().flatten()
}

/// What draws the text of one font of the source file.
#[derive(Clone)]
pub(super) struct SourceFont {
    pub(super) name: String,
    /// The family of `faces`.
    pub(super) drawn: String,
    /// Each face with its size, relative to the size of the text.
    pub(super) faces: Vec<(Arc<FaceData>, f64)>,
}

impl SourceFont {
    /// The core face of the font `name` at the size that gives its width.
    fn core(name: &str) -> Result<Self> {
        let [regular, bold, mono] = core_faces()?;
        let metrics = Metrics::of(name);
        let (drawn, faces): (_, &[_]) = if metrics.mono {
            ("Cousine", &[(mono, false)])
        } else {
            ("Arimo", &[(regular, false), (bold, true)])
        };
        let sized =
            |(face, bold): &(&Arc<FaceData>, bool)| (Arc::clone(face), metrics.width(*bold));
        Ok(Self {
            name: name.to_owned(),
            drawn: drawn.to_owned(),
            faces: faces.iter().map(sized).collect(),
        })
    }

    /// The font without the face `face`.
    pub(super) fn without(&self, face: &Arc<FaceData>) -> Result<Self> {
        let mut font = self.clone();
        font.faces.retain(|(data, _)| !Arc::ptr_eq(data, face));
        if font.faces.is_empty() {
            return Self::core(&self.name);
        }
        Ok(font)
    }
}

/// Finds what draws the text of each font of the source file, and adds the
/// faces that it loads to `extras`. `budget` limits the bytes of the files.
pub(super) fn source_fonts(
    context: &mut Context,
    fonts: &[FontFace],
    extras: &mut Vec<(Role, Arc<FaceData>)>,
    budget: usize,
) -> Result<Vec<SourceFont>> {
    let mut reader = FamilyReader::new(budget);
    let mut out: Vec<SourceFont> = Vec::with_capacity(fonts.len());
    let mut loaded = 0;
    for font in fonts {
        let mut found = None;
        for family in families(font) {
            let mut faces = faces_of_family(extras, family);
            if faces.is_empty() && loaded < MAX_CSS_FAMILIES {
                faces = reader.family(context, family);
                loaded += usize::from(!faces.is_empty());
                extras.extend(faces.iter().map(|face| (Role::Family, Arc::clone(face))));
            }
            if !faces.is_empty() {
                found = Some(SourceFont {
                    name: font.name.to_string(),
                    drawn: family.to_owned(),
                    faces: faces.into_iter().map(|face| (face, 1.0)).collect(),
                });
                break;
            }
        }
        out.push(match found {
            Some(found) => found,
            None => SourceFont::core(&font.name)?,
        });
    }
    Ok(out)
}

/// Gives each source font the places of its faces in `faces`. A core face with
/// a size of its own is a new face.
pub(super) fn place(sources: &[SourceFont], faces: &mut Vec<Face>) -> Vec<(String, Vec<usize>)> {
    let mut place = |(data, scale): &(Arc<FaceData>, f64)| {
        let same = |face: &Face| Arc::ptr_eq(&face.data, data) && face.scale == *scale;
        faces.iter().position(same).unwrap_or_else(|| {
            faces.push(Face {
                bold: data.face().style().is_bold(),
                scale: *scale,
                ..Face::new(Arc::clone(data))
            });
            faces.len() - 1
        })
    };
    sources
        .iter()
        .map(|source| {
            let places = source.faces.iter().map(&mut place).collect();
            (normalize_font_key(&source.name), places)
        })
        .collect()
}

/// The loaded faces that `name` names, with the rules of
/// `FontIndex::family_files`.
fn faces_of_family(extras: &[(Role, Arc<FaceData>)], name: &str) -> Vec<Arc<FaceData>> {
    let key = normalize_font_key(name);
    let named = |name: Option<&str>| name.is_some_and(|name| normalize_font_key(name) == key);
    let faces = || extras.iter().map(|(_, face)| face);
    let family = |family: Option<&str>| {
        let faces = faces().filter(|face| face.family_name() == family);
        faces.cloned().collect()
    };
    if let Some(face) = faces().find(|face| named(face.family_name())) {
        return family(face.family_name());
    }
    match faces().find(|face| named(face.postscript_name())) {
        Some(face) if face.face().style() == FaceStyle::REGULAR => family(face.family_name()),
        face => face.cloned().into_iter().collect(),
    }
}
