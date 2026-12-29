//! The fonts that a Word, Excel or PowerPoint file names. A name takes the
//! font itself when it is installed, then an open font with the same advance
//! widths, then a core face at the size that gives the text the width of the
//! named font. Each line then breaks near the place where Office breaks it.

use weavon_data::fonts::office_font;
use weavon_scene::FontFace;

use super::system::{FamilyReader, MAX_CSS_FAMILIES};
use super::*;

#[derive(Clone, Copy)]
pub(crate) struct Metrics {
    mono: bool,
    /// The width of the regular and of the bold text, relative to Arimo, or
    /// to Cousine for a monospaced font.
    width: [u16; 2],
    /// The parts of a line with single spacing above and below the baseline,
    /// from the ascent, the descent and the line gap of the font.
    line: [u16; 2],
    widest_digit: u16,
}

const fn shape(width: [u16; 2], line: [u16; 2], widest_digit: u16) -> Metrics {
    Metrics {
        mono: false,
        width,
        line,
        widest_digit,
    }
}

const fn mono(width: u16, line: [u16; 2], widest_digit: u16) -> Metrics {
    Metrics {
        mono: true,
        ..shape([width; 2], line, widest_digit)
    }
}

const ARIAL: Metrics = shape([10_000, 10_000], [9381, 2119], 5560);
const TIMES: Metrics = shape([9100, 9100], [9337, 2163], 5000);

/// The widths are from the text of PDF files of Word.
const SHAPE_WORDS: &str = concat!(
    "aptosdisplay\n",
    "aptosnarrow calibri carlito candara corbel\n",
    "aptos\n",
    "cambria caladea\n",
    "consolas inconsolata\n",
    "verdana\n",
    "tahoma\n",
    "segoeui selawik\n",
    "centurygothic\n",
    "bookantiqua palatino\n",
    "georgia gelasio\n",
    "trebuchet\n",
    "comicsans\n",
    "gillsans\n",
    "narrow condensed\n",
    "courier mono menlo lucidaconsole",
);

const SHAPE_METRICS: [Metrics; 16] = [
    shape([8920, 8860], [9390, 2820], 5230),
    shape([9150, 8640], [9521, 2686], 5070),
    shape([9660, 9450], [9390, 2820], 5340),
    shape([9770, 9700], [9502, 2222], 5540),
    mono(9160, [9060, 2640], 5500),
    shape([11_500, 11_800], [10_054, 2100], 6360),
    shape([10_100, 10_700], [10_005, 2065], 5460),
    shape([9960, 9950], [10_791, 2510], 5390),
    shape([10_950, 10_040], [10_054, 2207], 5540),
    shape([9980, 9630], [9233, 2832], 5000),
    shape([9950, 10_740], [9170, 2192], 6140),
    shape([10_270, 10_300], [9390, 2222], 5240),
    shape([10_700, 10_740], [11_025, 2915], 6100),
    shape([9190, 9970], [9180, 2305], 5010),
    shape([8200, 8200], [9381, 2119], 4560),
    mono(10_000, [8325, 3003], 6000),
];

fn share(part: u16) -> f64 {
    f64::from(part) / 10_000.0
}

impl Metrics {
    #[inline(never)]
    pub(crate) fn of(name: &str) -> Self {
        let key = normalize_font_key(name);
        let idx = SHAPE_WORDS
            .split('\n')
            .position(|words| words.split(' ').any(|word| key.contains(word)));
        match idx.and_then(|i| SHAPE_METRICS.get(i).copied()) {
            Some(metrics) => metrics,
            None if classify_font_name(name) == Some(FontClass::Serif) => TIMES,
            None => ARIAL,
        }
    }

    pub(crate) fn line(self) -> (f64, f64) {
        let [above, below] = self.line.map(share);
        (above, below)
    }

    pub(crate) fn widest_digit(self) -> f64 {
        share(self.widest_digit)
    }

    pub(crate) fn width(self, bold: bool) -> f64 {
        share(self.width[usize::from(bold)])
    }
}

pub(crate) fn is_symbol_font(name: &str) -> bool {
    let key = normalize_font_key(name);
    let pictures = ["wingdings", "webdings", "zapfdingbats"];
    key == "symbol" || pictures.iter().any(|prefix| key.starts_with(prefix))
}

const ALIASES: &str =
    "Calibri Light=Calibri\nCourier=Courier New\nHelvetica=Arial\nTimes=Times New Roman";

/// A file from a web page can have a list of CSS families as the name, and
/// Word then uses the first family.
pub(crate) fn first_name(name: &str) -> &str {
    let first = name.split(',').next().unwrap_or(name);
    first.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\''))
}

pub(crate) fn is_expected_face(drawn: &str, name: &str) -> bool {
    let open = office_font(name).map(|font| font.open);
    let same = |other: &str| drawn.eq_ignore_ascii_case(other);
    if same(name) || open.is_some_and(same) || tinos(name).is_some_and(same) {
        return true;
    }
    let mut matched = false;
    let canonical = weavon_office_metrics::visit_office_substitutes(name, |sub, source, fit| {
        if source == weavon_office_metrics::Source::Compatifont
            && fit == weavon_office_metrics::Fit::Widths
            && same(sub)
        {
            matched = true;
        }
    });
    canonical.is_some_and(same) || matched
}

fn tinos(name: &str) -> Option<&'static str> {
    name.eq_ignore_ascii_case("Times New Roman")
        .then_some("Tinos")
}

fn families(font: &FontFace) -> Vec<&str> {
    let name = first_name(&font.name);
    let office = ALIASES.split('\n').find_map(|entry| {
        let (from, to) = entry.split_once('=')?;
        name.eq_ignore_ascii_case(from).then_some(to)
    });
    let known = office.unwrap_or(name);
    let mut out = Vec::with_capacity(8);
    out.push(name);
    if let Some(alt) = font.alt_name.as_deref() {
        out.push(alt);
    }
    if let Some(office) = office {
        out.push(office);
    }
    let mut subs = Vec::new();
    if let Some(canonical) = weavon_office_metrics::visit_office_substitutes(known, |sub, _, _| {
        subs.push(sub);
    }) {
        out.push(canonical);
        out.extend(subs);
    }
    if let Some(open) = office_font(known).map(|font| font.open) {
        out.push(open);
    }
    if let Some(tinos) = tinos(known) {
        out.push(tinos);
    }
    out
}

#[derive(Clone)]
pub(super) struct SourceFont {
    pub(super) name: String,
    pub(super) drawn: String,
    pub(super) faces: Vec<(Arc<FaceData>, f64)>,
}

impl SourceFont {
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

    pub(super) fn without(&self, face: &Arc<FaceData>) -> Result<Self> {
        let mut font = self.clone();
        font.faces.retain(|(data, _)| !Arc::ptr_eq(data, face));
        if font.faces.is_empty() {
            return Self::core(&self.name);
        }
        Ok(font)
    }
}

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
