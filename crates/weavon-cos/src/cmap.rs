use crate::Token;
use crate::content::{self, Item};
use crate::error::Result as CosResult;
use crate::gather::{Gather as _, Put as _};
use crate::limits::CosLimits;
use crate::object::Object;
use crate::read::Counted;
use crate::sort::sorted_by;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Codespace {
    len: usize,
    low: u32,
    high: u32,
}

#[derive(Debug, Clone, PartialEq)]
enum Target {
    /// The text of the first code. Each next code adds one to the last
    /// UTF-16 unit.
    First(Vec<u16>),
    Each(Vec<String>),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CMap {
    codespaces: Vec<Codespace>,
    chars: Vec<(u32, String)>,
    ranges: Vec<(u32, u32, Target)>,
}

impl CMap {
    pub(crate) fn parse(bytes: &[u8], limits: &CosLimits) -> CosResult<CMap> {
        let mut cmap = CMap::default();
        for item in content::parse(bytes, limits)? {
            let Item::Op { operands, operator } = item else {
                continue;
            };
            let Some(kind) = operator.strip_prefix(b"end").and_then(Section::of) else {
                continue;
            };
            for mapping in kind.mappings(&operands, Mode::Compact).flatten() {
                match mapping {
                    Mapping::Space(space) => cmap.codespaces.put(space),
                    Mapping::Char(from, to) => {
                        if let Some(text) = text(to) {
                            cmap.chars.put((from, text));
                        }
                    }
                    Mapping::Range(low, high, target) => {
                        let target = match target {
                            Object::String(first) => {
                                Target::First(utf16(&first.bytes, Mode::Compact, 0).gather())
                            }
                            Object::Array(items) => Target::Each(
                                items
                                    .iter()
                                    .map(|item| text(item).unwrap_or_default())
                                    .gather(),
                            ),
                            _ => continue,
                        };
                        cmap.ranges.push((low, high, target));
                    }
                }
            }
        }
        cmap.chars = sorted_by(cmap.chars, |a, b| a.0.cmp(&b.0));
        cmap.chars.dedup_by(|later, earlier| {
            if later.0 != earlier.0 {
                return false;
            }
            std::mem::swap(later, earlier);
            true
        });
        cmap.ranges = sorted_by(cmap.ranges, |a, b| a.0.cmp(&b.0));
        Ok(cmap)
    }

    pub(crate) fn code_len(&self, bytes: &[u8]) -> Option<usize> {
        self.codespaces.iter().find_map(|space| {
            let code = bytes.get(..space.len)?;
            let value = code
                .iter()
                .fold(0u32, |sum, &byte| sum << 8 | u32::from(byte));
            (space.low..=space.high)
                .contains(&value)
                .then_some(space.len)
        })
    }

    pub(crate) fn has_codespaces(&self) -> bool {
        !self.codespaces.is_empty()
    }

