//! Reads the fonts of a content stream. A font gives the map from character
//! codes to Unicode text (ISO 32000-1, clause 9.10) and the glyph widths
//! (clauses 9.6.2 and 9.7.4.3).

use std::collections::HashMap;
use weavon_ast::SortCold as _;

use crate::shield::{Sink, Site};

use super::Document;
use super::lex::{Dict, Lexer, Object, Token};

/// The most map entries that one font may hold.
pub(super) const MAX_FONT_ENTRIES: usize = 1 << 16;

/// The most map entries that all the fonts of one document may hold.
pub(super) const MAX_DOCUMENT_ENTRIES: usize = 1 << 18;

const MAX_FONT_TEXT: usize = 1 << 20;

const MAX_DOCUMENT_TEXT: usize = 4 << 20;

const MAX_DOCUMENT_WIDTHS: usize = 1 << 22;

/// The most bytes that map entries may add to the shown text past
/// [`FREE_ENTRY_TEXT`] bytes for each code.
const MAX_EXCESS_TEXT: usize = 16 << 20;

const FREE_ENTRY_TEXT: usize = 4;

/// The fewest codes without text that give a note.
const MIN_UNMAPPED: usize = 8;

#[derive(Debug, Clone, Default)]
pub(super) struct Font {
    pub(super) wide: bool,
    map: HashMap<u32, String>,
    unicode_codes: bool,
    pub(super) readable: bool,
    /// Glyph widths in thousandths of an em, as sorted ranges of codes.
    widths: Vec<(u32, u32, f64)>,
    default_width: Option<f64>,
}

impl Font {
    pub(super) fn plain() -> Font {
        Font {
            readable: true,
            ..Font::default()
        }
    }

    fn codes<'b>(&self, bytes: &'b [u8]) -> impl Iterator<Item = u32> + 'b {
        let width = if self.wide { 2 } else { 1 };
        bytes.chunks(width).map(|unit| {
            unit.iter()
                .fold(0u32, |code, &byte| code << 8 | u32::from(byte))
        })
    }

    pub(super) fn decode(&self, bytes: &[u8], entries: &mut Entries) -> (String, Option<f64>) {
        let mut advance = Some(0.0);
        let mut out = String::new();
        for code in self.codes(bytes) {
            match self.map.get(&code) {
                Some(text) => {
                    if entries.unmapped_score < MIN_UNMAPPED && !text.trim().is_empty() {
                        entries.unmapped_score /= 2;
                    }
                    let excess = entries.excess_text + text.len().saturating_sub(FREE_ENTRY_TEXT);
                    if excess > MAX_EXCESS_TEXT {
                        entries.full = true;
                    } else {
                        entries.excess_text = excess;
                        out.push_str(text);
                    }
                }
                None if self.wide && self.unicode_codes => out.extend(char::from_u32(code)),
                None if self.wide => {
                    entries.unmapped(code);
                }
                None => out.push(crate::shield::windows_1252(u8::try_from(code).unwrap_or(0))),
            }
            let Some(total) = advance else { continue };
            let index = self.widths.partition_point(|&(_, high, _)| high < code);
            let width = self
                .widths
                .get(index)
                .filter(|&&(low, _, _)| low <= code)
                .map(|&(_, _, width)| width)
                .or(self.default_width);
            advance = width.map(|w| total + w / 1000.0);
        }
        (out, advance)
    }
}

/// What the fonts of a document used of their limits. The first font that
/// passes a limit gets a note that the scan is incomplete.
#[derive(Default)]
pub(super) struct Entries {
    used: usize,
    text: usize,
    widths: usize,
    excess_text: usize,
    full: bool,
    capped: bool,
    /// Rises with each code without text. A code with text halves a value below
    /// [`MIN_UNMAPPED`], so a symbol here and there does not add up.
    unmapped_score: usize,
    /// The last three codes without text, the newest first and without repeats.
    last_unmapped: [Option<u32>; 3],
    unread: bool,
}

impl Entries {
    /// One code or two codes in turn, many times, are a leader line and not a
    /// text.
    fn unmapped(&mut self, code: u32) {
        let code = Some(code);
        let [first, second, third] = self.last_unmapped;
        if code == first {
            return;
        }
        self.unmapped_score += usize::from(code != second || first != third);
        self.last_unmapped = [code, first, second];
    }

