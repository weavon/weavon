//! The codes, the text and the widths of the glyphs of a font (ISO
//! 32000-1, 9.2 to 9.10).

use std::ops::Range;

use crate::cmap::CMap;
use crate::encoding::{BaseEncoding, glyph_text};
use crate::error::{Result, skip_damage};
use crate::object::{Dict, Name, Object};
use crate::overlay::Overlay;

/// A font of the standard 14 fonts that a viewer has without a font file
/// (ISO 32000-1, 9.6.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StandardFont {
    /// Helvetica.
    Helvetica,
    /// Helvetica-Bold.
    HelveticaBold,
    /// Times-Roman.
    TimesRoman,
    /// Times-Bold.
    TimesBold,
    /// Courier.
    Courier,
    /// Courier-Bold.
    CourierBold,
}

impl StandardFont {
    pub(crate) fn base_name(self) -> &'static str {
        match self {
            StandardFont::Helvetica => "Helvetica",
            StandardFont::HelveticaBold => "Helvetica-Bold",
            StandardFont::TimesRoman => "Times-Roman",
            StandardFont::TimesBold => "Times-Bold",
            StandardFont::Courier => "Courier",
            StandardFont::CourierBold => "Courier-Bold",
        }
    }

    /// Returns the font dictionary with `WinAnsiEncoding`.
    pub(crate) fn dict(self) -> Dict {
        let mut dict = Dict::new();
        dict.insert("Type", Object::Name(Name::from("Font")));
        dict.insert("Subtype", Object::Name(Name::from("Type1")));
        dict.insert("BaseFont", Object::Name(Name::from(self.base_name())));
        dict.insert("Encoding", Object::Name(Name::from("WinAnsiEncoding")));
        dict
    }

    fn metrics(self) -> Metrics {
        match self {
            StandardFont::Helvetica => Metrics::Helvetica,
            StandardFont::HelveticaBold => Metrics::HelveticaBold,
            StandardFont::TimesRoman | StandardFont::TimesBold => Metrics::Helvetica,
            StandardFont::Courier | StandardFont::CourierBold => Metrics::Mono,
        }
    }
}

/// One glyph of a string.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Glyph {
    /// The place of the code in the string.
    pub(crate) bytes: Range<usize>,
    pub(crate) text: String,
    /// The horizontal displacement in 1/1000 of a text space unit.
    pub(crate) width: f64,
    /// A one-byte code 32, which takes the word spacing (ISO 32000-1,
    /// 9.3.3).
    pub(crate) space: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Metrics {
    /// Also the widths of a font whose own widths the crate does not have,
    /// such as Times.
    Helvetica,
    HelveticaBold,
    Mono,
}

