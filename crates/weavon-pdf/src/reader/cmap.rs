//! The fonts of a page: the character codes, their text and their widths.
//!
//! A font gives text through its `/ToUnicode` CMap first. A simple font
//! without a CMap entry uses its encoding: a base encoding and the
//! `/Differences` glyph names. The widths come from `/Widths` or `/W`, or
//! from the standard font metrics. The base font name and the font flags
//! give the bold, italic and monospace style.

use std::rc::Rc;

use weavon_cos::read::{CmapEvent, MAX_CMAP_ENTRIES, visit_cmap};
use weavon_cos::{BaseEncoding, glyph_text};

use crate::PdfResult as Result;

use super::budget::Steps;
use super::document::Document;
use super::parser::{Dict, Object};
use weavon_typeset::font::Font as StandardFont;

/// The largest number of entries that the reader processes in one `/W`
/// or `/Differences` array. Each entry of a range counts, a duplicate
/// entry too.
const MAX_WIDTH_ENTRIES: usize = 65_536;
/// The largest number of bytes of text that one CMap keeps.
pub(crate) const MAX_CMAP_TEXT_PER_CMAP: usize = 1 << 20;
/// The number of CIDs, which is the largest number of entries of a
/// `/CIDToGIDMap`.
const CIDS: usize = 1 << 16;
/// The default `/DW2` of a vertical font. It has the vertical origin `vy`
/// and then the vertical advance `w1y` (ISO 32000-1, 9.7.4.3).
const DEFAULT_DW2: [f64; 2] = [880.0, -1000.0];

/// A byte range of a codespace: the code length and the lowest and
/// highest code.
#[derive(Clone, Copy, Debug)]
struct Codespace {
    len: usize,
    low: u32,
    high: u32,
}

/// A parsed CMap: the codespace ranges and the text of each code.
#[derive(Debug, Default)]
pub(crate) struct CMap {
    codespaces: Vec<Codespace>,
    map: Vec<(u32, String)>,
    /// The bytes of text in `map`, replaced entries included.
    pub(crate) text: usize,
    vertical: bool,
    /// `true` when a work or text limit dropped a part of the CMap.
    pub(crate) truncated: bool,
}

/// Parses the CMap of a font. The work takes from the font work of the
/// document.
pub(super) fn font_cmap(document: &mut Document<'_>, data: &[u8]) -> Result<CMap> {
    let mut steps = document.font_steps(MAX_CMAP_ENTRIES);
    let max_text = document.cmap_text.min(MAX_CMAP_TEXT_PER_CMAP);
    let cmap = parse_cmap(data, &mut steps, max_text)?;
    document.spend_font_steps(&steps);
    document.cmap_text = document.cmap_text.saturating_sub(cmap.text);
    document.cmap_truncated |= cmap.truncated;
    Ok(cmap)
}

pub(crate) fn parse_cmap(data: &[u8], steps: &mut Steps<'_>, max_text: usize) -> Result<CMap> {
    let mut cmap = CMap::default();
    let complete = visit_cmap(data, &mut |event| {
        match event {
            CmapEvent::Step => return steps.step(),
            CmapEvent::CheckDeadline => steps.check_deadline()?,
            CmapEvent::Truncated => cmap.truncated = true,
            CmapEvent::Vertical(vertical) => cmap.vertical = vertical,
            CmapEvent::Space { len, low, high } => {
                cmap.codespaces.push(Codespace { len, low, high })
            }
            CmapEvent::Text(code, text) => return Ok(cmap.insert(code, text, max_text)),
            _ => {}
        }
        Ok(true)
    })?;
    cmap.truncated |= !complete;
    cmap.finish();
    Ok(cmap)
}

impl CMap {
    /// Returns `true` when no `beginbfchar` or `beginbfrange` mappings were parsed.
    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Decodes a raw PDF glyph byte sequence using this CMap's codespaces and mappings.
    pub(crate) fn decode_bytes(&self, bytes: &[u8]) -> Option<String> {
        let mut out = String::new();
        let mut pos = 0usize;
        while pos < bytes.len() {
            let mut matched = None;
            for len in 1..=4usize {
                let Some(slice) = bytes.get(pos..pos + len) else {
                    break;
                };
                let code = slice.iter().fold(0u32, |acc, &b| (acc << 8) | u32::from(b));
                let in_codespace =
                    self.codespaces.is_empty() || in_codespaces(&self.codespaces, code, len);
                if in_codespace && let Some(text) = self.get(code) {
                    matched = Some((len, text));
                    break;
                }
            }
            let (used, text) = matched?;
            if out.len() + text.len() > MAX_CMAP_TEXT_PER_CMAP {
                return None;
            }
            out.push_str(text);
            pos += used;
        }
        Some(out)
    }

    fn get(&self, code: u32) -> Option<&str> {
        self.map
            .binary_search_by_key(&code, |&(k, _)| k)
            .ok()
            .map(|i| self.map[i].1.as_str())
    }

    #[inline(never)]
    fn finish(&mut self) {
        weavon_ast::SortCold::sort_cold_by_key(self.map.as_mut_slice(), |&(k, _)| k);
        self.map.dedup_by(|later, earlier| {
            if later.0 == earlier.0 {
                earlier.1 = std::mem::take(&mut later.1);
                true
            } else {
                false
            }
        });
        let spaces = &mut self.codespaces;
        weavon_ast::SortCold::sort_cold_by_key(spaces.as_mut_slice(), |s| (s.len, s.low));
        spaces.dedup_by(|later, earlier| {
            let joined = later.len == earlier.len && later.low <= earlier.high;
            if joined {
                earlier.high = earlier.high.max(later.high);
            }
            joined
        });
    }

