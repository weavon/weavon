use std::ops::Range;

use super::{EntityKind, Scan, key_text};
use crate::entity::Entity;

const MAX_TERM_CHARS: usize = 100;
const MAX_PARENTHETICAL_BYTES: usize = 240;
const MAX_PARTY_SEGMENT_BYTES: usize = 400;
const MAX_PARTY_NAME_BYTES: usize = 120;
const MAX_PARTIES: usize = 8;

const FILLER: [&str; 21] = [
    "a",
    "also",
    "an",
    "and",
    "as",
    "called",
    "collectively",
    "each",
    "hereinafter",
    "herein",
    "individually",
    "jointly",
    "known",
    "or",
    "referred",
    "separately",
    "severally",
    "the",
    "this",
    "to",
    "together",
];
const MEANS: [&str; 6] = [
    "means",
    "shall mean",
    "will mean",
    "shall have the meaning",
    "has the meaning",
    "refers to",
];
const NAME_CONNECTORS: [&str; 12] = [
    "of", "and", "&", "de", "du", "la", "le", "von", "van", "der", "den", "for",
];
const LOWERCASE_FORMS: [&str; 2] = ["plc", "p.l.c."];

struct Quoted {
    open: usize,
    content: Range<usize>,
    end: usize,
}

struct Parenthetical {
    open: usize,
    end: usize,
    terms: Vec<Range<usize>>,
}

pub(super) fn defined_terms_and_parties(scan: &Scan<'_>, out: &mut Vec<Entity>) {
    let text = scan.text;
    let quoted = quoted_texts(text);
    let parentheticals = parentheticals(text, &quoted);
    let mut defined: Vec<Range<usize>> = parentheticals
        .iter()
        .flat_map(|paren| paren.terms.iter().cloned())
        .collect();
    for quote in &quoted {
        if means_follows(scan, quote.end) || hereinafter_before(scan, quote.open) {
            defined.push(quote.content.clone());
        }
    }
    for span in defined {
        out.push(scan.entity(EntityKind::DefinedTerm, key_text(&text[span.clone()]), span));
    }
    for trigger in ["between", "among", "amongst"] {
        for start in scan.words(trigger) {
            parties(scan, start + trigger.len(), &parentheticals, out);
        }
    }
}

fn quoted_texts(text: &str) -> Vec<Quoted> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(found_at) = text[at..].find(['"', '\u{201C}']) {
        let open = at + found_at;
        let curly = text[open..].starts_with('\u{201C}');
        let start = open + if curly { '\u{201C}'.len_utf8() } else { 1 };
        at = start;
        let closes: &[char] = if curly { &['\u{201D}', '"'] } else { &['"'] };
        let Some(close) = text[start..].find(closes).map(|offset| start + offset) else {
            continue;
        };
        let content = trim_term(text, start..close);
        let inner = &text[content.clone()];
        let valid = !inner.is_empty()
            && inner.chars().count() <= MAX_TERM_CHARS
            && !inner.contains(['\n', '"', '\u{201C}', '\u{201D}'])
            && inner.chars().next().is_some_and(char::is_alphanumeric)
            && inner == inner.trim();
        if valid {
            let end = close + text[close..].chars().next().map_or(0, char::len_utf8);
            found.push(Quoted { open, content, end });
            at = end;
        }
    }
    found
}

fn trim_term(text: &str, span: Range<usize>) -> Range<usize> {
    let inner = &text[span.clone()];
    let kept = inner.trim_end_matches([',', '.', ';', ':']);
    span.start..span.start + kept.len()
}

