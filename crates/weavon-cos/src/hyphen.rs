use crate::tables;

#[doc(hidden)]
pub fn should_preserve_compound_hyphen(stem: &str, after: &str) -> bool {
    if stem.is_empty() {
        return false;
    }
    let word = stem.trim_start_matches(|c: char| !c.is_alphanumeric());
    if word.contains(['-', '\u{2010}']) {
        return true;
    }
    let core = word.trim_start_matches(|c: char| !c.is_alphabetic());
    let next_word: String = after
        .chars()
        .take_while(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    if next_word.len() < 2 {
        return false;
    }
    if tables::get(tables::INFLECTION_SUFFIXES)
        .split(' ')
        .any(|s| s == next_word.as_str())
    {
        return false;
    }
    let stem_lower: String = core.chars().flat_map(char::to_lowercase).collect();
    if tables::get(tables::COMPOUND_PAIRS).split(' ').any(|pair| {
        pair.split_once('-')
            .is_some_and(|(p, s)| p == stem_lower && next_word.starts_with(s))
    }) {
        return true;
    }
    if next_word.len() < 3 {
        return false;
    }
    if stem_lower == "anti" && next_word.starts_with('i') {
        return true;
    }
    if stem_lower == "user" && !matches!(next_word.as_str(), "name" | "names" | "land") {
        return true;
    }
    tables::get(tables::COMPOUND_PREFIXES)
        .split(' ')
        .any(|p| p == stem_lower.as_str())
}

/// Returns `true` if the hyphen at a line end only divides a word, as in
/// `Zanzi-` and `bar`, or in `SECRET-` and `CODE`. The hyphen of two names, as
/// in `Smith-` and `Jones`, belongs to the text.
#[doc(hidden)]
pub fn should_dehyphenate_line_break(stem: &str, after: &str) -> bool {
    let divides_capitals =
        starts_in_capitals(stem.chars().rev()) && starts_in_capitals(after.chars());
    stem.chars().next_back().is_some_and(char::is_alphabetic)
        && (divides_capitals || after.chars().next().is_some_and(char::is_lowercase))
        && !should_preserve_compound_hyphen(stem, after)
}

fn starts_in_capitals(chars: impl Iterator<Item = char>) -> bool {
    let mut word = chars.take_while(|c| c.is_alphabetic()).peekable();
    word.peek().is_some() && word.all(char::is_uppercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_end_hyphen_divides_a_word_in_capitals() {
        for (stem, after, divides) in [
            ("SECRET", "CODE", true),
            ("(\u{c9}CO", "NOMIE,", true),
            ("SECRET", "Code", false),
            ("Secret", "Code", false),
            ("Secret", "CODE", false),
            ("SELF", "MADE", false),
            ("STATE-OF", "THE", false),
            ("COVID19", "TEST", false),
            ("ROOM", "12", false),
            ("123", "45", false),
        ] {
            assert_eq!(
                should_dehyphenate_line_break(stem, after),
                divides,
                "stem={stem:?} after={after:?}"
            );
        }
    }

    #[test]
    fn numeric_prefix_compounds_preserve_line_end_hyphens() {
        for (stem, after, preserve) in [
            ("10-year", "old", true),
            ("5-a", "side", true),
            ("(10-year", "old", true),
            ("10\u{2010}year", "old", true),
            ("5\u{2010}a", "side", true),
            ("mother\u{2010}in", "law", true),
            ("-doc", "ument", false),
            ("-foo", "bar", false),
            ("doc", "ument", false),
            ("well", "known", true),
        ] {
            assert_eq!(
                should_preserve_compound_hyphen(stem, after),
                preserve,
                "stem={stem:?} after={after:?}"
            );
            assert_eq!(
                should_dehyphenate_line_break(stem, after),
                !preserve,
                "dehyphenate stem={stem:?} after={after:?}"
            );
        }
    }
}
