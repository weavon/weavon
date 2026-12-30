//! Finds a part that starts inside a line, as in `(a) labour; (b) materials`.

use crate::address::Step;
use crate::label::SectionNumber;
use crate::scan::leading_label;

#[derive(Debug, Clone)]
pub(crate) struct Hidden {
    pub(crate) at: usize,
    pub(crate) after: usize,
    pub(crate) step: Step,
}

pub(crate) fn hidden_part(text: &str, before: impl Fn(&Step) -> Option<usize>) -> Option<Hidden> {
    let mut last = ' ';
    text.char_indices().find_map(|(at, c)| {
        let starts_word = last.is_whitespace();
        last = c;
        if !starts_word || !(c == '(' || c.is_ascii_digit()) {
            return None;
        }
        let (step, rest) = read(&text[at..])?;
        let is_part = ends_a_clause(&text[..at], &step) && starts_a_clause(rest);
        let after = before(&step).filter(|_| is_part)?;
        Some(Hidden { at, after, step })
    })
}

fn read(text: &str) -> Option<(Step, &str)> {
    if let Some((label, rest)) = leading_label(text) {
        return Some((Step::Paragraph(label), rest));
    }
    let (number, rest) = SectionNumber::at_start(text)?;
    let rest = rest.strip_prefix('.').unwrap_or(rest);
    let has_title = rest.trim_start().starts_with(char::is_uppercase);
    has_title.then_some((Step::Section(number), rest))
}

fn ends_a_clause(before: &str, next: &Step) -> bool {
    let before = before.trim_end();
    if !matches!(next, Step::Paragraph(_)) {
        return before.ends_with(['.', ';', ':']);
    }
    let clause = [" and", " or"]
        .iter()
        .find_map(|word| before.strip_suffix(word))
        .unwrap_or(before)
        .trim_end();
    clause
        .strip_suffix(['.', ';', ':', ','])
        .is_some_and(|clause| {
            let label = clause
                .rfind('(')
                .and_then(|open| leading_label(&clause[open..]));
            label.is_none_or(|(_, rest)| !rest.is_empty())
        })
}

fn starts_a_clause(rest: &str) -> bool {
    const REFERENCE: [&str; 9] = [
        "of", "and", "or", "through", "to", "above", "below", "in", "is",
    ];
    let words = rest.trim_start();
    let first = words.split(|c: char| !c.is_alphanumeric()).next();
    words.len() < rest.len() && first.is_some_and(|word| !REFERENCE.contains(&word))
}