    pub(crate) fn text(&self, code: u32) -> Option<String> {
        if let Ok(index) = self.chars.binary_search_by_key(&code, |&(c, _)| c) {
            return Some(self.chars[index].1.clone());
        }
        let after = self.ranges.partition_point(|range| range.0 <= code);
        let (low, _, target) = self.ranges[..after]
            .iter()
            .rev()
            .find(|range| code <= range.1)?;
        let step = code - low;
        match target {
            Target::Each(texts) => texts.get(step as usize).cloned(),
            Target::First(units) => {
                let mut units = units.clone();
                let last = units.last_mut()?;
                *last = last.wrapping_add(u16::try_from(step).ok()?);
                Some(String::from_utf16_lossy(&units))
            }
        }
    }
}

fn code(object: &Object) -> Option<(usize, u32)> {
    let bytes = &object.as_string()?.bytes;
    if bytes.is_empty() || bytes.len() > 4 {
        return None;
    }
    let value = bytes
        .iter()
        .fold(0u32, |sum, &byte| sum << 8 | u32::from(byte));
    Some((bytes.len(), value))
}

fn text(object: &Object) -> Option<String> {
    match object {
        Object::String(string) => Some(decode(&string.bytes, Mode::Compact, 0)),
        Object::Name(name) => {
            crate::encoding::glyph_text(std::str::from_utf8(name.as_bytes()).ok()?)
        }
        _ => None,
    }
}

/// Maximum work units in a reader font map, including duplicate codes.
pub const MAX_CMAP_ENTRIES: usize = 65_536;
/// Maximum bytes of a destination in an expanded mapping.
pub const MAX_CMAP_DESTINATION: usize = 64;

#[derive(Clone, Copy)]
enum Section {
    Codespace,
    Char,
    Range,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Compact,
    Expanded,
}

enum Mapping<'a> {
    Space(Codespace),
    Char(u32, &'a Object),
    Range(u32, u32, &'a Object),
}

impl Section {
    fn of(name: &[u8]) -> Option<Self> {
        crate::syntax::named(
            name,
            &[
                (b"codespacerange", Self::Codespace),
                (b"bfchar", Self::Char),
                (b"bfrange", Self::Range),
            ],
        )
    }

    fn mappings(
        self,
        operands: &[Object],
        mode: Mode,
    ) -> impl Iterator<Item = Option<Mapping<'_>>> {
        let width = if matches!(self, Self::Range) { 3 } else { 2 };
        operands.chunks(width).map(move |tuple| {
            let (len, low) = code(tuple.first()?)?;
            let second = tuple.get(1)?;
            if matches!(self, Self::Char) {
                return Some(Mapping::Char(low, second));
            }
            let (end_len, high) = code(second)?;
            if mode == Mode::Expanded && (len != end_len || low > high) {
                return None;
            }
            match self {
                Self::Codespace => Some(Mapping::Space(Codespace { len, low, high })),
                Self::Range if low <= high => Some(Mapping::Range(low, high, tuple.get(2)?)),
                _ => None,
            }
        })
    }
}

/// A callback can stop the walk before a mapping consumes work or text.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CmapEvent {
    /// Charge one codespace, character, expanded code, or invalid tuple.
    Step,
    /// Check the deadline after another 4,096 tokens.
    CheckDeadline,
    /// The section exceeded its operand limit.
    Truncated,
    /// The writing mode, vertical when true.
    Vertical(bool),
    /// An inclusive range of source codes with this byte width.
    Space {
        /// Width in bytes.
        len: usize,
        /// First code.
        low: u32,
        /// Last code.
        high: u32,
    },
    /// A source code and its decoded destination, in definition order.
    Text(u32, String),
}

/// Visits complete ToUnicode sections up to the first incomplete token.
/// Each section keeps at most three times [`MAX_CMAP_ENTRIES`] operands.
/// Each code of a range costs one [`CmapEvent::Step`] before expansion.
///
/// Returns `false` if the visitor stops the walk or another step would
/// exceed [`MAX_CMAP_ENTRIES`].
///
/// # Errors
///
/// Returns the first error from the visitor.
pub fn visit_cmap<E>(
    data: &[u8],
    visit: &mut dyn FnMut(CmapEvent) -> Result<bool, E>,
) -> Result<bool, E> {
    let mut error = None;
    let complete = walk(data, &mut |event| match visit(event) {
        Ok(more) => more,
        Err(cause) => {
            error = Some(cause);
            false
        }
    });
    error.map_or(Ok(complete), Err)
}

fn walk(data: &[u8], visit: &mut dyn FnMut(CmapEvent) -> bool) -> bool {
    let mut cursor = Counted::new(data, 0, 1, usize::MAX);
    let mut operands = Vec::new();
    let mut array: Option<Vec<Object>> = None;
    let mut kept = 0;
    let mut steps = 0;
    let mut section = None;
    let mut wmode = false;
    while let Ok(Some(token)) = cursor.next_token() {
        if cursor.tokens().is_multiple_of(4096) && !visit(CmapEvent::CheckDeadline) {
            return false;
        }
        let after_wmode = std::mem::replace(
            &mut wmode,
            matches!(&token, Token::Name(name) if name.as_bytes() == b"WMode"),
        );
        let operand = match token {
            Token::String(string) => Object::String(string),
            Token::ArrayClose => {
                let Some(items) = array.take() else { continue };
                Object::Array(items)
            }
            Token::ArrayOpen => {
                array = Some(Vec::new());
                continue;
            }
            Token::Int(mode) if after_wmode => {
                if !visit(CmapEvent::Vertical(mode == 1)) {
                    return false;
                }
                continue;
            }
            Token::Keyword(word) => {
                if let Some(kind) = word.strip_prefix(b"begin").and_then(Section::of) {
                    section = Some(kind);
                } else if word.strip_prefix(b"end").and_then(Section::of).is_some()
                    && let Some(kind) = section.take()
                    && !expand(kind, &operands, &mut steps, visit)
                {
                    return false;
                }
                operands.clear();
                array = None;
                kept = 0;
                continue;
            }
            _ => continue,
        };
        if kept < 3 * MAX_CMAP_ENTRIES {
            kept += 1;
            array.as_mut().unwrap_or(&mut operands).push(operand);
        } else if section.is_some() && !visit(CmapEvent::Truncated) {
            return false;
        }
    }
    true
}

