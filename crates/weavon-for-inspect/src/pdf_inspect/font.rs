//! Fonts: their names, their embedding and the widths of their characters.

use std::collections::{BTreeMap, HashSet};

use super::file::Pdf;
use super::page;
use super::standard;
use super::value::{Dict, Lexer, Value};
use crate::typeface;

/// The type of a PDF font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontKind {
    /// Type 1, or CFF with one-byte codes.
    Type1,
    /// TrueType with one-byte codes.
    TrueType,
    /// Glyphs that are drawing programs in the PDF.
    Type3,
    /// A composite font with CFF glyphs.
    CidType0,
    /// A composite font with TrueType glyphs.
    CidType2,
    /// A type that PDF does not define.
    Unknown,
}

/// A font that a page can use.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfFont {
    /// The PostScript name with no subset prefix, for example `Arimo-Bold`.
    pub name: String,
    /// The family, for example `Arimo`.
    pub family: String,
    /// The type.
    pub kind: FontKind,
    /// Whether the file has the font program.
    pub is_embedded: bool,
    /// Whether the name has a subset prefix, for example `ABCDEF+`.
    pub is_subset: bool,
    /// Whether each character has the same width, when the file tells it.
    pub is_monospaced: Option<bool>,
    /// Whether the letters have serifs, when the file or the family tells it.
    pub is_serif: Option<bool>,
    /// Characters per inch at 1 point, for a monospaced font.
    pub(crate) unit_pitch: Option<f64>,
    /// The number of the first page that can use the font.
    pub page: u32,
}

#[derive(Debug)]
enum Codes {
    /// One byte for each character, with the first code and the widths.
    One(usize, Vec<f64>),
    /// A 16-bit glyph selector, with width ranges by their first selector.
    Two(BTreeMap<u32, (u32, f64)>),
    /// A character map that this crate does not read.
    Unknown,
}

/// What the text operators need from a font.
#[derive(Debug)]
pub(super) struct Metrics {
    /// The place in the list of fonts.
    pub(super) index: usize,
    codes: Codes,
    default_width: Option<f64>,
    spaces: HashSet<u32>,
    pub(super) ascent: f64,
    pub(super) descent: f64,
    /// Whether the size operand is the type size. A Type 3 font can scale its glyphs.
    pub(super) has_true_size: bool,
}

/// One character of a string.
pub(super) struct Glyph {
    /// The width at a size of 1, or `None` when the file does not tell it.
    pub(super) width: Option<f64>,
    pub(super) is_space: bool,
    /// Whether word spacing applies.
    pub(super) is_word_space: bool,
}

impl Metrics {
    pub(super) fn glyphs<'a>(&'a self, text: &'a [u8]) -> impl Iterator<Item = Glyph> + 'a {
        let step = if matches!(self.codes, Codes::Two(_)) {
            2
        } else {
            1
        };
        text.chunks(step).map(|bytes| self.glyph(bytes))
    }

    fn glyph(&self, bytes: &[u8]) -> Glyph {
        let glyph = |code: u32, width: Option<f64>, is_word_space| Glyph {
            width: width.or(self.default_width),
            is_space: is_word_space || self.spaces.contains(&code),
            is_word_space,
        };
        match (&self.codes, bytes) {
            (Codes::One(first, widths), [byte]) => {
                let at = usize::from(*byte).checked_sub(*first);
                let width = at.and_then(|at| widths.get(at)).copied();
                glyph(u32::from(*byte), width, *byte == 32)
            }
            (Codes::Two(ranges), [a, b]) => {
                let code = u32::from(u16::from_be_bytes([*a, *b]));
                let width = ranges
                    .range(..=code)
                    .next_back()
                    .filter(|(_, (last, _))| code <= *last);
                glyph(code, width.map(|(_, (_, width))| *width), false)
            }
            _ => Glyph {
                width: None,
                is_space: false,
                is_word_space: false,
            },
        }
    }
}

