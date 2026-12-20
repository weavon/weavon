use crate::lexer::{hex_digit, is_number_start, is_regular, is_whitespace};
use crate::redact::pattern::{self, Pattern};

/// The words of a CMap file (Adobe Technical Note #5014 and ISO 32000-1,
/// 9.7.5.4 and 9.10.3). A redaction that takes a word of this list for text
/// breaks the font that uses the CMap.
const SYNTAX: [&[u8]; 47] = [
    b"Adobe",
    b"Adobe-Identity-UCS",
    b"CIDInit",
    b"CIDSystemInfo",
    b"CMap",
    b"CMapName",
    b"CMapType",
    b"CMapVersion",
    b"Identity",
    b"Identity-H",
    b"Identity-V",
    b"Ordering",
    b"ProcSet",
    b"Registry",
    b"Supplement",
    b"UCS",
    b"UIDOffset",
    b"WMode",
    b"XUID",
    b"begin",
    b"beginbfchar",
    b"beginbfrange",
    b"begincidchar",
    b"begincidrange",
    b"begincmap",
    b"begincodespacerange",
    b"beginnotdefchar",
    b"beginnotdefrange",
    b"currentdict",
    b"def",
    b"defineresource",
    b"dict",
    b"dup",
    b"end",
    b"endbfchar",
    b"endbfrange",
    b"endcidchar",
    b"endcidrange",
    b"endcmap",
    b"endcodespacerange",
    b"endnotdefchar",
    b"endnotdefrange",
    b"exch",
    b"findresource",
    b"pop",
    b"put",
    b"usecmap",
];

enum Part<'d> {
    Syntax,
    Space(&'d [u8]),
    Comment(&'d [u8]),
    Literal(&'d [u8]),
    /// The text of a hexadecimal string of more than one character.
    Mapping(String),
    Name(&'d [u8]),
    Word(&'d [u8]),
}

pub(crate) fn is_cmap(data: &[u8]) -> bool {
    let keyword = b"begincmap";
    data.windows(keyword.len()).any(|window| window == keyword)
}

/// Tells whether the pattern is in a comment, in a string, in a mapping to
/// more than one character, or in a word that is not CMap syntax.
pub(crate) fn holds(pattern: &Pattern, data: &[u8]) -> bool {
    let mut text = Vec::with_capacity(data.len());
    for (part, _) in parts(data) {
        text.extend_from_slice(part.text());
    }
    pattern::in_bytes(pattern, &text)
}

/// Empties each part that holds a pattern, and keeps the mappings of the
/// other codes. Returns `None` when no part holds a pattern.
pub(crate) fn scrub(patterns: &[Pattern], data: &[u8]) -> Option<Vec<u8>> {
    let found = |data: &[u8]| patterns.iter().any(|pattern| holds(pattern, data));
    if !found(data) {
        return None;
    }
    let mut clean = Vec::with_capacity(data.len());
    for (part, raw) in parts(data) {
        let gone = patterns
            .iter()
            .any(|pattern| pattern::in_bytes(pattern, part.text()));
        clean.extend_from_slice(match part {
            _ if !gone => raw,
            Part::Literal(_) => b"()",
            Part::Mapping(_) => b"<>",
            Part::Name(_) => b"/X",
            _ => b"",
        });
    }
    if found(&clean) {
        clean.clear();
    }
    Some(clean)
}

impl Part<'_> {
    fn text(&self) -> &[u8] {
        match self {
            Part::Syntax => b"\x01",
            Part::Mapping(text) => text.as_bytes(),
            Part::Space(raw)
            | Part::Comment(raw)
            | Part::Literal(raw)
            | Part::Name(raw)
            | Part::Word(raw) => raw,
        }
    }
}

fn parts(data: &[u8]) -> impl Iterator<Item = (Part<'_>, &[u8])> {
    let mut rest = data;
    std::iter::from_fn(move || {
        let first = *rest.first()?;
        let run = |test: fn(u8) -> bool| {
            let tail = rest[1..].iter().take_while(|&&byte| test(byte)).count();
            &rest[..tail + 1]
        };
        let part = match first {
            b'%' => Part::Comment(run(|byte| !matches!(byte, b'\r' | b'\n'))),
            b'(' => Part::Literal(literal(rest)),
            b'/' => word(run(is_regular), Part::Name),
            b'<' if !rest.starts_with(b"<<") => return Some(hexadecimal(&mut rest)),
            _ if is_whitespace(first) => Part::Space(run(is_whitespace)),
            _ if is_regular(first) => word(run(is_regular), Part::Word),
            _ => Part::Syntax,
        };
        let len = match &part {
            Part::Syntax if is_regular(first) || first == b'/' => run(is_regular).len(),
            Part::Syntax if first == b'<' => 2,
            Part::Syntax => 1,
            other => other.text().len(),
        };
        let (raw, tail) = rest.split_at(len);
        rest = tail;
        Some((part, raw))
    })
}

fn word<'d>(raw: &'d [u8], other: fn(&'d [u8]) -> Part<'d>) -> Part<'d> {
    let name = raw.strip_prefix(b"/").unwrap_or(raw);
    let number = raw.iter().all(|&byte| is_number_start(byte));
    match number || SYNTAX.binary_search(&name).is_ok() {
        true => Part::Syntax,
        false => other(raw),
    }
}

/// Returns the literal string at the start of `data`, with its parentheses.
fn literal(data: &[u8]) -> &[u8] {
    let mut depth = 0usize;
    let mut escaped = false;
    for (at, &byte) in data.iter().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'(' => depth += 1,
            b')' if depth == 1 => return &data[..=at],
            b')' => depth -= 1,
            _ => {}
        }
    }
    data
}

fn hexadecimal<'d>(rest: &mut &'d [u8]) -> (Part<'d>, &'d [u8]) {
    let end = rest.iter().position(|&byte| byte == b'>');
    let (raw, tail) = rest.split_at(end.map_or(rest.len(), |end| end + 1));
    *rest = tail;
    let digits: Vec<u8> = raw.iter().filter_map(|&byte| hex_digit(byte)).collect();
    let units: Vec<u16> = digits
        .chunks(4)
        .map(|unit| {
            unit.iter()
                .fold(0, |sum, &digit| sum << 4 | u16::from(digit))
        })
        .collect();
    let text = String::from_utf16_lossy(&units);
    match text.chars().nth(1) {
        Some(_) => (Part::Mapping(text), raw),
        None => (Part::Syntax, raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_syntax_words_are_in_the_order_of_the_search() {
        assert!(SYNTAX.is_sorted());
    }

    #[test]
    fn a_scrub_keeps_the_syntax_and_the_other_mappings() {
        let data = b"% for Jo\n/CMapName /Jo-UCS def (a\\)Jo) <004A006F> <004A> begincmap Jo";
        let jo = [Pattern::new("jo", true).unwrap()];
        assert_eq!(
            scrub(&jo, data).unwrap(),
            b"\n/CMapName /X def () <> <004A> begincmap "
        );
        let nested = b"<</Ordering (Jo) /Supplement 0>>";
        assert_eq!(
            scrub(&jo, nested).unwrap(),
            b"<</Ordering () /Supplement 0>>"
        );
        let cmap = [Pattern::new("cmap", true).unwrap()];
        assert!(scrub(&cmap, data).is_none());
    }
}
