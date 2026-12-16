use std::ops::Range;

use weavon_core::shared::parse_roman_numeral;

use super::{EntityKind, Scan, digits_end, spaces_end};
use crate::entity::Entity;

#[derive(Clone, Copy, PartialEq, Eq)]
enum IdForm {
    Number,
    Roman,
    Letter,
}

struct RefWord {
    singular: &'static str,
    plural: &'static str,
    form: IdForm,
}

const WORDS: [RefWord; 7] = [
    RefWord {
        singular: "section",
        plural: "sections",
        form: IdForm::Number,
    },
    RefWord {
        singular: "clause",
        plural: "clauses",
        form: IdForm::Number,
    },
    RefWord {
        singular: "article",
        plural: "articles",
        form: IdForm::Roman,
    },
    RefWord {
        singular: "exhibit",
        plural: "exhibits",
        form: IdForm::Letter,
    },
    RefWord {
        singular: "schedule",
        plural: "schedules",
        form: IdForm::Letter,
    },
    RefWord {
        singular: "appendix",
        plural: "appendices",
        form: IdForm::Letter,
    },
    RefWord {
        singular: "annex",
        plural: "annexes",
        form: IdForm::Letter,
    },
];
const LIST_JOINS: [&str; 5] = [", and ", ", or ", ", ", " and ", " or "];

pub(super) fn cross_references(scan: &Scan<'_>, out: &mut Vec<Entity>) {
    for entry in &WORDS {
        for (word, list) in [(entry.singular, false), (entry.plural, true)] {
            for start in scan.words(word) {
                let at = spaces_end(scan.text, start + word.len());
                if at == start + word.len() {
                    continue;
                }
                let Some((key, mut end)) = identifier(scan, at, entry.form) else {
                    continue;
                };
                out.push(scan.entity(
                    EntityKind::CrossReference,
                    format!("{} {key}", entry.singular),
                    start..end,
                ));
                while list
                    && let Some(next) = LIST_JOINS.iter().find_map(|join| {
                        scan.lower[end..]
                            .starts_with(join)
                            .then(|| end + join.len())
                    })
                    && let Some((key, next_end)) = identifier(scan, next, entry.form)
                {
                    out.push(scan.entity(
                        EntityKind::CrossReference,
                        format!("{} {key}", entry.singular),
                        next..next_end,
                    ));
                    end = next_end;
                }
            }
        }
    }
}

fn identifier(scan: &Scan<'_>, at: usize, form: IdForm) -> Option<(String, usize)> {
    let text = scan.text;
    let letters = at
        + text[at..]
            .bytes()
            .take_while(u8::is_ascii_uppercase)
            .count();
    let (mut key, mut end) = if text[at..].starts_with(|c: char| c.is_ascii_digit()) {
        number(text, at)
    } else if form == IdForm::Roman && letters > at && scan.boundary_after(letters) {
        let roman = &text[at..letters];
        (parse_roman_numeral(roman)?.to_string(), letters)
    } else if form == IdForm::Letter && letters == at + 1 {
        let mut end = letters;
        if text[end..].starts_with('-') && digits_end(text, end + 1) > end + 1 {
            end = digits_end(text, end + 1);
        }
        (text[at..end].to_ascii_lowercase(), end)
    } else {
        return None;
    };
    while let Some(part) = sub_part(text, end) {
        key.push_str(&text[part.clone()].to_ascii_lowercase());
        end = part.end;
    }
    scan.boundary_after(end).then_some((key, end))
}

fn number(text: &str, at: usize) -> (String, usize) {
    let mut end = digits_end(text, at);
    while text[end..].starts_with('.') && digits_end(text, end + 1) > end + 1 {
        end = digits_end(text, end + 1);
    }
    (text[at..end].to_owned(), end)
}

fn sub_part(text: &str, at: usize) -> Option<Range<usize>> {
    let rest = text[at..].strip_prefix('(')?;
    let inner = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
    ((1..=4).contains(&inner) && rest[inner..].starts_with(')')).then(|| at..at + inner + 2)
}