pub(super) fn read(pdf: &Pdf<'_>, font: &Dict, index: usize, page: u32) -> (PdfFont, Metrics) {
    let subtype = pdf.name(font, "Subtype").unwrap_or_default();
    let descendant = pdf
        .get(font, "DescendantFonts")
        .and_then(|fonts| fonts.items().first())
        .and_then(|font| pdf.resolve(font).dict());
    let inner = descendant.unwrap_or(font);
    let kind = match pdf.name(inner, "Subtype").unwrap_or(subtype) {
        "Type1" | "MMType1" => FontKind::Type1,
        "TrueType" => FontKind::TrueType,
        "Type3" => FontKind::Type3,
        "CIDFontType0" => FontKind::CidType0,
        "CIDFontType2" => FontKind::CidType2,
        _ => FontKind::Unknown,
    };
    let descriptor = pdf.dict(inner, "FontDescriptor");
    let base = pdf
        .name(font, "BaseFont")
        .or_else(|| pdf.name(inner, "BaseFont"))
        .or_else(|| pdf.name(descriptor?, "FontName"))
        .or_else(|| pdf.name(font, "Name"))
        .unwrap_or("unnamed");
    let (name, is_subset) = typeface::without_subset_prefix(base);
    let declared_family = descriptor
        .and_then(|descriptor| pdf.get(descriptor, "FontFamily"))
        .and_then(Value::text)
        .map(super::text_string)
        .filter(|family| !family.trim().is_empty());
    let family = declared_family.map_or_else(
        || typeface::postscript_family(name),
        |f| typeface::family(&f),
    );
    let flags = descriptor
        .and_then(|descriptor| pdf.number(descriptor, "Flags"))
        .map_or(0, |flags| flags as u32);
    let widths = Widths::read(pdf, font, descendant, kind, name);
    let is_monospaced = if flags & 1 != 0 {
        Some(true)
    } else {
        widths
            .is_monospaced()
            .or_else(|| typeface::is_monospaced(&family))
    };
    let unit_pitch = widths
        .first_width()
        .filter(|_| is_monospaced == Some(true))
        .map(|width| crate::geometry::POINTS_PER_INCH / width);
    let is_serif = if flags & 2 != 0 {
        Some(true)
    } else {
        typeface::is_serif(&family)
    };
    let has_program = descriptor.is_some_and(|descriptor| {
        ["FontFile", "FontFile2", "FontFile3"]
            .iter()
            .filter_map(|key| descriptor.get(key))
            .any(|program| {
                matches!(pdf.raw_stream(program), Ok(Some((_, data))) if !data.is_empty())
            })
    });
    let (ascent, descent) = extent(pdf, font, descriptor, kind);
    let facts = PdfFont {
        name: name.to_owned(),
        family,
        kind,
        is_embedded: kind == FontKind::Type3 || has_program,
        is_subset,
        is_monospaced,
        is_serif,
        unit_pitch,
        page,
    };
    let metrics = Metrics {
        index,
        codes: widths.codes,
        default_width: widths.default,
        spaces: space_codes(pdf, font),
        ascent,
        descent,
        has_true_size: kind != FontKind::Type3
            || (page::matrix(pdf, font, "FontMatrix").y_scale() - 0.001).abs() < 1e-6,
    };
    (facts, metrics)
}

struct Widths {
    codes: Codes,
    default: Option<f64>,
}

impl Widths {
    fn read(
        pdf: &Pdf<'_>,
        font: &Dict,
        descendant: Option<&Dict>,
        kind: FontKind,
        name: &str,
    ) -> Self {
        if let Some(inner) = descendant {
            let is_identity = pdf.name(font, "Encoding") == Some("Identity-H");
            return Self {
                codes: if is_identity {
                    Codes::Two(cid_widths(pdf, inner))
                } else {
                    Codes::Unknown
                },
                default: Some(pdf.number(inner, "DW").unwrap_or(1000.0) / 1000.0),
            };
        }
        let scale = if kind == FontKind::Type3 {
            page::matrix(pdf, font, "FontMatrix").x_scale()
        } else {
            0.001
        };
        let widths: Vec<f64> = pdf
            .numbers(font, "Widths")
            .iter()
            .map(|width| width * scale)
            .collect();
        let missing = pdf
            .dict(font, "FontDescriptor")
            .map(|descriptor| pdf.number(descriptor, "MissingWidth").unwrap_or(0.0) * scale);
        if widths.is_empty()
            && let Some(widths) = standard::ascii_widths(pdf, font, name)
        {
            return Self {
                default: None,
                codes: Codes::One(32, widths),
            };
        }
        let is_courier = widths.is_empty() && name.starts_with("Courier");
        Self {
            default: if is_courier { Some(0.6) } else { missing },
            codes: Codes::One(
                pdf.number(font, "FirstChar")
                    .map_or(0, |first| first as usize),
                widths,
            ),
        }
    }

