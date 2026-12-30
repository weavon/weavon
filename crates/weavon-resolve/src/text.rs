use std::ops::Range;

pub(crate) fn identifier_words(text: &str) -> Vec<String> {
    let ascii: String = text
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    split_words(&ascii)
}

pub(crate) fn split_words(text: &str) -> Vec<String> {
    let visible: Vec<char> = text.chars().filter(|c| !is_invisible(*c)).collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut possessive = false;
    let mut close = |word: &mut String, possessive: bool| {
        if !(word.is_empty() || possessive && word == "s") {
            words.push(word.clone());
        }
        word.clear();
    };
    for (index, &c) in visible.iter().enumerate() {
        if !c.is_alphanumeric() {
            close(&mut word, possessive);
            possessive = matches!(c, '\'' | '\u{2019}' | '\u{2bc}');
            continue;
        }
        let before = index.checked_sub(1).and_then(|index| visible.get(index));
        let after = visible.get(index + 1);
        if before.is_some_and(|before| starts_word(*before, c, after.copied())) {
            close(&mut word, possessive);
            possessive = false;
        }
        word.extend(fold(c));
    }
    close(&mut word, possessive);
    words
}

fn starts_word(before: char, c: char, after: Option<char>) -> bool {
    before.is_alphanumeric()
        && (before.is_numeric() != c.is_numeric()
            || before.is_lowercase() && c.is_uppercase()
            || before.is_uppercase() && c.is_uppercase() && after.is_some_and(char::is_lowercase))
}

/// Folds case, full-width forms and ligatures, and drops the marks that the
/// folding leaves.
fn fold(c: char) -> impl Iterator<Item = char> {
    let narrow = match u32::from(c) {
        code @ 0xff01..=0xff5e => char::from_u32(code - 0xfee0).unwrap_or(c),
        _ => c,
    };
    narrow
        .to_uppercase()
        .flat_map(char::to_lowercase)
        .filter(|c| !is_invisible(*c))
}

fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{300}'..='\u{36f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{feff}'
    )
}

pub(crate) fn fold_without_spaces(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !is_invisible(*c))
        .flat_map(fold)
        .collect()
}

#[inline(never)]
pub(crate) fn find(phrases: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for phrase in phrases.split('\n').filter(|p| !p.is_empty()) {
        let items: Vec<Item> = phrase.split(' ').map(Item::parse).collect();
        for start in 0..words.len() {
            if let Some(end) = match_at(&items, words, start) {
                found.push(start..end);
            }
        }
    }
    found
}

#[inline(never)]
pub(crate) fn has(phrases: &str, words: &[String]) -> bool {
    for phrase in phrases.split('\n').filter(|p| !p.is_empty()) {
        let items: Vec<Item> = phrase.split(' ').map(Item::parse).collect();
        for start in 0..words.len() {
            if match_at(&items, words, start).is_some() {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Copy)]
enum Item<'p> {
    StartOfLabel,
    EndOfLabel,
    Word { choices: &'p str, is_optional: bool },
}

impl<'p> Item<'p> {
    fn parse(item: &'p str) -> Self {
        match (item, item.strip_suffix('?')) {
            ("^", _) => Item::StartOfLabel,
            ("$", _) => Item::EndOfLabel,
            (_, Some(choices)) => Item::Word {
                choices,
                is_optional: true,
            },
            (choices, None) => Item::Word {
                choices,
                is_optional: false,
            },
        }
    }
}

fn match_at(items: &[Item], words: &[String], at: usize) -> Option<usize> {
    let Some((item, rest)) = items.split_first() else {
        return Some(at);
    };
    let (choices, is_optional) = match *item {
        Item::StartOfLabel if at == 0 => return match_at(rest, words, at),
        Item::EndOfLabel if at == words.len() => return Some(at),
        Item::StartOfLabel | Item::EndOfLabel => return None,
        Item::Word {
            choices,
            is_optional,
        } => (choices, is_optional),
    };
    let taken = words
        .get(at)
        .filter(|word| choices.split('|').any(|choice| is_choice(choice, word)))
        .and_then(|_| match_at(rest, words, at + 1));
    match taken {
        None if is_optional => match_at(rest, words, at),
        taken => taken,
    }
}

fn is_choice(choice: &str, word: &str) -> bool {
    const ANY_NUMBER: &str = "#";
    const PLURAL_ENDINGS: [&str; 2] = ["s", "es"];
    if choice == ANY_NUMBER {
        return word.bytes().all(|b| b.is_ascii_digit());
    }
    word.strip_prefix(choice)
        .is_some_and(|rest| rest.is_empty() || PLURAL_ENDINGS.contains(&rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_split_where_a_reader_splits_them() {
        for (text, words) in [
            ("TaxpayerSignature_1", "taxpayer signature 1"),
            ("SSNNumber", "ssn number"),
            ("employee\u{2019}s e-mail", "employee e mail"),
            ("sig\u{ad}na\u{200b}ture", "signature"),
            ("certi\u{fb01}cation", "certification"),
            ("\u{ff33}igned", "signed"),
            ("\u{130}nitials", "initials"),
            ("Phone's", "phone"),
            ("Schedule S", "schedule s"),
        ] {
            assert_eq!(split_words(text).join(" "), words, "{text}");
        }
    }

    #[test]
    fn identifier_words_split_at_non_ascii_characters() {
        assert_eq!(
            identifier_words("a.signature_1, é signed"),
            ["a", "signature", "1", "signed"]
        );
    }

    #[test]
    fn phrases_match_choices_options_numbers_and_ends() {
        let matches = |phrase: &str, text: &str| has(phrase, &split_words(text));
        assert!(matches("date of? birth|hire", "Your date of birth"));
        assert!(matches("date of? birth|hire", "Date hire"));
        assert!(!matches("date of? birth|hire", "Date of the birth"));
        assert!(matches("^ city $", "City."));
        assert!(!matches("^ city $", "Your city"));
        assert!(!matches("^ city $", "City, state"));
        assert!(matches("line # $", "Address line 2"));
        assert!(matches("spouse", "the spouses date"));
        assert!(matches("name 1? $", "Name"));
    }
}
