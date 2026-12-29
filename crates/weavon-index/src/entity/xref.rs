use std::ops::Range;

use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::parse_roman_numeral;

use super::{EntityKind, Found, Scan, digits_end, spaces_end};
use crate::error::Result;

#[derive(Clone, Copy, PartialEq, Eq)]
enum IdForm {
    Number,
    Roman,
    Letter,
}

#[derive(Clone, Copy)]
struct RefWord {
    singular: &'static str,
    plural: &'static str,
    form: IdForm,
    verb: bool,
}

const WORDS: &str = "section/sections/N/0 clause/clauses/N/0 article/articles/R/0 \
    exhibit/exhibits/L/1 schedule/schedules/L/1 appendix/appendices/L/0 annex/annexes/L/1";
const LIST_JOINS: &str = ", and |, or |, | and | or ";
const SECTION_SIGN: char = '\u{A7}';

fn ref_words() -> impl Iterator<Item = RefWord> {
    WORDS.split(' ').filter_map(|row| {
        let mut p = row.split('/');
        Some(RefWord {
            singular: p.next()?,
            plural: p.next()?,
            form: match p.next()? {
                "R" => IdForm::Roman,
                "L" => IdForm::Letter,
                _ => IdForm::Number,
            },
            verb: p.next()? == "1",
        })
    })
}

pub(super) fn cross_references(scan: &Scan<'_>, found: &mut Found<'_>) -> Result<()> {
    let mut section = None;
    for entry in ref_words() {
        if section.is_none() {
            section = Some(entry);
        }
        for (word, list) in [(entry.singular, false), (entry.plural, true)] {
            for start in scan.words(word) {
                let capital = scan.text.at(start..).starts_with(char::is_uppercase);
                let at = spaces_end(scan.text, start + word.len());
                if at > start + word.len() && (capital || !entry.verb) {
                    references(scan, &entry, start..at, list, found)?;
                }
            }
        }
    }
    if let Some(section) = section {
        for (start, _) in scan.text.match_indices(SECTION_SIGN) {
            if !scan.text.at(..start).ends_with(SECTION_SIGN) {
                let after = start + SECTION_SIGN.len_utf8();
                let list = scan.text.at(after..).starts_with(SECTION_SIGN);
                let label_end = after + usize::from(list) * SECTION_SIGN.len_utf8();
                let at = spaces_end(scan.text, label_end);
                references(scan, &section, start..at, list, found)?;
            }
        }
    }
    Ok(())
}

fn references(
    scan: &Scan<'_>,
    entry: &RefWord,
    label: Range<usize>,
    list: bool,
    found: &mut Found<'_>,
) -> Result<()> {
    let Some((key, mut end)) = identifier(scan, label.end, entry.form) else {
        return Ok(());
    };
    found.push(scan.entity(
        EntityKind::CrossReference,
        weavon_data::concat3(entry.singular, " ", &key),
        label.start..end,
    ))?;
    while list
        && let Some(next) = LIST_JOINS.split('|').find_map(|join| {
            scan.lower
                .at(end..)
                .starts_with(join)
                .then(|| end + join.len())
        })
        && let Some((key, next_end)) = identifier(scan, next, entry.form)
    {
        found.push(scan.entity(
            EntityKind::CrossReference,
            weavon_data::concat3(entry.singular, " ", &key),
            next..next_end,
        ))?;
        end = next_end;
    }
    Ok(())
}

fn identifier(scan: &Scan<'_>, at: usize, form: IdForm) -> Option<(String, usize)> {
    let text = scan.text;
    let letters = at
        + text
            .at(at..)
            .bytes()
            .take_while(u8::is_ascii_uppercase)
            .count();
    let (mut key, mut end) = if text.at(at..).starts_with(|c: char| c.is_ascii_digit()) {
        number(text, at)
    } else if form == IdForm::Roman && letters > at && scan.boundary_after(letters) {
        let roman = text.at(at..letters);
        (
            weavon_data::u64_str(parse_roman_numeral(roman)?),
            letters,
        )
    } else if form == IdForm::Letter && letters == at + 1 {
        let mut end = letters;
        if text.at(end..).starts_with('-') && digits_end(text, end + 1) > end + 1 {
            end = digits_end(text, end + 1);
        }
        (text.at(at..end).to_ascii_lowercase(), end)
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
    while text.at(end..).starts_with('.') && digits_end(text, end + 1) > end + 1 {
        end = digits_end(text, end + 1);
    }
    (text.at(at..end).to_owned(), end)
}

fn sub_part(text: &str, at: usize) -> Option<Range<usize>> {
    let rest = text.at(at..).strip_prefix('(')?;
    let inner = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
    ((1..=4).contains(&inner) && rest.at(inner..).starts_with(')')).then(|| at..at + inner + 2)
}
