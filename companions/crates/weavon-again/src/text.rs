pub(crate) fn identifier_words(text: &str) -> Vec<String> {
    let ascii: String = text
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    split_words(&ascii)
}

pub(crate) fn split_words(text: &str) -> Vec<String> {
    let visible: Vec<char> = text.chars().filter(|c| !is_mark(*c)).collect();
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

fn fold(c: char) -> impl Iterator<Item = char> {
    let narrow = match u32::from(c) {
        code @ 0xff01..=0xff5e => char::from_u32(code - 0xfee0).unwrap_or(c),
        _ => c,
    };
    narrow
        .to_uppercase()
        .flat_map(char::to_lowercase)
        .filter(|c| !is_mark(*c))
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'а' | 'α' => 'a',
            'в' | 'β' => 'b',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' | 'с' | 'ϲ' => 'c',
            'ď' | 'đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'е' | 'ε' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ĥ' | 'ħ' | 'н' | 'η' => 'h',
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'і' | 'ι' | 'ϊ' | 'ί' => {
                'i'
            }
            'ĵ' | 'ј' => 'j',
            'ķ' | 'к' | 'κ' => 'k',
            'ĺ' | 'ļ' | 'ľ' | 'ł' | 'ӏ' => 'l',
            'м' | 'μ' => 'm',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'о' | 'ο' | 'ό' => {
                'o'
            }
            'р' | 'ρ' => 'p',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' | 'ѕ' => 's',
            'ţ' | 'ť' | 'ț' | 'т' | 'τ' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'υ' => 'u',
            'ν' => 'v',
            'ŵ' | 'ẁ' | 'ẃ' | 'ẅ' => 'w',
            'х' | 'χ' => 'x',
            'ý' | 'ÿ' | 'ŷ' | 'у' => 'y',
            'ź' | 'ż' | 'ž' | 'ζ' => 'z',
            _ => c,
        })
}

fn is_mark(c: char) -> bool {
    is_invisible(c)
        || matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{e0100}'..='\u{e01ef}'
            | '\u{feff}'
    )
}

pub(crate) fn visible_label(text: &str) -> String {
    text.chars()
        .filter(|c| !is_invisible(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn period_id(text: &str) -> String {
    visible_label(text)
        .chars()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn folded_words(text: &str) -> Vec<String> {
    let folded: String = text.chars().flat_map(fold).collect();
    let mut words = Vec::new();
    let mut letters = String::new();
    for token in folded
        .split(|c: char| !c.is_alphabetic())
        .filter(|s| !s.is_empty())
    {
        if token.len() == 1 {
            letters.push_str(token);
        } else {
            if !letters.is_empty() {
                words.push(std::mem::take(&mut letters));
            }
            words.push(token.to_owned());
        }
    }
    if !letters.is_empty() {
        words.push(letters);
    }
    words
}

pub(crate) fn fold_without_spaces(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(fold)
        .collect()
}

pub(crate) fn find(phrases: &[&str], words: &[String]) -> bool {
    phrases.iter().any(|phrase| {
        let items: Vec<_> = phrase.split(' ').map(Item::parse).collect();
        (0..words.len()).any(|start| match_at(&items, words, start).is_some())
    })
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
    const PLURAL_ENDINGS: [&str; 2] = ["s", "es"];
    word.strip_prefix(choice)
        .is_some_and(|rest| rest.is_empty() || PLURAL_ENDINGS.contains(&rest))
}
