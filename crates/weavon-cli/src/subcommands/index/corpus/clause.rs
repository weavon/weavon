//! The numbers of headings and clauses, by rules 14 to 18 of ADR 0002.

use std::collections::HashSet;
use std::num::NonZeroU32;

use weavon::locator::Clause;

use super::Piece;

const KEYWORDS: [&str; 5] = ["section", "clause", "article", "chapter", "§"];

pub(super) fn heading_number(text: &str) -> Option<Clause> {
    number(without_keyword(text).unwrap_or(text)).map(|(clause, _)| clause)
}

pub(super) fn paragraph_number(text: &str) -> Option<Clause> {
    let named = without_keyword(text);
    let (clause, rest) = number(named.unwrap_or(text))?;
    let marked = rest.starts_with(['.', ')', ':']);
    let title = rest
        .trim_start_matches(['.', ')', ':'])
        .chars()
        .find(|c| c.is_alphabetic())?;
    let is_reference = named.is_some() && !marked;
    let is_count = clause.parts().len() == 1 && !marked;
    let is_quantity = title.is_lowercase();
    (!is_reference && !is_count && !is_quantity).then_some(clause)
}

fn without_keyword(text: &str) -> Option<&str> {
    let text = text.trim_start();
    KEYWORDS.iter().find_map(|keyword| {
        let (head, rest) = text.split_at_checked(keyword.len())?;
        let number = rest.trim_start();
        (head.eq_ignore_ascii_case(keyword) && (number.len() < rest.len() || *keyword == "§"))
            .then_some(number)
    })
}

fn number(text: &str) -> Option<(Clause, &str)> {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (digits, _) = text.split_at_checked(end)?;
    let digits = digits.strip_suffix('.').unwrap_or(digits);
    let (_, rest) = text.split_at_checked(digits.len())?;
    let after = rest.trim_start_matches(['.', ')', ':']);
    if !(after.is_empty() || after.starts_with(char::is_whitespace)) {
        return None;
    }
    let parts: Option<Vec<NonZeroU32>> = digits.split('.').map(|part| part.parse().ok()).collect();
    Some((Clause::new(parts?)?, rest))
}

pub(super) fn matches(pieces: &[Piece], clause: &Clause) -> Vec<usize> {
    let numbered = || {
        (0..)
            .zip(pieces)
            .filter(|(_, piece)| piece.number.as_ref() == Some(clause))
    };
    let may_be_list_item = clause.parts().len() == 1;
    let headings: HashSet<&str> = numbered()
        .filter(|(_, piece)| piece.level.is_some())
        .map(|(_, piece)| contents_text(&piece.text))
        .collect();
    numbered()
        .filter(|(_, piece)| {
            piece.level.is_some()
                || headings.is_empty()
                || (!may_be_list_item && !headings.contains(contents_text(&piece.text)))
        })
        .map(|(at, _)| at)
        .collect()
}

fn contents_text(text: &str) -> &str {
    text.trim_end_matches(|c: char| {
        c.is_ascii_digit() || c.is_whitespace() || matches!(c, '.' | '…' | '·')
    })
}

pub(super) fn section_len(pieces: &[Piece]) -> usize {
    let Some((first, rest)) = pieces.split_first() else {
        return 0;
    };
    let ends = |piece: &Piece| match (first.level, piece.level) {
        (Some(own), Some(next)) => next <= own,
        (Some(_), None) => false,
        (None, Some(_)) => true,
        (None, None) => match (&first.number, &piece.number) {
            (Some(own), Some(next)) => {
                let (own, next) = (own.parts(), next.parts());
                let is_list_item = next.len() == 1 && next < own;
                !next.starts_with(own) && !is_list_item
            }
            _ => false,
        },
    };
    1 + rest.iter().position(ends).unwrap_or(rest.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_at_the_start_of_a_text_is_its_number() {
        for (text, heading, paragraph) in [
            ("4.2 Payment", "4.2", "4.2"),
            ("4.2. Payment", "4.2", "4.2"),
            ("4.2) Payment", "4.2", "4.2"),
            ("4.2\u{a0}Payment", "4.2", "4.2"),
            ("02.10 Payment", "2.10", "2.10"),
            ("SECTION 4.2 Payment", "4.2", ""),
            ("Clause 4.2: Payment", "4.2", "4.2"),
            ("§ 7 Haftung", "7", ""),
            ("§7. Haftung", "7", "7"),
            ("4. Payment", "4", "4"),
            ("4 Payment", "4", ""),
            ("4.2 支払い", "4.2", "4.2"),
            ("4.2", "4.2", ""),
            ("4.2 million people", "4.2", ""),
            ("4.2. payment", "4.2", "4.2"),
            ("1.5 mm", "1.5", ""),
            ("4.2\u{2014}Payment", "4.2", "4.2"),
            ("4.2\u{2013}Payment", "4.2", "4.2"),
            ("2020\u{2013}2021 Results", "", ""),
            ("A.1 Forms", "", ""),
            ("IV. Law", "", ""),
            ("4.2(a) Payment", "", ""),
            ("4.2a Payment", "", ""),
            ("4..2 Payment", "", ""),
            ("0.1 Payment", "", ""),
            ("1,000 People", "", ""),
            ("99999999999 Payment", "", ""),
            ("Sectional 4.2", "", ""),
            ("See 4.2 for the payment.", "", ""),
            ("", "", ""),
        ] {
            let shown = |found: Option<Clause>| found.map_or(String::new(), |c| c.to_string());
            assert_eq!(shown(heading_number(text)), heading, "{text}");
            assert_eq!(shown(paragraph_number(text)), paragraph, "{text}");
        }
    }
}
