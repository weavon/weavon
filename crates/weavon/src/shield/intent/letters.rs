use std::ops::Range;

use super::Lexicon;
use crate::shield::unicode;

pub(super) fn is_separator(c: char) -> bool {
    matches!(c, '-' | '_' | '.' | '*' | '|' | '~' | '\u{B7}' | '\u{2022}')
}

/// Joins `I g n o r e`, `i.g.n.o.r.e` and `ig-nore` into `Ignore` and
/// `ignore`.
pub(super) fn joined(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut letter = false;
    for word in text.split_whitespace() {
        let word = word.replace(|c| is_separator(c) || unicode::is_invisible(c), "");
        if word.is_empty() {
            continue;
        }
        let single = word.chars().nth(1).is_none();
        if !(single && letter) && !out.is_empty() {
            out.push(' ');
        }
        letter = single;
        out.push_str(&word);
    }
    out
}

/// The fewest parts of a run that `letter_runs` joins.
const RUN_PARTS: usize = 4;
/// The most letters of a part that a line break splits from a run.
const LINE_PART_LETTERS: usize = 3;

pub(super) fn letter_runs(lexicon: &Lexicon, text: &str) -> Option<String> {
    let mut parts: Vec<Range<usize>> = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices() {
        match (c.is_alphabetic(), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                parts.push(from..at);
                start = None;
            }
            _ => {}
        }
    }
    parts.extend(start.map(|from| from..text.len()));
    let letters = |part: &Range<usize>| text.get(part.clone()).unwrap_or_default();
    let joins = |left: &Range<usize>, right: &Range<usize>| {
        let gap = text.get(left.end..right.start).unwrap_or_default();
        let (left, right) = (
            letters(left).chars().count(),
            letters(right).chars().count(),
        );
        gap.chars().all(|c| c.is_whitespace() || is_separator(c))
            && ((left == 1 && right == 1)
                || (gap.contains('\n') && left <= LINE_PART_LETTERS && right <= LINE_PART_LETTERS))
    };
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut index = 0;
    while index < parts.len() {
        let mut end = index + 1;
        while parts
            .get(end - 1..=end)
            .is_some_and(|pair| joins(&pair[0], &pair[1]))
        {
            end += 1;
        }
        if let Some(run) = parts.get(index..end).filter(|run| run.len() >= RUN_PARTS)
            && let (Some(first), Some(last)) = (run.first(), run.last())
        {
            out.push_str(text.get(copied..first.start).unwrap_or_default());
            let joined: String = run.iter().map(letters).collect();
            out.push_str(&lexicon.split_words(&joined.to_lowercase()));
            copied = last.end;
        }
        index = end;
    }
    (copied > 0).then(|| out + text.get(copied..).unwrap_or_default())
}