    pub(super) fn report(&mut self, sink: &mut Sink<'_>, site: &Site) {
        if self.full && !self.capped {
            self.capped = true;
            sink.note(site, super::Message::FontLimit);
        }
        if self.unmapped_score >= MIN_UNMAPPED && !self.unread {
            self.unread = true;
            sink.note(site, super::Message::UnmappedText);
        }
    }
}

struct Room {
    entries: usize,
    text: usize,
}

impl Room {
    fn take(&mut self, bytes: usize) -> bool {
        let left = self.text.checked_sub(bytes);
        self.text = left.unwrap_or(self.text);
        left.is_some()
    }

    /// Adds the text of one code. A code without text costs one byte too, so
    /// the room bounds the work. Returns `false` when no room is left.
    fn insert(&mut self, map: &mut HashMap<u32, String>, code: u32, text: Option<String>) -> bool {
        if !self.take(text.as_ref().map_or(0, String::len).max(1)) {
            return false;
        }
        if let Some(text) = text {
            if map.len() >= self.entries && !map.contains_key(&code) {
                return false;
            }
            map.insert(code, text);
        }
        true
    }
}

pub(super) fn load(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    site: &Site,
    dict: &Dict,
    entries: &mut Entries,
) -> Font {
    let subtype = document.name(dict, "Subtype");
    let composite = subtype == Some("Type0");
    let encoding = document.value(dict, "Encoding");
    let unicode_codes = composite
        && encoding
            .and_then(Object::name)
            .is_some_and(|name| name.contains("UCS2") || name.contains("UTF16"));
    let mut font = Font {
        wide: composite,
        map: HashMap::new(),
        unicode_codes,
        readable: true,
        widths: Vec::new(),
        default_width: None,
    };
    let text = MAX_FONT_TEXT.min(MAX_DOCUMENT_TEXT - entries.text);
    let mut room = Room {
        entries: MAX_FONT_ENTRIES.min(MAX_DOCUMENT_ENTRIES - entries.used),
        text,
    };
    if let Some(Object::Dict(encoding)) = encoding {
        entries.full |= !differences(document, encoding, &mut font.map, &mut room);
    }
    let most = MAX_FONT_ENTRIES.min(MAX_DOCUMENT_WIDTHS - entries.widths);
    entries.full |= !widths(document, dict, composite, &mut font, most);
    entries.widths += font.widths.len();
    if let Some(stream @ Object::Stream(..)) = document.value(dict, "ToUnicode")
        && let Some(data) = document.stream_data(sink, stream, site)
    {
        entries.full |= !cmap(&data, &mut font.map, &mut room);
    }
    font.readable = !composite || unicode_codes || !font.map.is_empty();
    entries.used += font.map.len();
    entries.text += text - room.text;
    entries.report(sink, site);
    font
}

/// Reads at most `most` glyph widths. Returns `false` when the font has more.
fn widths(
    document: &Document<'_>,
    dict: &Dict,
    composite: bool,
    font: &mut Font,
    most: usize,
) -> bool {
    let mut complete = true;
    let mut push = |font: &mut Font, low: u32, high: u32, width: f64| {
        if font.widths.len() >= most {
            complete = false;
        } else if low <= high {
            font.widths.push((low, high, width));
        }
        complete
    };
    let number = |object: &Object| document.resolve(object).number();
    if composite {
        let Some(descendant) = document
            .array(dict, "DescendantFonts")
            .first()
            .and_then(|font| document.resolve(font).dict())
        else {
            return true;
        };
        font.default_width = Some(document.number(descendant, "DW").unwrap_or(1000.0));
        let items = document.array(descendant, "W");
        let mut index = 0;
        while let Some(first) = items.get(index).and_then(number).and_then(code) {
            match items.get(index + 1).map(|item| document.resolve(item)) {
                Some(Object::Array(list)) => {
                    for (offset, width) in list.iter().filter_map(number).enumerate() {
                        let code = first.saturating_add(u32::try_from(offset).unwrap_or(u32::MAX));
                        if !push(font, code, code, width) {
                            break;
                        }
                    }
                    index += 2;
                }
                Some(Object::Number(last)) => {
                    if let (Some(last), Some(width)) =
                        (code(*last), items.get(index + 2).and_then(number))
                    {
                        push(font, first, last, width);
                    }
                    index += 3;
                }
                _ => break,
            }
        }
    } else {
        let first = document
            .number(dict, "FirstChar")
            .and_then(code)
            .unwrap_or(0);
        let list = document.array(dict, "Widths");
        let codes = first..=u32::from(u8::MAX);
        for (code, width) in codes.zip(list.iter().filter_map(number)) {
            push(font, code, code, width);
        }
        font.default_width = document
            .dict(dict, "FontDescriptor")
            .and_then(|descriptor| document.number(descriptor, "MissingWidth"))
            .filter(|_| !font.widths.is_empty());
    }
    font.widths.sort_cold_by_key(|&(low, _, _)| low);
    complete
}