    /// Adds the text of one code. Returns `false` when the CMap would keep
    /// more than `max_text` bytes of text.
    fn insert(&mut self, code: u32, text: String, max_text: usize) -> bool {
        match self
            .text
            .checked_add(text.len())
            .filter(|&total| total <= max_text)
        {
            Some(total) => {
                self.text = total;
                self.map.push((code, text));
                true
            }
            None => false,
        }
    }
}

#[derive(Debug)]
enum Widths {
    Simple {
        first: u32,
        widths: Vec<f64>,
        missing: f64,
    },
    Composite {
        default: f64,
        widths: Vec<(u32, f64)>,
    },
    /// No widths in the file: the metrics of a standard font.
    Standard(StandardFont),
    Fixed(f64),
}

#[derive(Debug)]
struct VerticalMetrics {
    default: [f64; 2],
    metrics: Vec<(u32, [f64; 3])>,
}

impl VerticalMetrics {
    /// The default vertical origin is at half of the horizontal width
    /// `width` (ISO 32000-1, 9.7.4.3).
    fn of(&self, code: u32, width: f64, scale: f64) -> Vertical {
        let [vy, w1y] = self.default;
        let [advance, x, y] = self
            .metrics
            .binary_search_by_key(&code, |&(k, _)| k)
            .ok()
            .and_then(|index| self.metrics.get(index))
            .map_or([w1y, width / 2.0, vy], |&(_, metrics)| metrics);
        Vertical {
            advance: advance * scale,
            origin: (x * scale, y * scale),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Vertical {
    /// The vertical advance `w1y`. A negative advance moves down.
    pub(crate) advance: f64,
    /// The position `(vx, vy)` of the vertical origin from the horizontal
    /// origin.
    pub(crate) origin: (f64, f64),
}

/// One font of a page.
#[derive(Debug)]
pub(crate) struct Font {
    composite: bool,
    to_unicode: Option<CMap>,
    /// How a code gives its text when the `/ToUnicode` CMap has no entry.
    unicode: Option<UnicodeCodes>,
    /// The `/Encoding` is a predefined Unicode CMap, so a code is not a CID
    /// of the `/W` array.
    predefined: bool,
    /// The text of each code of a simple font.
    simple: Vec<Option<String>>,
    /// The code spaces of a composite font.
    codespaces: Vec<Codespace>,
    cid_to_gid: Option<Vec<u16>>,
    widths: Widths,
    vertical: Option<VerticalMetrics>,
    /// The size of one width unit in text space: 1/1000, or the
    /// `/FontMatrix` scale of a Type 3 font.
    scale: f64,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) monospace: bool,
    pub(crate) name: Rc<str>,
    pub(crate) needs_substitute: bool,
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
}

const EM_ASCENT: f64 = 0.8;
const EM_DESCENT: f64 = -0.2;

/// One glyph of a string.
pub(crate) struct Glyph<'f> {
    pub(crate) code: u32,
    pub(crate) text: &'f str,
    /// The advance width in text space for a font size of 1.
    pub(crate) width: f64,
    /// `true` for the single-byte code 32, which takes word spacing.
    pub(crate) is_space: bool,
    pub(crate) vertical: Option<Vertical>,
}

impl Font {
    /// A font for text that names no font: Helvetica with the WinAnsi
    /// encoding.
    pub(crate) fn fallback() -> Self {
        Font {
            composite: false,
            to_unicode: None,
            unicode: None,
            predefined: false,
            simple: simple_table(BaseEncoding::WinAnsi),
            codespaces: Vec::new(),
            cid_to_gid: None,
            widths: Widths::Standard(StandardFont::REGULAR),
            vertical: None,
            scale: 0.001,
            bold: false,
            italic: false,
            monospace: false,
            name: Rc::from("Helvetica"),
            needs_substitute: true,
            ascent: EM_ASCENT,
            descent: EM_DESCENT,
        }
    }

