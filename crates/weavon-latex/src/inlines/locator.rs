//! The suffix of a citation, and the page locator in it.

use weavon_ast::ucd::is_punctuation;
use weavon_ast::walk::{VisitorMut, Walkable as _};
use weavon_ast::{Inline, Text};
use weavon_citeproc::locale::{locale_code, primary_dialect};
use weavon_citeproc::{parse_lang, read_locale};
use weavon_core::Context;
use weavon_core::shared::{stringify, text_owned};

const LABEL_TERMS: &str = "book,chapter,column,figure,folio,issue,line,note,opus,page,\
    paragraph,part,section,sub verbo,sub-verbo,verse,volume";

/// The locator labels of one language, in lower case.
#[derive(Debug, Default)]
pub(crate) struct LocatorLabels {
    page: Vec<String>,
    other: Vec<String>,
    /// The number of bytes in the longest label.
    longest: usize,
}

impl LocatorLabels {
    /// The labels of the built-in locale for `lang`. Without a locale for
    /// that language there are no labels.
    pub(crate) fn new(lang: Option<&str>) -> Self {
        let lang = parse_lang(lang.unwrap_or("en-US")).ok();
        let dialect = lang.as_ref().and_then(primary_dialect);
        let locale = [lang, dialect].iter().flatten().find_map(|lang| {
            read_locale(&mut Context::pure(), &locale_code(lang))
                .ok()??
                .ok()
        });
        let mut labels = LocatorLabels::default();
        for name in LABEL_TERMS.split(',') {
            for (_, text) in locale.iter().filter_map(|l| l.term_list(name)).flatten() {
                labels.longest = labels.longest.max(text.len());
                let list = if name == "page" {
                    &mut labels.page
                } else {
                    &mut labels.other
                };
                list.push(text.to_lowercase());
            }
        }
        labels
    }