#[derive(Debug, Clone, PartialEq)]
enum Widths {
    Simple {
        first: u32,
        widths: Vec<f64>,
        missing: f64,
    },
    Standard(Metrics),
    Cid {
        ranges: Vec<(u32, u32, f64)>,
        default: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum Codes {
    /// One byte for each code, and the text of each code.
    Simple(Box<[Option<char>; 256]>),
    /// The codespace of a CMap, or two bytes for each code.
    Composite(Option<CMap>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Font {
    codes: Codes,
    to_unicode: Option<CMap>,
    widths: Widths,
    /// The ascent and the descent in 1/1000 of a text space unit.
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
}

const ASCENT: f64 = 800.0;
const DESCENT: f64 = -200.0;

impl Font {
    pub(crate) fn standard(font: StandardFont) -> Font {
        Font::simple(BaseEncoding::WinAnsi, Widths::Standard(font.metrics()))
    }

    fn simple(encoding: BaseEncoding, widths: Widths) -> Font {
        let mut table = Box::new([None; 256]);
        for (code, slot) in table.iter_mut().enumerate() {
            *slot = encoding.decode(code as u8);
        }
        Font {
            codes: Codes::Simple(table),
            to_unicode: None,
            widths,
            ascent: ASCENT,
            descent: DESCENT,
        }
    }

    /// Splits `bytes` into glyphs.
    pub(crate) fn glyphs(&self, bytes: &[u8]) -> Vec<Glyph> {
        let mut glyphs = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let len = match &self.codes {
                Codes::Simple(_) => 1,
                Codes::Composite(cmap) => cmap
                    .as_ref()
                    .and_then(|cmap| cmap.code_len(&bytes[at..]))
                    .unwrap_or(2)
                    .min(bytes.len() - at),
            };
            let range = at..at + len;
            let code = bytes[range.clone()]
                .iter()
                .fold(0u32, |sum, &byte| sum << 8 | u32::from(byte));
            glyphs.push(Glyph {
                text: self.text(code),
                width: self.width(code),
                space: len == 1 && code == 32,
                bytes: range,
            });
            at += len;
        }
        glyphs
    }

    fn text(&self, code: u32) -> String {
        if let Some(text) = self.to_unicode.as_ref().and_then(|cmap| cmap.text(code)) {
            return text;
        }
        let found = match &self.codes {
            Codes::Simple(table) => table.get(code as usize).copied().flatten(),
            Codes::Composite(_) => None,
        };
        found.unwrap_or(char::REPLACEMENT_CHARACTER).to_string()
    }

    pub(crate) fn width(&self, code: u32) -> f64 {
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
            Widths::Standard(metrics) => standard_width(*metrics, code),
            Widths::Cid { ranges, default } => ranges
                .iter()
                .find(|(low, high, _)| (*low..=*high).contains(&code))
                .map_or(*default, |range| range.2),
        }
    }

    /// Returns the bytes of `text` in a simple font, with `?` for a
    /// character that the encoding does not have.
    pub(crate) fn encode(&self, text: &str) -> Vec<u8> {
        let Codes::Simple(table) = &self.codes else {
            return text.bytes().filter(u8::is_ascii).collect();
        };
        text.chars()
            .map(|c| {
                let found = table.iter().position(|&slot| slot == Some(c));
                found.map_or(b'?', |code| code as u8)
            })
            .collect()
    }

    /// Returns the width of `bytes` in 1/1000 of a text space unit.
    pub(crate) fn text_width(&self, bytes: &[u8]) -> f64 {
        self.glyphs(bytes).iter().map(|glyph| glyph.width).sum()
    }

    /// Reads the font dictionary `dict`. A part of the font that cannot be
    /// read takes a default.
    pub(crate) fn load(overlay: &Overlay<'_, '_>, dict: &Dict) -> Result<Font> {
        let to_unicode = match overlay.stream(dict.get(b"ToUnicode"))? {
            Some((_, stream)) => match skip_damage(overlay.decode(&stream))? {
                Some(data) => skip_damage(CMap::parse(&data, overlay.limits()))?,
                None => None,
            },
            None => None,
        };
        let mut font = if dict.has_name(b"Subtype", b"Type0") {
            composite(overlay, dict)?
        } else {
            simple(overlay, dict)?
        };
        font.to_unicode = to_unicode;
        Ok(font)
    }
}

fn simple(overlay: &Overlay<'_, '_>, dict: &Dict) -> Result<Font> {
    let encoding = overlay.object(dict.get(b"Encoding"))?;
    let (base, differences) = match &encoding {
        Some(Object::Name(name)) => (BaseEncoding::from_name(name.as_bytes()), None),
        Some(Object::Dict(encoding)) => (
            encoding
                .get_name(b"BaseEncoding")
                .and_then(|name| BaseEncoding::from_name(name.as_bytes())),
            overlay.array(encoding.get(b"Differences"))?,
        ),
        _ => (None, None),
    };
    let descriptor = overlay.dict(dict.get(b"FontDescriptor"))?;
    let widths = simple_widths(overlay, dict, descriptor.as_ref())?;
    let mut font = Font::simple(base.unwrap_or(BaseEncoding::Standard), widths);
    if let (Codes::Simple(table), Some(differences)) = (&mut font.codes, differences) {
        let mut code = 0usize;
        for item in differences {
            match item {
                Object::Int(start) => code = usize::try_from(start).unwrap_or(256),
                Object::Name(name) => {
                    if let Some(slot) = table.get_mut(code) {
                        let text = std::str::from_utf8(name.as_bytes())
                            .ok()
                            .and_then(glyph_text);
                        *slot = text.and_then(|text| single_char(&text));
                    }
                    code += 1;
                }
                _ => {}
            }
        }
    }
    set_extent(&mut font, descriptor.as_ref());
    Ok(font)
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

fn simple_widths(
    overlay: &Overlay<'_, '_>,
    dict: &Dict,
    descriptor: Option<&Dict>,
) -> Result<Widths> {
    let missing = descriptor
        .and_then(|descriptor| descriptor.get(b"MissingWidth"))
        .and_then(Object::as_number)
        .unwrap_or(0.0);
    let scale = match overlay.array(dict.get(b"FontMatrix"))? {
        Some(matrix) if dict.has_name(b"Subtype", b"Type3") => matrix
            .first()
            .and_then(Object::as_number)
            .filter(|value| value.is_finite())
            .map_or(1.0, |value| value * 1000.0),
        _ => 1.0,
    };
    if let Some(widths) = overlay.array(dict.get(b"Widths"))? {
        let first = dict
            .get_int(b"FirstChar")
            .and_then(|first| u32::try_from(first).ok())
            .unwrap_or(0);
        let mut values = Vec::with_capacity(widths.len());
        for width in &widths {
            let value = overlay
                .object(Some(width))?
                .as_ref()
                .and_then(Object::as_number);
            values.push(value.filter(|value| value.is_finite()).unwrap_or(missing) * scale);
        }
        return Ok(Widths::Simple {
            first,
            widths: values,
            missing: missing * scale,
        });
    }
    let base = dict
        .get_name(b"BaseFont")
        .map(|name| name.as_bytes().to_ascii_lowercase())
        .unwrap_or_default();
    let base = match base.iter().position(|&byte| byte == b'+') {
        Some(plus) => base[plus + 1..].to_vec(),
        None => base,
    };
    let has = |part: &[u8]| base.windows(part.len()).any(|window| window == part);
    Ok(Widths::Standard(if has(b"courier") || has(b"mono") {
        Metrics::Mono
    } else if (has(b"helvetica") || has(b"arial")) && has(b"bold") {
        Metrics::HelveticaBold
    } else {
        Metrics::Helvetica
    }))
}

fn composite(overlay: &Overlay<'_, '_>, dict: &Dict) -> Result<Font> {
    let encoding = match overlay.stream(dict.get(b"Encoding"))? {
        Some((_, stream)) => match skip_damage(overlay.decode(&stream))? {
            Some(data) => {
                skip_damage(CMap::parse(&data, overlay.limits()))?.filter(CMap::has_codespaces)
            }
            None => None,
        },
        None => None,
    };
    let descendant = match overlay.array(dict.get(b"DescendantFonts"))? {
        Some(fonts) => overlay.dict(fonts.first())?,
        None => None,
    }
    .unwrap_or_default();
    let default = descendant
        .get(b"DW")
        .and_then(Object::as_number)
        .unwrap_or(1000.0);
    let mut ranges = Vec::new();
    if let Some(items) = overlay.array(descendant.get(b"W"))? {
        let mut at = 0;
        while at < items.len() {
            let Some(first) = items[at]
                .as_int()
                .and_then(|first| u32::try_from(first).ok())
            else {
                break;
            };
            match (overlay.object(items.get(at + 1))?, items.get(at + 2)) {
                (Some(Object::Array(each)), _) => {
                    for (step, width) in each.iter().enumerate() {
                        let code = first.saturating_add(step as u32);
                        if let Some(width) = width.as_number() {
                            ranges.push((code, code, width));
                        }
                    }
                    at += 2;
                }
                (Some(Object::Int(last)), Some(width)) => {
                    if let (Ok(last), Some(width)) = (u32::try_from(last), width.as_number()) {
                        ranges.push((first, last, width));
                    }
                    at += 3;
                }
                _ => break,
            }
        }
    }
    let descriptor = overlay.dict(descendant.get(b"FontDescriptor"))?;
    let mut font = Font {
        codes: Codes::Composite(encoding),
        to_unicode: None,
        widths: Widths::Cid { ranges, default },
        ascent: ASCENT,
        descent: DESCENT,
    };
    set_extent(&mut font, descriptor.as_ref());
    Ok(font)
}

fn set_extent(font: &mut Font, descriptor: Option<&Dict>) {
    let value = |key: &[u8]| {
        descriptor
            .and_then(|descriptor| descriptor.get(key))
            .and_then(Object::as_number)
            .filter(|value| value.is_finite())
    };
    font.ascent = value(b"Ascent").map_or(ASCENT, |ascent| ascent.max(ASCENT));
    font.descent = value(b"Descent").map_or(DESCENT, |descent| descent.min(DESCENT));
}

/// Helvetica widths for the bytes 32 to 126, from the writer of
/// `weavon-pdf`.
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

fn standard_width(metrics: Metrics, code: u32) -> f64 {
    let bold = match metrics {
        Metrics::Mono => return 600.0,
        Metrics::Helvetica => false,
        Metrics::HelveticaBold => true,
    };
    let Ok(byte) = u8::try_from(code) else {
        return 556.0;
    };
    f64::from(helvetica_width(byte, bold))
}

fn helvetica_width(byte: u8, bold: bool) -> u16 {
    let table = if bold { &HELVETICA_BOLD } else { &HELVETICA };
    let pick = |regular: u16, heavy: u16| if bold { heavy } else { regular };
    match byte {
        32..=126 => table[usize::from(byte - 32)],
        0xEC..=0xEF => 278,
        0xC0..=0xFF if LATIN1_BASE[usize::from(byte - 0xC0)] != b'*' => {
            table[usize::from(LATIN1_BASE[usize::from(byte - 0xC0)] - 32)]
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standard_font_measures_and_encodes_win_ansi_text() {
        let font = Font::standard(StandardFont::Helvetica);
        let bytes = font.encode("Hi \u{201C}\u{4E00}");
        assert_eq!(bytes, b"Hi \x93?");
        assert_eq!(font.text_width(b"Hi"), 722.0 + 222.0);
        let glyphs = font.glyphs(b"a b");
        assert!(glyphs[1].space);
        assert_eq!(glyphs[2].text, "b");
        assert_eq!(
            Font::standard(StandardFont::Courier).text_width(b"abc"),
            1800.0
        );
    }
}
