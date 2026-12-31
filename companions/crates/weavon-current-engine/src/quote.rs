//! Finds quoted text, and text that a different file wraps differently.

use std::ops::Range;

pub(crate) fn normalized_words(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub(crate) fn find_words(text: &str, words: &str) -> Option<Range<usize>> {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let last = words.len().checked_sub(1)?;
    let mut joined = String::with_capacity(text.len());
    let mut starts = Vec::new();
    let mut end = 0;
    for word in text.split_whitespace() {
        let rest = &text[end..];
        let start = end + rest.len() - rest.trim_start().len();
        if !joined.is_empty() {
            joined.push(' ');
        }
        starts.push((joined.len(), start));
        joined.push_str(word);
        end = start + word.len();
    }
    let source = |at: usize| {
        let after = starts.partition_point(|(joined, _)| *joined <= at);
        let (joined, start) = starts[after - 1];
        start + at - joined
    };
    let at = joined.find(&words)?;
    Some(source(at)..source(at + last) + 1)
}

pub(crate) fn occurrences(text: &str, find: &str) -> Vec<Range<usize>> {
    matches(text.as_bytes(), find.as_bytes())
        .into_iter()
        .map(|start| start..start + find.len())
        .filter(|range| !cuts_token(text, range.start) && !cuts_token(text, range.end))
        .collect()
}

/// Finds the start of each match in one pass, also when matches overlap, with
/// the algorithm of Knuth, Morris and Pratt.
fn matches(text: &[u8], find: &[u8]) -> Vec<usize> {
    let mut borders = vec![0; find.len()];
    let mut len = 0;
    for i in 1..find.len() {
        while len > 0 && find[i] != find[len] {
            len = borders[len - 1];
        }
        len += usize::from(find[i] == find[len]);
        borders[i] = len;
    }
    let mut found = Vec::new();
    len = 0;
    for (i, byte) in text.iter().enumerate() {
        while len > 0 && find.get(len) != Some(byte) {
            len = borders[len - 1];
        }
        len += usize::from(find.get(len) == Some(byte));
        if len > 0 && len == find.len() {
            found.push(i + 1 - len);
        }
    }
    found
}

fn cuts_token(text: &str, at: usize) -> bool {
    let mut before = text[..at].chars().rev();
    let mut after = text[at..].chars();
    let (Some(left), Some(right)) = (before.next(), after.next()) else {
        return false;
    };
    let is_point = |c: char| matches!(c, '.' | ',');
    let is_digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    (left == '\r' && right == '\n')
        || (left.is_alphanumeric() && right.is_alphanumeric())
        || (is_point(left) && right.is_ascii_digit() && is_digit(before.next()))
        || (left.is_ascii_digit() && is_point(right) && is_digit(after.next()))
}

/// Tells if `clause` has `text` between quotation marks. American drafters put
/// the point or comma of their own sentence inside the marks.
pub(crate) fn quotes(clause: &str, text: &str) -> bool {
    [('"', '"'), ('\u{201c}', '\u{201d}')]
        .iter()
        .any(|(open, close)| {
            ["", ",", ".", ";"]
                .iter()
                .any(|point| find_words(clause, &format!("{open}{text}{point}{close}")).is_some())
        })
}

pub(crate) fn quoted_texts(clause: &str) -> Vec<&str> {
    let mut texts = Vec::new();
    let mut rest = clause;
    while let Some((_, after)) = rest.split_once(['"', '\u{201c}']) {
        let Some((quoted, after)) = after.split_once(['"', '\u{201d}']) else {
            break;
        };
        texts.push(quoted);
        rest = after;
    }
    texts
}

/// Tells if `text` has a mark for a confidential value, such as `[***]`.
/// Each such mark looks the same, so it cannot show which value it hides.
pub(crate) fn has_hidden_value(text: &str) -> bool {
    text.split('[')
        .skip(1)
        .map(|inside| inside.trim_start().to_lowercase())
        .any(|inside| inside.starts_with('*') || inside.starts_with("redacted"))
}

/// Tells if `text` has the row of asterisks that stands for text that does
/// not change.
pub(crate) fn has_omission_stars(text: &str) -> bool {
    text.lines().any(|line| {
        let mut before = "";
        line.split_whitespace().any(|word| {
            let is_row = word == "*" && before == "*";
            before = word;
            is_row
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_occurrence_does_not_cut_a_word_or_a_number() {
        let starts = |text: &str, find: &str| -> Vec<usize> {
            occurrences(text, find)
                .iter()
                .map(|range| range.start)
                .collect()
        };
        assert_eq!(starts("in 115 days or 15 days", "15 days"), [15]);
        assert_eq!(starts("$1,500 and $500", "500"), [12]);
        assert_eq!(starts("$20.50, $200, $20.", "$20"), [14]);
        assert_eq!(starts("a b a b a", "a b a"), [0, 4]);
        assert_eq!(
            starts("\u{e9}t\u{e9} x \u{e9}t\u{e9}", "\u{e9}t\u{e9}"),
            [0, 8]
        );
    }

    #[test]
    fn words_match_over_line_breaks() -> Result<(), &'static str> {
        let text = "shall add \u{201c}3a  Non-Production\n  Related Work.\u{201d}";
        let range =
            find_words(text, "3a Non-Production Related Work.").ok_or("No match across lines")?;
        assert_eq!(&text[range], "3a  Non-Production\n  Related Work.");
        assert!(find_words(text, "3a NonProduction").is_none());
        assert!(find_words("ab", "a b").is_none());
        assert!(find_words(text, "").is_none());
        assert_eq!(find_words("aaa\tb", "aa b"), Some(1..5));
        assert_eq!(find_words(" \u{e9}\n\u{e9} ", "\u{e9} \u{e9}"), Some(1..6));
        Ok(())
    }

    #[test]
    fn stars_and_hidden_values_are_different() {
        assert!(has_omission_stars("(a) * * *"));
        assert!(!has_omission_stars("at most [* * ] or [***] units"));
        assert!(has_hidden_value("set at [***]"));
        assert!(has_hidden_value("[ * ]"));
        assert!(!has_hidden_value("[Reserved] * * *"));
    }

    #[test]
    fn quoted_texts_come_in_order() {
        let clause = "removing \"$35,170\" and \u{201c}$39,810\u{201d} and adding \"$36,160";
        assert_eq!(quoted_texts(clause), ["$35,170", "$39,810"]);
    }
}