    /// The label at the start and its number of units.
    fn find(&self, us: &[Unit<'_>]) -> Option<(Label, usize)> {
        let blanks = us.iter().take_while(|unit| unit.is_space()).count();
        let mut text = String::new();
        let mut found = None;
        for (index, unit) in us.iter().enumerate().skip(blanks) {
            unit.push_to(&mut text);
            if text.len() > self.longest.saturating_mul(2) {
                break;
            }
            let ends_in_word = text.ends_with(char::is_alphanumeric)
                && matches!(us.get(index + 1), Some(Unit::Char(c)) if c.is_alphanumeric());
            if ends_in_word {
                continue;
            }
            let label = text.trim().to_lowercase();
            if self.page.contains(&label) {
                found = Some((Label::Page, index + 1));
            } else if self.other.contains(&label) {
                found = Some((Label::Other, index + 1));
            }
        }
        found
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Label {
    Page,
    Other,
}

#[derive(Debug, Clone)]
enum Unit<'a> {
    /// The first character of a `Str`.
    First(char),
    /// Any other character of a `Str`.
    Char(char),
    Space,
    /// Any other inline and its plain text.
    Other(&'a Inline, Text),
}

impl Unit<'_> {
    fn char(&self) -> Option<char> {
        match self {
            Unit::First(c) | Unit::Char(c) => Some(*c),
            Unit::Space | Unit::Other(..) => None,
        }
    }

    fn is_space(&self) -> bool {
        matches!(self, Unit::Space) || self.char().is_some_and(char::is_whitespace)
    }

    fn is_char(&self, wanted: char) -> bool {
        self.char() == Some(wanted)
    }

    fn push_to(&self, text: &mut String) {
        match self {
            Unit::First(c) | Unit::Char(c) if c.is_whitespace() => text.push(' '),
            Unit::First(c) | Unit::Char(c) => text.push(*c),
            Unit::Space => text.push(' '),
            Unit::Other(_, plain) => text.push_str(plain),
        }
    }
}

/// Removes the braces of each `Str`. A `Str` that becomes empty goes away, so
/// that the spaces around it become one space. Next to a line break it stays,
/// because the line must not start or end empty.
struct WithoutBraces;

impl VisitorMut for WithoutBraces {
    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        let has_brace = |inline: &Inline| matches!(inline, Inline::Str(text) if text.as_bytes().iter().any(|&b| b == b'{' || b == b'}'));
        if !inlines.iter().any(has_brace) {
            return;
        }
        let mut rest = std::mem::take(inlines).into_iter().peekable();
        while let Some(mut inline) = rest.next() {
            if let Inline::Str(text) = &mut inline {
                if text.as_bytes().iter().any(|&b| b == b'{' || b == b'}') {
                    let stripped: String = text.chars().filter(|&c| c != '{' && c != '}').collect();
                    *text = text_owned(stripped);
                }
                let is_break = |next: Option<&Inline>| next == Some(&Inline::LineBreak);
                if text.is_empty() && !is_break(inlines.last()) && !is_break(rest.peek()) {
                    continue;
                }
            }
            inlines.push(inline);
        }
    }
}

/// Removes the braces and one leading punctuation character of a suffix. With
/// `labels`, a page locator becomes plain text without its label.
pub(super) fn clean_suffix(suffix: &[Inline], labels: Option<&LocatorLabels>) -> Vec<Inline> {
    let mut out = suffix.to_vec();
    if let Some(Inline::Str(text)) = out.first_mut()
        && let Some(rest) = text.strip_prefix(is_punctuation)
    {
        let rest = text_owned(rest.to_owned());
        let removed = if rest.is_empty() {
            1 + out
                .iter()
                .skip(1)
                .take_while(|inline| matches!(inline, Inline::Space))
                .count()
        } else {
            *text = rest;
            0
        };
        out.drain(..removed);
    }
    out.walk_mut(&mut WithoutBraces);
    match labels.and_then(|labels| without_page_label(&out, labels)) {
        Some(located) => located,
        None => out,
    }
}

/// The suffix with its page locator as plain text. The answer is `None` when
/// the suffix does not start with a page locator.
fn without_page_label(suffix: &[Inline], labels: &LocatorLabels) -> Option<Vec<Inline>> {
    let units = units(suffix);
    let mut us = units.as_slice();
    if us.first().is_some_and(|unit| unit.is_char(',')) {
        us = us.get(1..)?;
    }
    let mut locator = String::new();
    let label = labels.find(us);
    us = match label {
        Some((Label::Other, _)) => return None,
        Some((Label::Page, end)) => {
            let rest = us.get(end..)?;
            let blanks = rest
                .iter()
                .take_while(|unit| match unit {
                    Unit::Other(_, text) => text.trim().is_empty(),
                    unit => unit.is_space(),
                })
                .count();
            rest.get(blanks..)?
        }
        None => {
            let blanks = us.iter().take(2).take_while(|unit| unit.is_space()).count();
            if blanks == 2 {
                locator.push(' ');
            }
            us.get(blanks..)?
        }
    };
    let roman = label.is_some();
    let (first, mut end) = word(us, roman)?;
    locator.push_str(&first);
    loop {
        let mut next = end;
        let mut separator = String::new();
        if let Some(c @ (',' | ';')) = us.get(next).and_then(Unit::char) {
            separator.push(c);
            next += 1;
        }
        if us.get(next).is_some_and(Unit::is_space) {
            separator.push(' ');
            next += 1;
        }
        if separator.is_empty() {
            break;
        }
        let Some((more, length)) = us.get(next..).and_then(|rest| word(rest, roman)) else {
            break;
        };
        locator.push_str(&separator);
        locator.push_str(&more);
        end = next + length;
    }
    let mut out = vec![Inline::Str(text_owned(locator))];
    push_units(us.get(end..).unwrap_or_default(), &mut out);
    Some(out)
}

fn units(inlines: &[Inline]) -> Vec<Unit<'_>> {
    let mut out = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Str(text) => {
                let mut chars = text.chars();
                out.extend(chars.next().map(Unit::First));
                out.extend(chars.map(Unit::Char));
            }
            Inline::Space | Inline::SoftBreak => out.push(Unit::Space),
            other => out.push(Unit::Other(other, stringify(std::slice::from_ref(other)))),
        }
    }
    out
}

