use crate::redact::pattern::{self, Pattern};
use crate::syntax::{hex_digit, is_number_start, is_one_of, is_regular, is_whitespace};

/// The words of a CMap file (Adobe Technical Note #5014 and ISO 32000-1,
/// 9.7.5.4 and 9.10.3). A redaction that takes a word of this list for text
/// breaks the font that uses the CMap.
const SYNTAX: &str = "\
    Adobe Adobe-Identity-UCS CIDInit CIDSystemInfo CMap CMapName CMapType \
    CMapVersion Identity Identity-H Identity-V Ordering ProcSet Registry \
    Supplement UCS UIDOffset WMode XUID begin beginbfchar beginbfrange \
    begincidchar begincidrange begincmap begincodespacerange beginnotdefchar \
    beginnotdefrange currentdict def defineresource dict dup end endbfchar \
    endbfrange endcidchar endcidrange endcmap endcodespacerange endnotdefchar \
    endnotdefrange exch findresource pop put usecmap";

/// A longer number can be an account number and not a count or a version.
const MAX_NUMBER_LEN: usize = 4;

/// This byte stands for a word of the syntax, so that no match goes over it.
const SYNTAX_MARK: u8 = 1;

enum Part<'d> {
    Syntax,
    Space(&'d [u8]),
    Comment(&'d [u8]),
    Literal(&'d [u8]),
    Mapping(String),
    Name(&'d [u8]),
    Word(&'d [u8]),
}

pub(crate) fn holds(pattern: &Pattern, data: &[u8]) -> bool {
    pattern::in_bytes(pattern, &text(data))
}

pub(crate) fn texts(data: &[u8]) -> Vec<String> {
    let text = text(data);
    let parts = text.split(|&byte| byte == SYNTAX_MARK);
    let parts = parts.map(<[u8]>::trim_ascii);
    let parts = parts.filter(|part| !part.is_empty());
    parts
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

fn text(data: &[u8]) -> Vec<u8> {
    let mut text = Vec::with_capacity(data.len());
    for (part, _) in parts(data) {
        text.extend_from_slice(part.text());
        if let Part::Mapping(_) = part {
            text.push(SYNTAX_MARK);
        }
    }
    text
}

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
            Part::Syntax => &[SYNTAX_MARK],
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
            let tail = rest.iter().skip(1).take_while(|&&byte| test(byte));
            rest.get(..=tail.count()).unwrap_or(rest)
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
    let number = raw.len() <= MAX_NUMBER_LEN && raw.iter().all(|&byte| is_number_start(byte));
    match number || is_one_of(name, SYNTAX) {
        true => Part::Syntax,
        false => other(raw),
    }
}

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
    let inner = raw.strip_prefix(b"<").unwrap_or(raw);
    let inner = inner.strip_suffix(b">").unwrap_or(inner);
    let digits: Vec<u8> = inner.iter().filter_map(|&byte| hex_digit(byte)).collect();
    if digits.len() < inner.iter().filter(|&&byte| !is_whitespace(byte)).count() {
        return (Part::Word(raw), raw);
    }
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
    fn a_scrub_keeps_the_syntax_and_the_other_mappings() {
        let data = b"% for Jo\n/CMapName /Jo-UCS def (a\\)Jo) <004A006F> <004A> endcmap Jo";
        let jo = [Pattern::new("jo", true).unwrap()];
        assert_eq!(
            scrub(&jo, data).unwrap(),
            b"\n/CMapName /X def () <> <004A> endcmap "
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