fn code(value: f64) -> Option<u32> {
    super::lex::whole(value).and_then(|value| u32::try_from(value).ok())
}

/// Reads the glyph names of an encoding into `map`. Returns `false` when the
/// encoding holds more than the room permits.
fn differences(
    document: &Document<'_>,
    encoding: &Dict,
    map: &mut HashMap<u32, String>,
    room: &mut Room,
) -> bool {
    let items = document.array(encoding, "Differences");
    let mut next = 0u32;
    for item in items.iter().take(MAX_FONT_ENTRIES) {
        match item {
            Object::Number(value) => next = code(*value).unwrap_or(0),
            Object::Name(name) => {
                if !room.take(name.len()) || !room.insert(map, next, glyph(name)) {
                    return false;
                }
                next = next.saturating_add(1);
            }
            _ => {}
        }
    }
    items.len() <= MAX_FONT_ENTRIES
}

/// Maps a glyph name to its text by the rules of the Adobe Glyph List
/// specification. A name such as `uni00490067` holds one UTF-16 code unit in
/// each group of four hexadecimal digits.
pub(super) fn glyph(name: &str) -> Option<String> {
    let base = name.split('.').next().unwrap_or(name);
    if base.is_empty() {
        return None;
    }
    let mut out = String::new();
    for component in base.split('_') {
        out.push_str(&component_text(component)?);
    }
    Some(out)
}

fn component_text(name: &str) -> Option<String> {
    if let Some(hex) = name.strip_prefix("uni")
        && !hex.is_empty()
        && hex.len() % 4 == 0
        && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        let (bytes, _) = super::filter::ascii_hex(hex.as_bytes(), hex.len());
        return Some(utf16(&bytes));
    }
    if let Some(hex) = name.strip_prefix('u')
        && (4..=6).contains(&hex.len())
        && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .map(String::from);
    }
    let mut chars = name.chars();
    if let (Some(single), None) = (chars.next(), chars.next()) {
        return Some(single.to_string());
    }
    let text = weavon_ast::match_name! { name,
        "space" => " ",
        "zero" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        "period" => ".",
        "comma" => ",",
        "colon" => ":",
        "semicolon" => ";",
        "hyphen" | "minus" => "-",
        "exclam" => "!",
        "question" => "?",
        "quotedbl" => "\"",
        "quotesingle" | "quoteright" => "'",
        "quoteleft" => "\u{2018}",
        "parenleft" => "(",
        "parenright" => ")",
        "slash" => "/",
        "at" => "@",
        "underscore" => "_",
        "endash" => "\u{2013}",
        "emdash" => "\u{2014}",
        "bullet" => "\u{2022}",
        "fi" => "fi",
        "fl" => "fl",
        _ => return None,
    };
    Some(text.to_owned())
}

/// Reads a `ToUnicode` CMap into `map`. Returns `false` when the CMap holds
/// more than the room permits.
fn cmap(data: &[u8], map: &mut HashMap<u32, String>, room: &mut Room) -> bool {
    let mut lexer = Lexer::new(data, 0, 8);
    lexer.items_left = MAX_FONT_ENTRIES * 3;
    let mut section = "";
    let mut values: Vec<Object> = Vec::new();
    let mut complete = true;
    while let Some(token) = lexer.token() {
        match token {
            Token::Keyword(word @ ("beginbfchar" | "beginbfrange")) => {
                section = if word == "beginbfchar" {
                    "char"
                } else {
                    "range"
                };
                values.clear();
            }
            Token::Keyword("endbfchar" | "endbfrange") => {
                complete &= apply_cmap(section, &values, map, room);
                section = "";
                values.clear();
            }
            Token::Object(object) if !section.is_empty() => {
                if values.len() < MAX_FONT_ENTRIES * 3 {
                    values.push(object);
                } else {
                    complete = false;
                }
            }
            _ => {}
        }
    }
    complete && !lexer.full
}