    /// Loads a font dictionary. Damaged parts fall back to defaults; only
    /// limits and the deadline are errors.
    pub(crate) fn load(document: &mut Document<'_>, dict: &Dict) -> Result<Font> {
        let subtype = dict.get_name("Subtype").unwrap_or("");
        let base = document.lookup(dict, "BaseFont")?;
        let base_font = base.as_name().unwrap_or("");
        let composite = subtype == "Type0";
        let descendant = if composite {
            match document.lookup(dict, "DescendantFonts")? {
                Object::Array(items) => match items.first() {
                    Some(item) => document.resolve(item)?.as_dict().cloned(),
                    None => None,
                },
                other => other.as_dict().cloned(),
            }
        } else {
            None
        };
        let metrics_dict = descendant.as_ref().unwrap_or(dict);
        let descriptor = document.lookup_dict(metrics_dict, "FontDescriptor")?;
        let flags = descriptor.get_i64("Flags").unwrap_or(0);
        let weight = descriptor.get_f64("FontWeight").unwrap_or(0.0);
        let angle = descriptor.get_f64("ItalicAngle").unwrap_or(0.0);
        let name = strip_subset(base_font).to_ascii_lowercase();
        let bold = has_word(&name, &["bold", "black", "heavy", "semibold", "demi"])
            || weight >= 600.0
            || flags & 0x40000 != 0;
        let italic =
            has_word(&name, &["italic", "oblique"]) || angle.abs() > 0.5 || flags & 0x40 != 0;
        let name_without_unicode = name.replace("unicode", "");
        let monospace = has_word(
            &name_without_unicode,
            &[
                "courier", "mono", "code", "consol", "menlo", "cousine", "monaco",
            ],
        ) || flags & 1 != 0;

        let (to_unicode, identity_unicode) = match document.lookup(dict, "ToUnicode")? {
            Object::Stream(stream) => match document.decode_stream(&stream)? {
                Ok(data) => (Some(font_cmap(document, &data)?), false),
                Err(_) => (None, false),
            },
            Object::Name(name) => (None, name.starts_with("Identity")),
            _ => (None, false),
        };
        let encoding = match composite {
            true => document.lookup(dict, "Encoding")?,
            false => Object::Null,
        };
        let predefined = encoding.as_name().and_then(unicode_cmap);

        let mut font = Font {
            composite,
            to_unicode,
            unicode: match predefined {
                Some((codes, _)) => Some(codes),
                None => identity_unicode.then_some(UnicodeCodes::Scalar),
            },
            predefined: predefined.is_some(),
            simple: Vec::new(),
            codespaces: Vec::new(),
            cid_to_gid: None,
            widths: Widths::Fixed(0.5),
            vertical: None,
            scale: 0.001,
            bold,
            italic,
            monospace,
            needs_substitute: subtype != "Type3"
                && !["FontFile", "FontFile2", "FontFile3"]
                    .iter()
                    .any(|key| descriptor.get(key).is_some())
                && !weavon_ast::is_name!(
                    base_font.split('-').next().unwrap_or_default(),
                    "Helvetica" | "Times" | "Courier" | "Symbol" | "ZapfDingbats"
                ),
            name: Rc::from(
                base.as_name()
                    .or_else(|| dict.get_name("Name"))
                    .unwrap_or(""),
            ),
            ascent: EM_ASCENT,
            descent: EM_DESCENT,
        };
        if composite {
            let (codespaces, vertical) = match encoding {
                Object::Stream(stream) => {
                    let mode = stream.dict.get_i64("WMode") == Some(1);
                    match document.decode_stream(&stream)? {
                        Ok(data) => {
                            let cmap = font_cmap(document, &data)?;
                            (cmap.codespaces, mode || cmap.vertical)
                        }
                        Err(_) => (Vec::new(), mode),
                    }
                }
                Object::Name(name) => (
                    predefined.map_or_else(Vec::new, |(_, spaces)| spaces.to_vec()),
                    &*name == "V" || name.ends_with("-V"),
                ),
                _ => (Vec::new(), false),
            };
            font.codespaces = codespaces;
            if font.codespaces.is_empty()
                && let Some(cmap) = &font.to_unicode
            {
                font.codespaces = cmap.codespaces.clone();
            }
            if font.codespaces.is_empty() {
                font.codespaces.push(Codespace {
                    len: 2,
                    low: 0,
                    high: 0xFFFF,
                });
            }
            let default = metrics_dict.get_f64("DW").unwrap_or(1000.0);
            let widths = cid_metrics(document, metrics_dict, "W", 1)?;
            let widths = widths.into_iter().map(|(cid, [width, ..])| (cid, width));
            font.widths = Widths::Composite {
                default,
                widths: widths.collect(),
            };
            if vertical {
                let default = match document.lookup(metrics_dict, "DW2")? {
                    Object::Array(items) if items.len() == 2 => {
                        numbers(&items).map_or(DEFAULT_DW2, |[vy, w1y, _]| [vy, w1y])
                    }
                    _ => DEFAULT_DW2,
                };
                font.vertical = Some(VerticalMetrics {
                    default,
                    metrics: cid_metrics(document, metrics_dict, "W2", 3)?,
                });
            }
            if metrics_dict.get_name("Subtype") == Some("CIDFontType2")
                && let Object::Stream(map) = document.lookup(metrics_dict, "CIDToGIDMap")?
                && let Ok(map) = document.decode_stream(&map)?
            {
                font.cid_to_gid = Some(
                    map.as_chunks()
                        .0
                        .iter()
                        .take(CIDS)
                        .map(|&pair| u16::from_be_bytes(pair))
                        .collect(),
                );
            }
        } else {
            font.simple = simple_encoding(document, dict, subtype, &name)?;
            if subtype == "Type3"
                && let Some(matrix) = document.lookup(dict, "FontMatrix")?.as_array()
                && let Some(scale) = matrix.first().and_then(Object::as_f64)
            {
                font.scale = scale.abs();
            }
            font.widths = simple_widths(document, dict, &descriptor, &name, bold)?;
        }
        let metric = |key| descriptor.get_f64(key);
        if let (Some(ascent), Some(descent)) = (metric("Ascent"), metric("Descent"))
            && ascent > descent
        {
            font.ascent = ascent * font.scale;
            font.descent = descent * font.scale;
        }
        Ok(font)
    }

    pub(crate) fn can_give(&self, is_match: fn(&str) -> bool) -> bool {
        let mapped = self.to_unicode.iter().flat_map(|cmap| &cmap.map);
        self.unicode.is_some()
            || mapped.map(|(_, text)| text).any(|text| is_match(text))
            || self.simple.iter().flatten().any(|text| is_match(text))
    }