fn expand(
    kind: Section,
    operands: &[Object],
    steps: &mut usize,
    visit: &mut dyn FnMut(CmapEvent) -> bool,
) -> bool {
    let mut step = |visit: &mut dyn FnMut(CmapEvent) -> bool| {
        *steps += 1;
        *steps <= MAX_CMAP_ENTRIES && visit(CmapEvent::Step)
    };
    for mapping in kind.mappings(operands, Mode::Expanded) {
        if !step(visit) {
            return false;
        }
        let event = match mapping {
            None => continue,
            Some(Mapping::Space(Codespace { len, low, high })) => {
                CmapEvent::Space { len, low, high }
            }
            Some(Mapping::Char(code, target)) => {
                let Some(text) = destination(target, None) else {
                    continue;
                };
                CmapEvent::Text(code, text)
            }
            Some(Mapping::Range(low, high, target)) => {
                for code in low..=high {
                    let offset = code - low;
                    if offset != 0 && !step(visit) {
                        return false;
                    }
                    let text = match target {
                        Object::Array(items) => items
                            .get(offset as usize)
                            .and_then(|item| destination(item, None)),
                        _ => destination(target, Some(offset)),
                    };
                    let Some(text) = text else { break };
                    if !visit(CmapEvent::Text(code, text)) {
                        return false;
                    }
                }
                continue;
            }
        };
        if !visit(event) {
            return false;
        }
    }
    true
}

fn destination(object: &Object, offset: Option<u32>) -> Option<String> {
    let bytes = &object.as_string()?.bytes;
    let bytes = &bytes[..bytes.len().min(MAX_CMAP_DESTINATION)];
    if let ([only], Some(step)) = (bytes, offset) {
        return Some(
            u32::from(*only)
                .checked_add(step)
                .and_then(char::from_u32)
                .map(String::from)
                .unwrap_or_default(),
        );
    }
    Some(decode(bytes, Mode::Expanded, offset.unwrap_or(0) as u16))
}

fn decode(bytes: &[u8], mode: Mode, step: u16) -> String {
    char::decode_utf16(utf16(bytes, mode, step))
        .map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

fn utf16(bytes: &[u8], mode: Mode, step: u16) -> impl Iterator<Item = u16> + '_ {
    let pairs = bytes.len() / 2;
    bytes
        .chunks(2)
        .enumerate()
        .map(move |(i, chunk)| match chunk {
            [a, b] => {
                u16::from_be_bytes([*a, *b]).wrapping_add(if i + 1 == pairs { step } else { 0 })
            }
            [byte] if mode == Mode::Compact => u16::from(*byte),
            _ => u16::from(chunk[0]) << 8,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_chars_take_precedence_and_keep_glyph_names() {
        let data = b"beginbfchar <01> <41> <02> /A endbfchar
            beginbfrange <01> <03> <0042> endbfrange";
        let map = CMap::parse(data, &CosLimits::default()).unwrap();
        assert_eq!(map.text(1).as_deref(), Some("A"));
        assert_eq!(map.text(2).as_deref(), Some("A"));
        assert_eq!(map.text(3).as_deref(), Some("D"));
    }

    #[test]
    fn a_to_unicode_cmap_maps_chars_and_ranges() {
        let text = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
            1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
            2 beginbfchar <0003> <0020> <0024> <00660069> endbfchar\n\
            2 beginbfrange <0010> <0012> <0041> <0020> <0021> [<0078> <0079>] endbfrange\n\
            endcmap CMapName currentdict /CMap defineresource pop end end";
        let cmap = CMap::parse(text, &CosLimits::default()).unwrap();
        assert_eq!(cmap.text(0x03).as_deref(), Some(" "));
        assert_eq!(cmap.text(0x24).as_deref(), Some("fi"));
        assert_eq!(cmap.text(0x11).as_deref(), Some("B"));
        assert_eq!(cmap.text(0x21).as_deref(), Some("y"));
        assert_eq!(cmap.text(0x13), None);
        assert_eq!(cmap.code_len(&[0, 0x11]), Some(2));
    }
}
