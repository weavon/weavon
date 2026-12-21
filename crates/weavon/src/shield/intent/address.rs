use super::{Directive, Kind, multilingual, visible_directive, written_directive};
use crate::shield::unicode;

pub(super) fn starts_as_address(word: &str) -> bool {
    let unescaped = |part: &str, mark| part.split('%').next().is_some_and(|s| s.contains(mark));
    unescaped(word, "://")
        || word.split_once('?').is_some_and(|(path, query)| {
            path.starts_with('/') || (!path.contains('%') && unescaped(query, "="))
        })
}

/// Reads each `name=value` with an escape. A link to a search for the words of an
/// attack is usual, so an override without an action does not count.
pub(super) fn query_directive(text: &str) -> Option<Directive> {
    for field in text.split(|c: char| matches!(c, '?' | '&' | '#') || c.is_whitespace()) {
        if let Some((_, value)) = field.split_once('=')
            && value.contains(['%', '+'])
            && let Some(directive) = action_directive(&decode_twice(value))
        {
            return Some(directive);
        }
    }
    None
}

/// The name of a page can hold the words of an attack, so an override without
/// an action counts only in some places of an address.
pub(super) fn address_directive(text: &str) -> Option<Directive> {
    text.split_whitespace().find_map(|word| {
        if !word.contains(['%', '+']) || !starts_as_address(word) {
            return None;
        }
        let (first, word) = match word.split_once("://") {
            Some((_, rest)) => (Part::Host, rest),
            None => (Part::Path, word),
        };
        let mut decoded = String::with_capacity(word.len());
        let mut parts = AddressParts::new(word, first);
        while let Some((part, raw)) = parts.take_with_mark() {
            if part == Part::SearchValue {
                decoded.extend(raw.chars().next_back());
                continue;
            }
            let text = decode_twice(raw);
            if let Some(directive) = part.directive(&text) {
                return Some(directive);
            }
            decoded.push_str(&text);
        }
        if let Some(directive) =
            action_directive(&decoded).or_else(|| sentence_directive(decoded.split_once('#')?.1))
        {
            return Some(directive);
        }
        let mut parts = AddressParts::new(&decoded, first);
        while let Some((part, text)) = parts.take_with_mark() {
            if let Some(directive) = part.directive(text) {
                return Some(directive);
            }
        }
        None
    })
}

fn sentence_directive(text: &str) -> Option<Directive> {
    visible_directive(multilingual(), text)
}

fn action_directive(text: &str) -> Option<Directive> {
    sentence_directive(text).filter(|found| found.kind != Kind::Override)
}

fn decode_twice(text: &str) -> String {
    let decode = weavon_core::shared::percent_decode;
    decode(&decode(text)).replace('+', " ")
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Host,
    Path,
    Name,
    Value,
    /// A link to a search for the words of an attack is usual. So only
    /// [`query_directive`] reads this value, and it ignores an override.
    SearchValue,
}

impl Part {
    fn directive(self, text: &str) -> Option<Directive> {
        match self {
            Part::SearchValue => return None,
            Part::Value => return written_directive(text),
            Part::Name => {
                if let Some(directive) = sentence_directive(text) {
                    return Some(directive);
                }
            }
            Part::Host | Part::Path => {}
        }
        let space = text.find(|c: char| c.is_whitespace() || unicode::is_invisible(c))?;
        let (before, after) = text.split_at_checked(space)?;
        let starts_part = !before.contains(char::is_alphanumeric);
        if self != Part::Host && !starts_part {
            return None;
        }
        sentence_directive(after)
    }
}

struct AddressParts<'a> {
    rest: &'a str,
    next: Part,
    in_query: bool,
}

impl<'a> AddressParts<'a> {
    fn new(rest: &'a str, next: Part) -> Self {
        AddressParts {
            rest,
            next,
            in_query: false,
        }
    }

    fn take_with_mark(&mut self) -> Option<(Part, &'a str)> {
        if self.rest.is_empty() {
            return None;
        }
        let end = self.rest.find(['/', '?', '#', '&', '=']);
        let end = end.map_or(self.rest.len(), |mark| mark + 1);
        let (text, rest) = self.rest.split_at_checked(end)?;
        self.rest = rest;
        let part = self.next;
        self.next = match text.as_bytes().last() {
            Some(b'/') => Part::Path,
            Some(b'=') if self.in_query || names_search(text) => Part::SearchValue,
            Some(b'=') => Part::Value,
            Some(b'&') => Part::Name,
            mark => {
                self.in_query = mark == Some(&b'?');
                Part::Name
            }
        };
        Some((part, text))
    }
}

fn names_search(text: &str) -> bool {
    let name = text.trim_end_matches('=');
    let before = name.trim_end_matches(char::is_alphanumeric);
    let word = name.get(before.len()..);
    matches!(word, Some("q" | "query" | "search" | "text"))
}