fn parentheticals(text: &str, quoted: &[Quoted]) -> Vec<Parenthetical> {
    let mut found = Vec::new();
    for (open, _) in text.match_indices('(') {
        let window = &text[open + 1..text.len().min(open + 1 + MAX_PARENTHETICAL_BYTES)];
        let Some(close) = window
            .find([')', '('])
            .filter(|&at| window[at..].starts_with(')'))
        else {
            continue;
        };
        let close = open + 1 + close;
        let inside: Vec<&Quoted> = quoted
            .iter()
            .filter(|q| q.open > open && q.end <= close)
            .collect();
        if inside.is_empty()
            || quoted
                .iter()
                .any(|q| q.open > open && q.open < close && q.end > close)
        {
            continue;
        }
        let mut cursor = open + 1;
        let mut only_filler = true;
        for quote in inside.iter().map(|q| q.open).chain([close]) {
            let between = &text[cursor..quote];
            only_filler &= between
                .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
                .filter(|word| !word.is_empty())
                .all(|word| FILLER.contains(&word.to_ascii_lowercase().as_str()));
            cursor = inside
                .iter()
                .find(|q| q.open == quote)
                .map_or(quote, |q| q.end);
        }
        if only_filler {
            found.push(Parenthetical {
                open,
                end: close + 1,
                terms: inside.iter().map(|q| q.content.clone()).collect(),
            });
        }
    }
    found
}

fn means_follows(scan: &Scan<'_>, end: usize) -> bool {
    let at = super::spaces_end(scan.text, end);
    let at = if scan.text[at..].starts_with(',') {
        super::spaces_end(scan.text, at + 1)
    } else {
        at
    };
    MEANS.iter().any(|phrase| {
        scan.lower[at..].starts_with(phrase) && scan.boundary_after(at + phrase.len())
    })
}

fn hereinafter_before(scan: &Scan<'_>, open: usize) -> bool {
    let before = &scan.lower[open.saturating_sub(60)..open];
    let Some(at) = before.rfind("hereinafter") else {
        return false;
    };
    before[at + "hereinafter".len()..]
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|word| !word.is_empty())
        .all(|word| FILLER.contains(&word))
}

fn parties(scan: &Scan<'_>, after: usize, parentheticals: &[Parenthetical], out: &mut Vec<Entity>) {
    let mut cursor = after;
    for paren in parentheticals
        .iter()
        .filter(|paren| paren.open >= after && paren.terms.len() == 1)
        .take(MAX_PARTIES)
    {
        if paren.open - cursor > MAX_PARTY_SEGMENT_BYTES {
            return;
        }
        let Some(name) = party_name(scan.text, cursor..paren.open) else {
            return;
        };
        out.push(scan.entity(EntityKind::Party, key_text(&scan.text[name.clone()]), name));
        cursor = paren.end;
    }
}

fn party_name(text: &str, segment: Range<usize>) -> Option<Range<usize>> {
    let mut start = segment.start;
    loop {
        let rest = &text[start..segment.end];
        let trimmed =
            rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':'));
        start += rest.len() - trimmed.len();
        let lower = trimmed.to_ascii_lowercase();
        match ["and ", "or "].iter().find(|word| lower.starts_with(*word)) {
            Some(word) => start += word.len(),
            None => break,
        }
    }
    let rest = &text[start..segment.end];
    let mut end = rest.find(['(', ';', '\n']).unwrap_or(rest.len());
    if let Some(comma) = rest[..end].match_indices(", ").find(|(at, _)| {
        rest[at + 2..]
            .chars()
            .next()
            .is_some_and(char::is_lowercase)
    }) {
        end = comma.0;
    }
    let mut offset = 0;
    for word in rest[..end].split(' ') {
        let first = word.chars().next();
        let name_word = NAME_CONNECTORS.contains(&word) || LOWERCASE_FORMS.contains(&word);
        if first.is_some_and(char::is_lowercase) && !name_word {
            end = offset;
            break;
        }
        offset += word.len() + 1;
    }
    let mut name = rest[..end.min(rest.len())].trim_end();
    loop {
        let trimmed = name.trim_end_matches([',', ';', ':', ' ']);
        let without = NAME_CONNECTORS
            .iter()
            .find_map(|word| {
                trimmed
                    .strip_suffix(word)
                    .filter(|head| head.ends_with(' '))
            })
            .unwrap_or(trimmed);
        if without.len() == name.len() {
            break;
        }
        name = without.trim_end();
    }
    let valid = !name.is_empty()
        && name.len() <= MAX_PARTY_NAME_BYTES
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit());
    valid.then_some(start..start + name.len())
}