    fn each(&self) -> Vec<f64> {
        let widths = match &self.codes {
            Codes::One(_, widths) => widths.clone(),
            Codes::Two(ranges) => ranges.values().map(|(_, width)| *width).collect(),
            Codes::Unknown => Vec::new(),
        };
        widths.into_iter().filter(|width| *width > 0.0).collect()
    }

    fn first_width(&self) -> Option<f64> {
        self.each()
            .first()
            .copied()
            .or(self.default)
            .filter(|width| *width > 0.0)
    }

    /// Two different widths prove a proportional font. Equal widths prove nothing for a few
    /// characters, because the digits of most proportional fonts have one width.
    fn is_monospaced(&self) -> Option<bool> {
        const ENOUGH: usize = 12;
        let widths = self.each();
        let first = widths.first()?;
        let is_equal = widths.iter().all(|width| (width - first).abs() < 0.0015);
        match is_equal {
            false => Some(false),
            true if widths.len() >= ENOUGH => Some(true),
            true => None,
        }
    }
}

fn cid_widths(pdf: &Pdf<'_>, font: &Dict) -> BTreeMap<u32, (u32, f64)> {
    let mut ranges = BTreeMap::new();
    let mut items = pdf
        .get(font, "W")
        .map(Value::items)
        .unwrap_or_default()
        .iter()
        .map(|item| pdf.resolve(item));
    while let (Some(first), Some(next)) = (items.next().and_then(Value::number), items.next()) {
        let first = first as u32;
        if let Some(last) = next.number() {
            let Some(width) = items.next().and_then(Value::number) else {
                break;
            };
            ranges.insert(first, (last as u32, width / 1000.0));
        } else {
            for (code, width) in (first..=u32::MAX).zip(next.items()) {
                if let Some(width) = pdf.resolve(width).number() {
                    ranges.insert(code, (code, width / 1000.0));
                }
            }
        }
    }
    ranges
}

/// The height above and below the baseline at a size of 1.
fn extent(pdf: &Pdf<'_>, font: &Dict, descriptor: Option<&Dict>, kind: FontKind) -> (f64, f64) {
    if kind == FontKind::Type3 {
        let bounds = page::rect(pdf, font, "FontBBox");
        let scale = page::matrix(pdf, font, "FontMatrix").y_scale();
        return bounds.map_or((0.75, -0.25), |r| (r.top * scale, r.bottom * scale));
    }
    let field = |key| Some(pdf.number(descriptor?, key)? / 1000.0);
    let ascent = field("Ascent").filter(|ascent| (0.3..=1.3).contains(ascent));
    let descent = field("Descent").map(|descent| -descent.abs());
    (
        ascent.unwrap_or(0.75),
        descent.filter(|descent| *descent >= -0.6).unwrap_or(-0.25),
    )
}

/// The codes that `/ToUnicode` maps to a space.
fn space_codes(pdf: &Pdf<'_>, font: &Dict) -> HashSet<u32> {
    let mut codes = HashSet::new();
    let Some(Ok(map)) = font.get("ToUnicode").map(|map| pdf.stream(map)) else {
        return codes;
    };
    let mut lexer = Lexer::new(&map, 0, &pdf.budget);
    let mut texts: Vec<Value> = Vec::new();
    while let Some(value) = lexer.value() {
        let Value::Word(word) = value else {
            texts.push(value);
            continue;
        };
        let step = match word.as_str() {
            "endbfchar" => 2,
            "endbfrange" => 3,
            _ => {
                texts.clear();
                continue;
            }
        };
        for entry in texts.chunks_exact(step) {
            let (Some(first), Some(target)) = (entry.first().and_then(code), entry.last()) else {
                continue;
            };
            let targets = match target {
                Value::Array(items) => items.as_slice(),
                single => std::slice::from_ref(single),
            };
            codes.extend(
                (first..=u32::MAX)
                    .zip(targets)
                    .filter(|(_, target)| matches!(code(target), Some(0x20 | 0xa0)))
                    .map(|(code, _)| code),
            );
        }
        texts.clear();
    }
    codes
}

fn code(value: &Value) -> Option<u32> {
    let text = value.text().filter(|text| text.len() <= 4)?;
    Some(
        text.iter()
            .fold(0, |code, byte| code << 8 | u32::from(*byte)),
    )
}
