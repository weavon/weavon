//! Labels and words.

/// Splits a text into lower-case words. `%`, `=` and currency signs are words
/// of their own, and a footnote digit at the end of a word is removed.
pub(crate) fn words(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
            continue;
        }
        push_word(&mut found, &mut word);
        if matches!(c, '%' | '=' | '$' | '£' | '€' | '¥' | '₹' | '₩') {
            found.push(c.to_string());
        }
    }
    push_word(&mut found, &mut word);
    found
}

fn push_word(found: &mut Vec<String>, word: &mut String) {
    if word.is_empty() {
        return;
    }
    let stem = word.trim_end_matches(|c: char| c.is_numeric());
    let is_noted = stem.chars().count() >= 3 && word.chars().count() - stem.chars().count() <= 2;
    let stem = if is_noted { stem } else { word.as_str() };
    found.push(stem.to_owned());
    word.clear();
}

/// Whether `word` is one of the space-separated tokens in `list`.
pub(crate) fn in_list(list: &str, word: &str) -> bool {
    list.split(' ').any(|item| item == word)
}

/// Whether one of `words` is in the space-separated `list`.
#[inline(never)]
pub(crate) fn has_any(words: &[String], list: &str) -> bool {
    words.iter().any(|word| in_list(list, word))
}

/// Where `phrase` starts in `words`, as word positions.
pub(crate) fn find_phrase<T: AsRef<str>>(words: &[String], phrase: &[T]) -> Vec<usize> {
    if phrase.is_empty() || phrase.len() > words.len() {
        return Vec::new();
    }
    words
        .windows(phrase.len())
        .enumerate()
        .filter(|(_, window)| {
            window
                .iter()
                .zip(phrase)
                .all(|(word, part)| word == part.as_ref())
        })
        .map(|(start, _)| start)
        .collect()
}

/// Whether `words` holds one of the `|`-separated phrases (each space-separated).
#[inline(never)]
pub(crate) fn has_phrase(words: &[String], phrases: &str) -> bool {
    phrases.split('|').any(|phrase| {
        let len = phrase.split(' ').count();
        if len == 0 || len > words.len() {
            return false;
        }
        words
            .windows(len)
            .any(|window| window.iter().zip(phrase.split(' ')).all(|(w, p)| w == p))
    })
}

/// A row label without its dot leaders and footnote marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Label {
    pub(crate) text: String,
    pub(crate) words: Vec<String>,
    pub(crate) footnotes: Vec<String>,
}

impl Label {
    pub(crate) fn parse(raw: &str) -> Self {
        let unled = strip_leader(raw.trim());
        let (text, footnotes) = split_footnotes(unled);
        Self {
            text: text.to_owned(),
            words: words(text),
            footnotes,
        }
    }
}

fn strip_leader(text: &str) -> &str {
    let stem = text.trim_end_matches(['.', ' ', '…', '·', '_']);
    let tail = text.get(stem.len()..).unwrap_or_default();
    let dots = tail.chars().filter(|c| *c != ' ').count();
    if dots >= 2 || tail.contains('…') {
        stem
    } else {
        text
    }
}

/// Splits `home1, 3` into `home` and its footnotes `1` and `3`, and
/// `Importers 8/` into `Importers` and `8`.
fn split_footnotes(text: &str) -> (&str, Vec<String>) {
    if let Some((stem, mark)) = text
        .strip_suffix('/')
        .and_then(|text| text.rsplit_once(' '))
    {
        let is_mark =
            (1..=2).contains(&mark.len()) && mark.bytes().all(|byte| byte.is_ascii_digit());
        if is_mark {
            return (stem.trim_end(), vec![mark.to_owned()]);
        }
    }
    let stem = text.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, ',' | ' '));
    let tail = text.get(stem.len()..).unwrap_or_default();
    let marks: Vec<String> = tail.split(',').map(|mark| mark.trim().to_owned()).collect();
    let is_glued = tail.starts_with(|c: char| c.is_ascii_digit())
        && stem.ends_with(|c: char| c.is_alphabetic() || c == ')')
        && marks.iter().all(|mark| (1..=2).contains(&mark.len()));
    if is_glued {
        (stem, marks)
    } else {
        (text, Vec::new())
    }
}
