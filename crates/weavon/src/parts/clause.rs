//! The numbers of headings and clauses, by rules 14 to 18 of ADR 0002.

use std::collections::HashMap;
use std::num::NonZeroU32;

use weavon_core::locator::Clause;

use super::Piece;

const KEYWORDS: [&str; 5] = ["section", "clause", "article", "chapter", "§"];
const MARKS: [char; 3] = ['.', ')', ':'];

pub(super) struct Number {
    pub(super) clause: Clause,
    can_be_body_text: bool,
}

impl Number {
    pub(super) fn of_heading(text: &str) -> Option<Self> {
        let (clause, _) = number(without_keyword(text).unwrap_or(text))?;
        Some(Number {
            clause,
            can_be_body_text: false,
        })
    }

    pub(super) fn of_paragraph(text: &str) -> Option<Self> {
        let named = without_keyword(text);
        let (clause, rest) = number(named.unwrap_or(text))?;
        let can_be_body_text = !rest.starts_with(MARKS);
        let title = rest.chars().find(|c| c.is_alphabetic())?;
        let is_reference = named.is_some();
        let is_count = clause.parts().len() == 1;
        let is_quantity = title.is_lowercase();
        let is_clause = !(can_be_body_text && (is_reference || is_count || is_quantity));
        (is_clause && !is_contents_line(rest)).then_some(Number {
            clause,
            can_be_body_text,
        })
    }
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
    let after = rest.trim_start_matches(MARKS);
    let has_dash = after
        .strip_prefix(['\u{2013}', '\u{2014}'])
        .is_some_and(|title| !title.starts_with(|c: char| c.is_ascii_digit()));
    if !(after.is_empty() || after.starts_with(char::is_whitespace) || has_dash) {
        return None;
    }
    let parts: Option<Vec<NonZeroU32>> = digits.split('.').map(|part| part.parse().ok()).collect();
    Some((Clause::new(parts?)?, rest))
}

fn is_contents_line(text: &str) -> bool {
    let is_page = |c: char| c.is_ascii_digit() || "ivxlcdmIVXLCDM".contains(c);
    let title = text.trim_end().trim_end_matches(is_page);
    let leader = title
        .chars()
        .rev()
        .filter(|c| !c.is_whitespace())
        .take_while(|c| matches!(c, '.' | '…' | '·'))
        .map(|c| if c == '…' { 3 } else { 1 })
        .sum::<usize>();
    title.len() < text.trim_end().len() && leader >= 3
}

#[derive(Default)]
struct Chapter {
    first: Option<Clause>,
    has_two_numbers: bool,
    heading_depth: usize,
}

impl Chapter {
    fn numbers_its_paragraphs_at(&self, depth: usize) -> bool {
        self.has_two_numbers && depth > self.heading_depth
    }
}

pub(super) fn drop_numbers_of_body_text(pieces: &mut [Piece]) {
    if pieces.iter().all(|piece| piece.level.is_none()) {
        return;
    }
    let mut chapters: HashMap<NonZeroU32, Chapter> = HashMap::new();
    for piece in &*pieces {
        let Some(Number { clause, .. }) = &piece.number else {
            continue;
        };
        let chapter = chapters.entry(clause.parts()[0]).or_default();
        chapter.has_two_numbers |= chapter.first.get_or_insert_with(|| clause.clone()) != clause;
        if piece.level.is_some() {
            chapter.heading_depth = chapter.heading_depth.max(clause.parts().len());
        }
    }
    for piece in pieces {
        piece.number.take_if(|number| {
            let parts = number.clause.parts();
            number.can_be_body_text && !chapters[&parts[0]].numbers_its_paragraphs_at(parts.len())
        });
    }
}

pub(super) fn headings_or_else_paragraphs(pieces: &[Piece], clause: &Clause) -> Vec<usize> {
    let (headings, paragraphs): (Vec<usize>, Vec<usize>) = (0..pieces.len())
        .filter(|&at| parts(&pieces[at]) == Some(clause.parts()))
        .partition(|&at| pieces[at].level.is_some());
    if headings.is_empty() {
        paragraphs
    } else {
        headings
    }
}

fn parts(piece: &Piece) -> Option<&[NonZeroU32]> {
    piece.number.as_ref().map(|number| number.clause.parts())
}

pub(super) fn section_len(pieces: &[Piece]) -> usize {
    let Some((first, rest)) = pieces.split_first() else {
        return 0;
    };
    if let Some(own) = first.level {
        let ends = |piece: &Piece| piece.level.is_some_and(|next| next <= own);
        return 1 + rest.iter().position(ends).unwrap_or(rest.len());
    }
    let own = parts(first).unwrap_or_default();
    let mut last_item = 0;
    for (len, piece) in (1..).zip(rest) {
        if piece.level.is_some() {
            return len;
        }
        let Some(next) = parts(piece) else {
            continue;
        };
        if let [item] = next {
            let continues_list = own.len() > 1
                && item.get() - 1 == last_item
                && !pieces[len + 1..]
                    .iter()
                    .find_map(parts)
                    .is_some_and(|after| after.len() > 1 && after.starts_with(next));
            if next < own || continues_list {
                last_item = item.get();
                continue;
            }
        }
        if !next.starts_with(own) {
            return len;
        }
    }
    pieces.len()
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
            let shown = |found: Option<Number>| {
                found.map_or(String::new(), |number| number.clause.to_string())
            };
            assert_eq!(shown(Number::of_heading(text)), heading, "{text}");
            assert_eq!(shown(Number::of_paragraph(text)), paragraph, "{text}");
        }
    }
}