/// Appends the units after a locator. Pandoc divides this text at each
/// punctuation character and each space character.
fn push_units(units: &[Unit<'_>], out: &mut Vec<Inline>) {
    let mut text = Text::default();
    for unit in units {
        if let Some(c) = unit.char()
            && !is_punctuation(c)
            && !c.is_whitespace()
        {
            text.push(c);
            continue;
        }
        if !text.is_empty() {
            out.push(Inline::Str(std::mem::take(&mut text)));
        }
        out.push(match unit {
            Unit::First(c) | Unit::Char(c) => Inline::Str(text_owned(c.to_string())),
            Unit::Space => Inline::Space,
            Unit::Other(inline, _) => (*inline).clone(),
        });
    }
    if !text.is_empty() {
        out.push(Inline::Str(text));
    }
}

/// One word of a locator and its number of units. A word has a digit. After a
/// page label, a roman numeral is also sufficient.
fn word(us: &[Unit<'_>], roman: bool) -> Option<(String, usize)> {
    let mut end = 0;
    let mut accepted = false;
    while let Some(length) = us.get(end..).and_then(|rest| part_length(rest)) {
        let part = us.get(end..end + length)?;
        accepted |= roman && has_roman(part);
        end += length;
    }
    let mut text = String::new();
    for unit in us.get(..end)? {
        unit.push_to(&mut text);
    }
    (accepted || text.contains(|c: char| c.is_ascii_digit())).then_some((text, end))
}

/// The length of the part of a word at the start. The part is a pair of
/// brackets with its contents, or the text that [`text_length`] measures.
fn part_length(us: &[Unit<'_>]) -> Option<usize> {
    let close = match us.first()?.char() {
        Some('(') => ')',
        Some('[') => ']',
        _ => return text_length(us),
    };
    let mut end = 1;
    while !us.get(end)?.is_char(close) {
        end += us.get(end..).and_then(|rest| text_length(rest))?;
    }
    Some(end + 1)
}

/// The length of the text at the start up to white space, an equation or
/// punctuation. The text can start with one period, and it can contain a
/// hyphen, an en dash or a colon.
fn text_length(us: &[Unit<'_>]) -> Option<usize> {
    let start = usize::from(us.first()?.is_char('.'));
    let length = us
        .iter()
        .skip(start)
        .take_while(|unit| match unit.char() {
            Some('-' | '\u{2013}' | ':') => true,
            Some(c) => !c.is_whitespace() && !is_punctuation(c),
            None => !matches!(unit, Unit::Space | Unit::Other(Inline::Math(..), _)),
        })
        .count();
    (length > 0).then_some(start + length)
}

/// Tells if a part of a word is a roman numeral. A dash, a different `Str` or
/// a formatted inline can follow the numeral.
fn has_roman(part: &[Unit<'_>]) -> bool {
    let inner = match part {
        [open, inner @ .., _] if open.is_char('(') || open.is_char('[') => {
            return inner.split(|unit| unit.is_char('.')).any(is_roman);
        }
        [period, inner @ ..] if period.is_char('.') => inner,
        _ => part,
    };
    let blanks = inner
        .iter()
        .take_while(|unit| matches!(unit, Unit::Other(_, text) if text.is_empty()))
        .count();
    let inner = inner.get(blanks..).unwrap_or_default();
    let more = inner
        .iter()
        .skip(1)
        .take_while(|unit| matches!(unit, Unit::Char(c) if !matches!(c, '-' | '\u{2013}')))
        .count();
    is_roman(inner.get(..=more).unwrap_or_default())
}

fn is_roman(units: &[Unit<'_>]) -> bool {
    let text: Option<String> = units.iter().map(Unit::char).collect();
    let text = text.unwrap_or_default().to_ascii_uppercase();
    let mut rest = text.trim_start_matches('M');
    for (nine, four, five, one) in [
        ("CM", "CD", 'D', 'C'),
        ("XC", "XL", 'L', 'X'),
        ("IX", "IV", 'V', 'I'),
    ] {
        rest = match rest.strip_prefix(nine).or_else(|| rest.strip_prefix(four)) {
            Some(after) => after,
            None => rest
                .strip_prefix(five)
                .unwrap_or(rest)
                .trim_start_matches(one),
        };
    }
    !text.is_empty() && rest.is_empty()
}