    /// Calls `each` for each glyph of a string, stopping when it returns `false`.
    pub(crate) fn glyphs(&self, bytes: &[u8], mut each: impl FnMut(Glyph<'_>) -> bool) {
        let mut position = 0usize;
        while let Some(&b) = bytes.get(position) {
            let (code, len) = if self.composite {
                self.next_code(bytes.get(position..).unwrap_or_default())
            } else {
                (u32::from(b), 1)
            };
            position += len;
            let units = match self.unicode.filter(|_| self.predefined) {
                Some(codes) => unicode_width(codes.text(code, len), &self.widths),
                None => self.width(code),
            };
            let vertical = self
                .vertical
                .as_ref()
                .map(|metrics| metrics.of(code, units, self.scale));
            let width = units * self.scale;
            let mapped = self.to_unicode.as_ref().and_then(|cmap| cmap.get(code));
            let mut buffer = [0u8; 4];
            let text: &str = match mapped {
                Some(text) => text,
                None => match self.unicode {
                    Some(codes) => codes
                        .text(code, len)
                        .unwrap_or(char::REPLACEMENT_CHARACTER)
                        .encode_utf8(&mut buffer),
                    None if !self.composite => self
                        .simple
                        .get(code as usize)
                        .and_then(Option::as_deref)
                        .unwrap_or("\u{FFFD}"),
                    None => "\u{FFFD}",
                },
            };
            if !each(Glyph {
                code,
                text,
                width,
                is_space: len == 1 && code == 32,
                vertical,
            }) {
                break;
            }
        }
    }

    pub(crate) fn is_vertical(&self) -> bool {
        self.vertical.is_some()
    }

    /// A TrueType CID font maps the CID through its `/CIDToGIDMap`
    /// (ISO 32000-1, Table 117).
    pub(crate) fn glyph_id(&self, code: u32) -> u32 {
        match &self.cid_to_gid {
            Some(map) => usize::try_from(code)
                .ok()
                .and_then(|cid| map.get(cid))
                .map_or(0, |&gid| u32::from(gid)),
            None => code,
        }
    }

    fn next_code(&self, bytes: &[u8]) -> (u32, usize) {
        for len in 1..=4usize.min(bytes.len()) {
            let code = be(bytes.get(..len).unwrap_or_default());
            if in_codespaces(&self.codespaces, code, len) {
                return (code, len);
            }
        }
        let len = 2.min(bytes.len());
        (be(bytes.get(..len).unwrap_or_default()), len)
    }

    fn width(&self, code: u32) -> f64 {
        match &self.widths {
            Widths::Simple {
                first,
                widths,
                missing,
            } => code
                .checked_sub(*first)
                .and_then(|index| widths.get(index as usize))
                .copied()
                .unwrap_or(*missing),
            Widths::Composite { default, widths } => widths
                .binary_search_by_key(&code, |&(k, _)| k)
                .ok()
                .map_or(*default, |i| widths[i].1),
            Widths::Standard(font) => {
                f64::from(font.glyph_width(u8::try_from(code).unwrap_or(b'n')))
            }
            Widths::Fixed(width) => *width * 1000.0,
        }
    }
}

/// How the code of a Unicode CMap gives its character.
#[derive(Clone, Copy, Debug)]
enum UnicodeCodes {
    /// The code is the Unicode scalar value: UCS-2, UTF-32 and an
    /// `Identity` `/ToUnicode`.
    Scalar,
    /// A code of 4 bytes is a UTF-16 surrogate pair.
    Utf16,
    /// The bytes of the code are UTF-8.
    Utf8,
}

impl UnicodeCodes {
    fn text(self, code: u32, len: usize) -> Option<char> {
        match (self, len) {
            (UnicodeCodes::Utf16, 4) => char::decode_utf16([(code >> 16) as u16, code as u16])
                .next()?
                .ok(),
            (UnicodeCodes::Utf8, _) => {
                let bytes = code.to_be_bytes();
                let text = std::str::from_utf8(bytes.get(4 - len.min(4)..)?).ok()?;
                text.chars().next()
            }
            _ => char::from_u32(code),
        }
    }
}

const UCS2: [Codespace; 1] = [space(2, 0, 0xFFFF)];
const UTF16: [Codespace; 3] = [
    space(2, 0, 0xD7FF),
    space(2, 0xE000, 0xFFFF),
    space(4, 0xD800_DC00, 0xDBFF_DFFF),
];
const UTF32: [Codespace; 1] = [space(4, 0, 0x10_FFFF)];
const UTF8: [Codespace; 4] = [
    space(1, 0, 0x7F),
    space(2, 0xC280, 0xDFBF),
    space(3, 0xE0_A080, 0xEF_BFBF),
    space(4, 0xF090_8080, 0xF48F_BFBF),
];

const fn space(len: usize, low: u32, high: u32) -> Codespace {
    Codespace { len, low, high }
}

/// Reads the name of a predefined Unicode CMap, such as `UniGB-UCS2-H` or
/// `UniJIS-UTF16-V` (ISO 32000-1, Table 118). Its codes are UCS-2, UTF-16,
/// UTF-32 or UTF-8 bytes, so the text needs no table.
fn unicode_cmap(name: &str) -> Option<(UnicodeCodes, &'static [Codespace])> {
    let form = name.strip_prefix("Uni")?.split('-').nth(1)?;
    Some(weavon_ast::match_name! { form,
        "UCS2" => (UnicodeCodes::Scalar, &UCS2[..]),
        "UTF16" => (UnicodeCodes::Utf16, &UTF16[..]),
        "UTF32" => (UnicodeCodes::Scalar, &UTF32[..]),
        "UTF8" => (UnicodeCodes::Utf8, &UTF8[..]),
        _ => return None,
    })
}

/// The advance of a code of a predefined Unicode CMap: half of an em for a
/// narrow Latin or half-width character, and the default width for the
/// rest.
fn unicode_width(c: Option<char>, widths: &Widths) -> f64 {
    let narrow = c.is_some_and(
        |c| matches!(c, '\0'..='\u{24F}' | '\u{FF61}'..='\u{FFDC}' | '\u{FFE8}'..='\u{FFEE}'),
    );
    match widths {
        _ if narrow => 500.0,
        Widths::Composite { default, .. } => *default,
        _ => 1000.0,
    }
}

/// Returns `true` when a range has `code` of `len` bytes. `CMap::finish` puts
/// the ranges in order and joins the ranges that overlap.
fn in_codespaces(spaces: &[Codespace], code: u32, len: usize) -> bool {
    let index = spaces.partition_point(|space| (space.len, space.high) < (len, code));
    spaces
        .get(index)
        .is_some_and(|space| space.len == len && space.low <= code)
}

fn be(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(0u32, |value, &byte| value << 8 | u32::from(byte))
}

fn has_word(name: &str, words: &[&str]) -> bool {
    words.iter().any(|word| name.contains(word))
}

/// Removes a subset prefix such as `ABCDEF+`.
fn strip_subset(name: &str) -> &str {
    match name.split_once('+') {
        Some((prefix, rest))
            if prefix.len() == 6 && prefix.bytes().all(|b| b.is_ascii_uppercase()) =>
        {
            rest
        }
        _ => name,
    }
}

fn simple_table(base: BaseEncoding) -> Vec<Option<String>> {
    (0..=255u8)
        .map(|code| base.decode(code).map(String::from))
        .collect()
}

fn simple_encoding(
    document: &mut Document<'_>,
    dict: &Dict,
    subtype: &str,
    name: &str,
) -> Result<Vec<Option<String>>> {
    let symbolic = has_word(name, &["symbol", "dingbats"]);
    let default = if subtype == "TrueType" || symbolic {
        BaseEncoding::WinAnsi
    } else {
        BaseEncoding::Standard
    };
    let encoding = document.lookup(dict, "Encoding")?;
    let (base, differences) = match &encoding {
        Object::Name(name) => (
            BaseEncoding::from_name(name.as_bytes()).unwrap_or(default),
            Vec::new(),
        ),
        Object::Dict(encoding) => {
            let base = encoding
                .get_name("BaseEncoding")
                .and_then(|name| BaseEncoding::from_name(name.as_bytes()))
                .unwrap_or(default);
            let differences = match document.lookup(encoding, "Differences")? {
                Object::Array(items) => {
                    let mut steps = document.font_steps(MAX_WIDTH_ENTRIES);
                    let table = differences(
                        &items,
                        &mut steps,
                        &mut document.cmap_text,
                        subtype == "Type3",
                    )?;
                    document.spend_font_steps(&steps);
                    table
                }
                _ => Vec::new(),
            };
            (base, differences)
        }
        _ => (default, Vec::new()),
    };
    let builtin = subtype == "Type1"
        && match encoding {
            Object::Null => true,
            Object::Dict(ref dict) => dict.get("BaseEncoding").is_none(),
            _ => false,
        };
    let mut table = simple_table(base);
    if builtin {
        let family = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let slots = match family {
            "cmex" | "txexs" => concat!(
                "()[]⌊⌋⌈⌉{}⟨⟩∣∥/\\",
                "()()[]⌊⌋⌈⌉{}⟨⟩/\\",
                "()[]⌊⌋⌈⌉{}⟨⟩/\\/\\",
                "⎛⎞⎡⎤⎣⎦⎢⎥⎧⎫⎩⎭⎨⎬⎪⏐",
                "⎝⎠⎜⎟⟨⟩⨆⨆∮∮⨀⨀⨁⨁⨂⨂",
                "∑∏∫⋃⋂⨄⋀⋁∑∏∫⋃⋂⨄⋀⋁",
                "∐∐ˆˆˆ˜˜˜[]⌊⌋⌈⌉{}",
                "√√√√⎷⏐┌‖↑↓╭╮╰╯⇑⇓",
            ),
            "cmsy" => concat!(
                "−·×∗÷⋄±∓⊕⊖⊗⊘⊙◯∘∙",
                "≍≡⊆⊇≤≥≼≽∼≈⊂⊃≪≫≺≻",
                "←→↑↓↔↗↘≃⇐⇒⇑⇓⇔↖↙∝",
                "′∞∈∋△▽̸↦∀∃¬∅ℜℑ⊤⊥",
                "ℵABCDEFGHIJKLMNOPQRSTUVWXYZ∪∩⊎∧∨",
                "⊢⊣⌊⌋⌈⌉{}⟨⟩∣∥↕⇕∖≀",
                "√∐∇∫⊔⊓⊑⊒§†‡¶♣♢♡♠",
            ),
            "cmmi" => concat!(
                "ΓΔΘΛΞΠΣΥΦΨΩαβγδϵ",
                "ζηθικλμνξπρστυϕχ",
                "ψωεϑϖϱςφ↼↽⇀⇁↩↪▷◁",
                "0123456789.,</>⋆",
                "∂ABCDEFGHIJKLMNOPQRSTUVWXYZ♭♮♯⌣⌢",
                "ℓabcdefghijklmnopqrstuvwxyzıȷ℘⃗⁀",
            ),
            _ => "",
        };
        for (slot, c) in table.iter_mut().zip(slots.chars()) {
            *slot = Some(c.into());
        }
        if name == "txexs" {
            for (slot, c) in table[205..].iter_mut().zip("∑∏∫⋃⋂⨄⋀⋁∑∏∫⋃⋂⨄⋀⋁".chars())
            {
                *slot = Some(c.into());
            }
        } else if name == "txsyc" {
            table[27] = Some("≃".into());
        }
    }
    for (code, text) in differences {
        table[usize::from(code)] = text;
    }
    Ok(table)
}

fn math_glyph(name: &str) -> Option<String> {
    let base = name.split('.').next()?;
    let stem = ["bigg", "Bigg", "big", "Big", "display", "text"]
        .iter()
        .find_map(|suffix| base.strip_suffix(suffix))
        .unwrap_or(base);
    Some(
        match stem {
            "parenleft" => "(",
            "parenright" => ")",
            "bracketleft" => "[",
            "bracketright" => "]",
            "braceleft" => "{",
            "braceright" => "}",
            "angbracketleft" => "⟨",
            "angbracketright" => "⟩",
            "floorleft" => "⌊",
            "floorright" => "⌋",
            "ceilingleft" => "⌈",
            "ceilingright" => "⌉",
            "vextendsingle" | "barex" => "∣",
            "vextenddouble" => "∥",
            "summation" => "∑",
            "product" => "∏",
            "integral" => "∫",
            "union" => "⋃",
            "intersection" => "⋂",
            "radical" => "√",
            "asteriskmath" => "∗",
            "circledot" => "⊙",
            "simequal" => "≃",
            "suppress" => "̷",
            "planckover2pi1" => "ℏ",
            _ => return None,
        }
        .into(),
    )
}

/// Reads a `/Differences` array: a code followed by glyph names for the
/// codes that follow. Each item takes one step.
fn differences(
    items: &[Object],
    steps: &mut Steps<'_>,
    text_left: &mut usize,
    bitmap: bool,
) -> Result<Vec<(u8, Option<String>)>> {
    let mut out = Vec::new();
    let mut code: Option<u32> = None;
    for item in items {
        if *text_left == 0 || !steps.step()? {
            break;
        }
        match item {
            Object::Int(value) => code = u32::try_from(*value).ok(),
            Object::Name(name) => {
                if let Some(current) = code {
                    if let Ok(byte) = u8::try_from(current) {
                        let text = if bitmap
                            && name.len() == 3
                            && byte.is_ascii_digit()
                            && name.strip_prefix('a').and_then(|s| s.parse::<u8>().ok())
                                == Some(byte)
                        {
                            Some(char::from(byte).into())
                        } else {
                            glyph_text(name).or_else(|| math_glyph(name))
                        };
                        let size = text.as_deref().unwrap_or(name).len();
                        if size > *text_left {
                            *text_left = 0;
                            break;
                        }
                        *text_left -= size;
                        out.push((byte, text));
                    }
                    code = Some(current.saturating_add(1));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn simple_widths(
    document: &mut Document<'_>,
    dict: &Dict,
    descriptor: &Dict,
    name: &str,
    bold: bool,
) -> Result<Widths> {
    let first = dict.get_i64("FirstChar").unwrap_or(0);
    let missing = descriptor.get_f64("MissingWidth").unwrap_or(0.0);
    if let Object::Array(items) = document.lookup(dict, "Widths")? {
        let mut widths = Vec::new();
        for item in items.iter().take(256) {
            widths.push(document.resolve(item)?.as_f64().unwrap_or(missing));
        }
        if !widths.is_empty() {
            return Ok(Widths::Simple {
                first: u32::try_from(first).unwrap_or(0),
                widths,
                missing,
            });
        }
    }
    let fixed = has_word(name, &["courier", "mono", "code", "consol", "menlo"]);
    Ok(if fixed {
        Widths::Fixed(0.6)
    } else if bold {
        Widths::Standard(StandardFont::BOLD)
    } else {
        Widths::Standard(StandardFont::REGULAR)
    })
}

/// Reads a `/W` array of `N = 1` width or a `/W2` array of `N = 3`
/// vertical metrics for each CID. A group is `c [v1 v2 ...]` with `N`
/// values for each CID from `c`, or `c_first c_last v` with the `N`
/// values `v` for each CID of the range (ISO 32000-1, 9.7.4.3).
fn cid_metrics(
    document: &mut Document<'_>,
    dict: &Dict,
    key: &str,
    size: usize,
) -> Result<Vec<(u32, [f64; 3])>> {
    let mut out: Vec<(u32, [f64; 3])> = Vec::new();
    let Object::Array(items) = document.lookup(dict, key)? else {
        return Ok(out);
    };
    let mut steps = document.font_steps(MAX_WIDTH_ENTRIES);
    let mut index = 0usize;
    'groups: while let Some(item) = items.get(index)
        && steps.step()?
    {
        let Some(start) = item.as_i64().and_then(|v| u32::try_from(v).ok()) else {
            break;
        };
        match items
            .get(index + 1)
            .map(|item| document.resolve(item))
            .transpose()?
        {
            Some(Object::Array(values)) => {
                for (offset, values) in values.chunks_exact(size).enumerate() {
                    if !steps.step()? {
                        break 'groups;
                    }
                    if let (Some(values), Ok(offset)) = (numbers(values), u32::try_from(offset)) {
                        out.push((start.saturating_add(offset), values));
                    }
                }
                index += 2;
            }
            Some(last) => {
                let (Some(last), Some(values)) = (
                    last.as_i64().and_then(|v| u32::try_from(v).ok()),
                    items.get(index + 2..index + 2 + size).and_then(numbers),
                ) else {
                    break;
                };
                let mut code = start;
                while code <= last {
                    if !steps.step()? {
                        break 'groups;
                    }
                    out.push((code, values));
                    code = match code.checked_add(1) {
                        Some(next) => next,
                        None => break,
                    };
                }
                index += 2 + size;
            }
            None => break,
        }
    }
    document.spend_font_steps(&steps);
    weavon_ast::SortCold::sort_cold_by_key(out.as_mut_slice(), |&(k, _)| k);
    out.dedup_by(|later, earlier| {
        if later.0 == earlier.0 {
            earlier.1 = later.1;
            true
        } else {
            false
        }
    });
    Ok(out)
}

/// The numbers of at most three objects.
fn numbers(items: &[Object]) -> Option<[f64; 3]> {
    let mut out = [0.0; 3];
    for (value, item) in out.iter_mut().zip(items) {
        *value = item.as_f64()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(data: &[u8]) -> CMap {
        parse_cmap(
            data,
            &mut Steps::new(MAX_CMAP_ENTRIES, None),
            MAX_CMAP_TEXT_PER_CMAP,
        )
        .unwrap()
    }

    #[test]
    fn parses_bfchar_and_both_bfrange_forms() {
        let cmap = parse(
            b"1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
              2 beginbfchar <0001> <03B1> <0002> <D83DDE00> endbfchar\n\
              2 beginbfrange <0010> <0012> <0041> <0020> <0021> [<00E9> <00660069>] endbfrange",
        );
        assert_eq!(cmap.codespaces.len(), 1);
        assert_eq!(cmap.get(1), Some("α"));
        assert_eq!(cmap.get(2), Some("😀"));
        assert_eq!(cmap.get(0x12), Some("C"));
        assert_eq!(cmap.get(0x20), Some("é"));
        assert_eq!(cmap.get(0x21), Some("fi"));
        assert!(!cmap.truncated);
    }

    #[test]
    fn completed_sections_apply_in_source_order() {
        let cmap = parse(
            b"/WMode 1 def begincodespacerange <00> <FF> <0000> <FFFF> endcodespacerange
            beginbfchar <01> <0058> <0102> <0059> endbfchar
            beginbfrange <01> <03> <0041> <02> <03> <0044> endbfrange
            beginbfchar <02> <005A> <04> /A endbfchar
            beginbfchar <03> <0046> (",
        );
        assert!(cmap.vertical);
        assert_eq!(cmap.decode_bytes(&[1, 2, 3]).as_deref(), Some("AZE"));
        assert_eq!(cmap.get(4), None);
        assert_eq!(cmap.text, 8);
        assert!(!cmap.truncated);
    }

    #[test]
    fn odd_destinations_and_short_arrays_keep_their_charges() {
        let data = b"beginbfchar <01> <41> <02> <D800> <03> <> endbfchar
            beginbfrange <04> <05> <0041FF> <06> <08> [<D83DDE00> <41>]
            <09> <0A> <41> <0B> <0C> <FFFF> <11> <0012> <> <20> <10> <> <30> endbfrange";
        let mut steps = Steps::new(15, None);
        let cmap = parse_cmap(data, &mut steps, 100).unwrap();
        assert_eq!(steps.done(), 15);
        assert!(!cmap.truncated);
        assert_eq!(
            cmap.decode_bytes(&[1, 2, 3, 4, 5, 6, 7]).as_deref(),
            Some("\u{4100}�A\u{ff00}B\u{ff00}😀\u{4100}")
        );
        assert_eq!(cmap.get(8), None);
        assert_eq!(
            cmap.decode_bytes(&[9, 10, 11, 12]).as_deref(),
            Some("AB\u{ffff}\0")
        );
        assert_eq!(cmap.get(17), None);
    }

    #[test]
    fn limits_huge_ranges() {
        let cmap = parse(
            b"3 beginbfrange <00000000> <FFFFFFFF> <0041> <0000> <FFFF> <0041> <0000> <FFFF> <0041> endbfrange",
        );
        assert!(cmap.map.len() <= MAX_CMAP_ENTRIES);
    }

    #[test]
    fn repeated_ranges_count_each_code() {
        // 200 copies of the same full range: each copy has 65,535 codes,
        // but the map never grows. The step count stops the work after
        // 65,536 codes in total.
        let mut data = b"200 beginbfrange ".to_vec();
        for _ in 0..200 {
            data.extend_from_slice(b"<0000> <FFFE> <0041> ");
        }
        data.extend_from_slice(b"endbfrange");
        let mut steps = Steps::new(MAX_CMAP_ENTRIES, None);
        let start = std::time::Instant::now();
        let cmap = parse_cmap(&data, &mut steps, MAX_CMAP_TEXT_PER_CMAP).unwrap();
        assert_eq!(steps.done(), MAX_CMAP_ENTRIES);
        assert_eq!(cmap.map.len(), 65_535);
        assert!(cmap.truncated);
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(start.elapsed() < std::time::Duration::from_secs(2));
        }
    }

    #[test]
    fn an_empty_destination_is_not_an_array() {
        let cmap =
            parse(b"2 beginbfrange <0010> <0011> <> <0020> <0021> [<0041> <0042>] endbfrange");
        assert_eq!(cmap.get(0x10), Some(""));
        assert_eq!(cmap.get(0x20), Some("A"));
        assert_eq!(cmap.get(0x21), Some("B"));
    }

    #[test]
    fn array_operands_count_to_the_operand_limit() {
        let arrays: String = (0..4)
            .map(|high| {
                let items = "<41>".repeat(MAX_CMAP_ENTRIES);
                format!("<{high:02X}0000> <{high:02X}FFFF> [{items}]")
            })
            .collect();
        let data = format!("4 beginbfrange {arrays} endbfrange");
        let max_operands = 3 * MAX_CMAP_ENTRIES;
        let mut steps = Steps::new(2 * max_operands, None);
        let cmap = parse_cmap(data.as_bytes(), &mut steps, MAX_CMAP_TEXT_PER_CMAP).unwrap();
        assert_eq!(cmap.get(0), Some("\u{4100}"));
        assert!(cmap.map.len() <= max_operands, "{}", cmap.map.len());
        assert!(cmap.truncated);
    }

    #[test]
    fn decoded_text_stops_at_the_text_limit() {
        let data = format!("1 beginbfchar <31> <{}> endbfchar", "0031".repeat(32));
        let cmap = parse(data.as_bytes());
        assert_eq!(cmap.decode_bytes(b"11").map(|text| text.len()), Some(64));
        assert!(!cmap.truncated);
        assert_eq!(
            cmap.decode_bytes(&b"1".repeat(MAX_CMAP_TEXT_PER_CMAP / 16)),
            None
        );

        let over = format!(
            "2 beginbfchar <31> <{0}> <32> <{0}> endbfchar",
            "0031".repeat(32)
        );
        let mut steps = Steps::new(MAX_CMAP_ENTRIES, None);
        let cut = parse_cmap(over.as_bytes(), &mut steps, 32).unwrap();
        assert_eq!(cut.get(0x31).map(str::len), Some(32));
        assert_eq!(cut.get(0x32), None);
        assert!(cut.truncated);
    }

    #[test]
    fn differences_follow_codes() {
        let items = vec![
            Object::Int(65),
            Object::Name("emdash".into()),
            Object::Name("fi".into()),
            Object::Int(1),
            Object::Name("alpha".into()),
        ];
        let mut steps = Steps::new(MAX_WIDTH_ENTRIES, None);
        let table = differences(&items, &mut steps, &mut 64, false).unwrap();
        assert_eq!(
            table,
            vec![
                (65, Some("—".to_owned())),
                (66, Some("fi".to_owned())),
                (1, Some("α".to_owned()))
            ]
        );
        let cut = differences(&items, &mut steps, &mut 5, false).unwrap();
        assert_eq!(cut, table[..2]);
    }

    #[test]
    fn bitmap_digit_names_must_match_their_slot() {
        let items = [
            Object::Int(49),
            Object::Name("a49".into()),
            Object::Name("a49".into()),
            Object::Name("planckover2pi1".into()),
            Object::Name("suppress".into()),
        ];
        let mut steps = Steps::new(MAX_WIDTH_ENTRIES, None);
        let table = differences(&items, &mut steps, &mut 64, true).unwrap();
        assert_eq!(
            table,
            [
                (49, Some("1".into())),
                (50, None),
                (51, Some("ℏ".into())),
                (52, Some("\u{337}".into()))
            ]
        );
        let other = differences(&items, &mut steps, &mut 64, false).unwrap();
        assert_eq!(other[0], (49, None));
    }

    #[test]
    fn code_spaces_that_overlap_keep_the_code_lengths() {
        let cmap = parse(
            b"4 begincodespacerange <8140> <9FFC> <00> <40> <30> <80> <9000> <A0FF> endcodespacerange",
        );
        let font = Font {
            composite: true,
            codespaces: cmap.codespaces,
            ..Font::fallback()
        };
        let codes = [
            (&b"\x00\x41"[..], (0x00, 1)),
            (b"\x80\x41", (0x80, 1)),
            (b"\x81\x40", (0x8140, 2)),
            (b"\xA0\xFF", (0xA0FF, 2)),
            (b"\xA1\x00", (0xA100, 2)),
        ];
        for (bytes, code) in codes {
            assert_eq!(font.next_code(bytes), code);
        }
    }

    #[test]
    fn proportional_unicode_font_is_not_detected_as_monospace() {
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [] /Count 0 >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+ArialUnicodeMS >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+FiraCode-Regular >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Cousine-Regular >>",
        ];
        let mut offs = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offs.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for off in offs {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        let ctx = weavon_core::Context::pure();
        let mut doc = Document::open(&pdf, &ctx, &weavon_core::Password::default()).unwrap();
        let unicode_dict = doc
            .resolve(&Object::Ref(3, 0))
            .unwrap()
            .as_dict()
            .unwrap()
            .clone();
        let firacode_dict = doc
            .resolve(&Object::Ref(4, 0))
            .unwrap()
            .as_dict()
            .unwrap()
            .clone();
        let cousine_dict = doc
            .resolve(&Object::Ref(5, 0))
            .unwrap()
            .as_dict()
            .unwrap()
            .clone();
        assert!(!Font::load(&mut doc, &unicode_dict).unwrap().monospace);
        assert!(Font::load(&mut doc, &firacode_dict).unwrap().monospace);
        assert!(Font::load(&mut doc, &cousine_dict).unwrap().monospace);
    }
}
