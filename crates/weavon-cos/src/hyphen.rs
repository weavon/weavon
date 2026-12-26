use crate::tables;

#[doc(hidden)]
pub fn should_preserve_compound_hyphen(stem: &str, after: &str) -> bool {
    if stem.is_empty() {
        return false;
    }
    let core = stem.trim_start_matches(|c: char| !c.is_alphabetic());
    if core.contains(['-', '\u{2010}']) {
        return true;
    }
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

#[doc(hidden)]
pub fn should_dehyphenate_line_break(stem: &str, after: &str) -> bool {
    stem.chars().next_back().is_some_and(char::is_alphabetic)
        && after.chars().next().is_some_and(char::is_lowercase)
        && !should_preserve_compound_hyphen(stem, after)
}