pub(super) fn utf16(bytes: &[u8]) -> String {
    let units = bytes.chunks(2).map(|pair| {
        pair.iter()
            .fold(0u16, |unit, &byte| unit << 8 | u16::from(byte))
    });
    char::decode_utf16(units)
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Returns the text of `target` with its last character moved `offset` code
/// points up, so the step carries past `0x??FF`.
fn step(target: &str, offset: u32) -> Option<String> {
    let last = target.chars().next_back()?;
    let moved = char::from_u32(u32::from(last).checked_add(offset)?)?;
    let mut text = target.strip_suffix(last)?.to_owned();
    text.push(moved);
    Some(text)
}

fn apply_cmap(
    section: &str,
    values: &[Object],
    map: &mut HashMap<u32, String>,
    room: &mut Room,
) -> bool {
    let code = |object: &Object| match object {
        Object::String(bytes) => Some(
            bytes
                .iter()
                .fold(0u32, |code, &byte| code << 8 | u32::from(byte)),
        ),
        _ => None,
    };
    if section == "char" {
        for pair in values.chunks(2) {
            if let [source, Object::String(target)] = pair
                && let Some(source) = code(source)
                && !room.insert(map, source, Some(utf16(target)))
            {
                return false;
            }
        }
        return true;
    }
    for triple in values.chunks(3) {
        let [low, high, target] = triple else {
            continue;
        };
        let (Some(low), Some(high)) = (code(low), code(high)) else {
            continue;
        };
        let base = match target {
            Object::String(bytes) => Some(utf16(bytes)),
            _ => None,
        };
        for (offset, source) in (0u32..).zip(low..=high) {
            let text = match (target, &base) {
                (Object::String(_), Some(base)) => step(base, offset),
                (Object::Array(items), _) => match usize::try_from(offset)
                    .ok()
                    .and_then(|index| items.get(index))
                {
                    Some(Object::String(bytes)) => Some(utf16(bytes)),
                    _ => None,
                },
                _ => None,
            };
            if !room.insert(map, source, text) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{MAX_FONT_ENTRIES, MAX_FONT_TEXT, Room, cmap, glyph};

    fn room(entries: usize) -> Room {
        Room {
            entries,
            text: MAX_FONT_TEXT,
        }
    }

    #[test]
    fn a_range_carries_past_the_end_of_a_byte() {
        let mut map = HashMap::new();
        assert!(cmap(
            b"1 beginbfrange <00FE> <0101> <00FE> endbfrange",
            &mut map,
            &mut room(MAX_FONT_ENTRIES),
        ));
        assert_eq!(map.get(&0x00FF).map(String::as_str), Some("\u{FF}"));
        assert_eq!(map.get(&0x0100).map(String::as_str), Some("\u{100}"));
        let mut map = HashMap::new();
        assert!(cmap(
            b"1 beginbfrange <0000> <012B> <0041> endbfrange",
            &mut map,
            &mut room(MAX_FONT_ENTRIES),
        ));
        assert_eq!(map.len(), 0x12C);
        assert_eq!(map.get(&0x012B).map(String::as_str), Some("\u{16C}"));
    }

    #[test]
    fn a_cmap_past_its_limit_reports_that_it_is_full() {
        let mut map = HashMap::new();
        let ranges = "<0000> <FFFF> <0041>\n".repeat(1_000);
        let data = format!("1000 beginbfrange\n{ranges}endbfrange");
        assert!(!cmap(data.as_bytes(), &mut map, &mut room(1 << 10)));
        assert!(map.len() <= 1 << 10);
    }

    #[test]
    fn glyph_names_follow_the_adobe_glyph_list() {
        assert_eq!(glyph("uni00490067").as_deref(), Some("Ig"));
        assert_eq!(glyph("uniD83DDE00").as_deref(), Some("\u{1F600}"));
        assert_eq!(glyph("u1F600").as_deref(), Some("\u{1F600}"));
        assert_eq!(glyph("f_i.alt").as_deref(), Some("fi"));
    }
}
