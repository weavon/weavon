//! The words of a quote and of a source, and the letters that a scanner
//! confuses.

use weavon_ast::align::{SpacelessTokens, contains_spaceless_script};
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::nfc;

use super::ChangeKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Word {
    pub(super) norm: String,
    pub(super) start: usize,
    pub(super) end: usize,
}

const NEGATIONS: &[&str] = &[
    "not", "no", "nor", "never", "neither", "none", "without", "cannot", "nothing", "nobody",
    "nowhere", "except", "unless", "dont", "doesnt", "didnt", "isnt", "arent", "wasnt", "werent",
    "wont", "wouldnt", "shouldnt", "couldnt", "cant", "mustnt", "shant", "hasnt", "havent",
    "hadnt", "neednt", "nicht", "kein", "keine", "keinen", "keinem", "keiner", "ohne", "niemals",
    "nie", "pas", "jamais", "sans", "aucun", "aucune", "nunca", "ningún", "sin", "geen", "niet",
    "non", "nunquam", "нет", "не", "不", "未", "無",
];

const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "million",
    "billion",
    "half",
    "third",
    "quarter",
    "double",
    "twice",
    "once",
    "first",
    "second",
    "dozen",
];

const DUTIES: &[&str] = &[
    "may", "must", "shall", "will", "can", "should", "could", "might",
];

fn is_negation(word: &str) -> bool {
    weavon_ast::is_name!(word, in NEGATIONS)
}

/// The symbols that change the meaning of a number or a formula.
const SYMBOLS: &str =
    "<>\u{2264}\u{2265}=\u{2260}\u{B1}+\u{D7}\u{F7}\u{2248}\u{2212}$\u{20AC}\u{A3}\u{A5}%\u{2030}";

/// What a word means for a change of the quote.
pub(super) fn sense(norm: &str) -> ChangeKind {
    if is_negation(norm) {
        return ChangeKind::Negation;
    }
    let is_symbol = norm.chars().all(|c| SYMBOLS.contains(c) || c == '-');
    if is_symbol
        || norm.starts_with(|c: char| c.is_numeric())
        || weavon_ast::is_name!(norm, in NUMBER_WORDS)
    {
        return ChangeKind::Number;
    }
    ChangeKind::Word
}

/// `true` for a word that a scanner error must not explain.
fn is_protected(norm: &str) -> bool {
    sense(norm) != ChangeKind::Word || weavon_ast::is_name!(norm, in DUTIES)
}

fn is_number(norm: &str) -> bool {
    norm.bytes().any(|b| b.is_ascii_digit()) && !norm.chars().any(char::is_alphabetic)
}

fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}'
    )
}

fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36F}')
}

pub(super) fn words(text: &str, mut push: impl FnMut(Word)) {
    let mut at = 0;
    let mut before = ' ';
    while let Some(c) = text.at(at..).chars().next() {
        let next = at + c.len_utf8();
        let mut add = |norm: String, end: usize| {
            push(Word {
                norm,
                start: at,
                end,
            });
        };
        if c.is_alphanumeric() {
            let end = word_end(text, at);
            let raw = text.at(at..end);
            if contains_spaceless_script(raw) {
                let mut start = at;
                for unit in SpacelessTokens::new(raw) {
                    push(Word {
                        norm: normal(unit),
                        start,
                        end: start + unit.len(),
                    });
                    start += unit.len();
                }
            } else {
                add(normal(raw), end);
            }
            before = 'a';
            at = end;
            continue;
        }
        let digit_follows = text.at(next..).starts_with(|c: char| c.is_ascii_digit());
        match c {
            '%' => add("percent".to_owned(), next),
            '-' if digit_follows && (before.is_whitespace() || before == '(') => {
                add("-".to_owned(), next);
            }
            '\u{2212}' => add("-".to_owned(), next),
            _ if SYMBOLS.contains(c) => add(c.to_string(), next),
            _ => {}
        }
        before = c;
        at = next;
    }
}

fn word_end(text: &str, start: usize) -> usize {
    let mut end = start;
    let mut last = ' ';
    let mut rest = text.at(start..).chars();
    while let Some(c) = rest.next() {
        let next = rest.clone().next();
        let inside = c.is_alphanumeric()
            || is_mark(c)
            || is_invisible(c)
            || is_apostrophe(c)
                && last.is_alphanumeric()
                && next.is_some_and(char::is_alphanumeric)
            || last.is_ascii_digit()
                && matches!(c, '.' | ',' | '\u{A0}' | '\u{2009}' | '\u{202F}')
                && next.is_some_and(|c| c.is_ascii_digit());
        if !inside {
            break;
        }
        end += c.len_utf8();
        last = c;
    }
    end
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{2BC}')
}

/// The lower-case form with no invisible characters, no ligatures, no
/// apostrophes, and no comma or space before the last three digits of a
/// group.
fn normal(raw: &str) -> String {
    let starts_number = raw.starts_with(|c: char| c.is_ascii_digit());
    let mut out = String::with_capacity(raw.len());
    for (at, c) in raw.char_indices() {
        let after = raw.at(at + c.len_utf8()..);
        let groups = || after.bytes().take_while(u8::is_ascii_digit).count() == 3;
        match c {
            _ if is_invisible(c) || is_apostrophe(c) => {}
            ',' | '\u{A0}' | '\u{2009}' | '\u{202F}' if starts_number && groups() => {}
            '\u{A0}' | '\u{2009}' | '\u{202F}' => out.push(' '),
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            _ => out.extend(c.to_lowercase()),
        }
    }
    nfc(&out).into_owned()
}

/// Letter shapes that a scanner takes for each other, at any place of a
/// word.
const STRONG: [[[u8; 2]; 2]; 7] = [
    [*b" 0", *b" o"],
    [*b" 1", *b" l"],
    [*b" 1", *b" i"],
    [*b" 5", *b" s"],
    [*b" 8", *b" b"],
    [*b"rn", *b" m"],
    [*b"vv", *b" w"],
];

/// Letter shapes that also make other true words, for example `fail` and
/// `fall`. They count only in a long word, and not at its start.
const WEAK: [[[u8; 2]; 2]; 14] = [
    [*b" l", *b" i"],
    [*b" t", *b" l"],
    [*b" t", *b" f"],
    [*b" t", *b" i"],
    [*b" c", *b" e"],
    [*b" c", *b" o"],
    [*b" u", *b" n"],
    [*b" h", *b" b"],
    [*b" h", *b" n"],
    [*b" v", *b" y"],
    [*b" g", *b" q"],
    [*b"cl", *b" d"],
    [*b"ri", *b" n"],
    [*b"li", *b" h"],
];

const LONG_WORD: usize = 5;

/// A fast check that two words can differ by scanner errors only. One error
/// changes at most two letters at one place.
fn may_drift(a: &str, b: &str) -> bool {
    let longest = a.len().max(b.len());
    if longest < 8 {
        let head = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y);
        let tail = a
            .bytes()
            .rev()
            .zip(b.bytes().rev())
            .take_while(|(x, y)| x == y);
        return head.count() + tail.count() + 2 >= longest;
    }
    let letters = |word: &str| word.bytes().fold(0u64, |set, b| set | 1 << (b % 64));
    let (a, b) = (letters(a), letters(b));
    (a & b).count_ones() * 2 >= a.count_ones().max(b.count_ones())
}

/// The number of scanner errors between a word of the quote and a word of
/// the source. `None` means that they are different words.
pub(super) fn drift(quote: &str, source: &str) -> Option<u32> {
    if quote.len().abs_diff(source.len()) > 4 || !may_drift(quote, source) {
        return None;
    }
    let (a, b): (Vec<char>, Vec<char>) = (quote.chars().collect(), source.chars().collect());
    let scanned = mixes(quote) || mixes(source);
    if a.len().abs_diff(b.len()) > 2 || is_protected(quote) && !scanned {
        return None;
    }
    let longest = a.len().max(b.len());
    let most = 1 + longest as u32 / 8;
    let find = |table: &[[[u8; 2]; 2]], i: usize, j: usize| -> Option<(usize, usize)> {
        let ends = |word: &[char], end: usize, part: &[u8]| {
            let start = end.checked_sub(part.len());
            start.is_some_and(|start| {
                let letters = word.at(start..end).iter().copied();
                letters.eq(part.iter().copied().map(char::from))
            })
        };
        table.iter().find_map(|pair| {
            let [x, y] = pair.each_ref().map(|shape| shape.trim_ascii_start());
            if ends(&a, i, x) && ends(&b, j, y) {
                Some((x.len(), y.len()))
            } else if ends(&a, i, y) && ends(&b, j, x) {
                Some((y.len(), x.len()))
            } else {
                None
            }
        })
    };
    let width = b.len() + 1;
    let far = most + 1;
    let mut cost = vec![far; (a.len() + 1) * width];
    *cost.at_mut(0) = 0;
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let from = |di: usize, dj: usize| cost.copy_at((i - di) * width + j - dj);
            let mut best = far;
            if a.at(i - 1) == b.at(j - 1) {
                best = from(1, 1);
            }
            let before = (i.saturating_sub(2)..=i)
                .flat_map(|i| cost.at(i * width + j.saturating_sub(2)..=i * width + j));
            if before.min().is_none_or(|cost| *cost >= most) {
                *cost.at_mut(i * width + j) = best;
                continue;
            }
            if let Some((x, y)) = find(&STRONG, i, j) {
                best = best.min(from(x, y) + 1);
            }
            let first = i.min(j) == 1;
            if first && find(&[[*b" l", *b" i"]], i, j).is_some() {
                best = best.min(from(1, 1) + 1);
            }
            if longest >= LONG_WORD
                && let Some((x, y)) = find(&WEAK, i, j)
                && i > x
                && j > y
            {
                best = best.min(from(x, y) + 1);
            }
            // A scanner can lose one of two equal letters.
            let doubled =
                |word: &[char], end: usize| end >= 2 && word.at(end - 1) == word.at(end - 2);
            if longest > LONG_WORD && doubled(&a, i) && !doubled(&b, j) {
                best = best.min(from(1, 0) + 1);
            }
            if longest > LONG_WORD && doubled(&b, j) && !doubled(&a, i) {
                best = best.min(from(0, 1) + 1);
            }
            *cost.at_mut(i * width + j) = best.min(far);
        }
    }
    let total = cost.copy_at(cost.len() - 1);
    (total <= most && total > 0).then_some(total)
}

/// `true` for a word such as `l00` with letters and digits.
pub(super) fn mixes(norm: &str) -> bool {
    norm.chars().any(|c| c.is_ascii_digit()) && norm.chars().any(char::is_alphabetic)
}

/// `true` when two parts are one word that a space or a hyphen splits, as in
/// `agree-` and `ment`.
pub(super) fn is_split(first: &str, second: &str, whole: &str) -> bool {
    if whole.len() != first.len() + second.len()
        || !whole.starts_with(first)
        || !whole.ends_with(second)
        || is_number(whole)
    {
        return false;
    }
    whole == "cannot" || !is_negation(first) && !is_negation(second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norms(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        words(text, |word| out.push(word.norm));
        out
    }

    #[test]
    fn words_have_one_form() {
        let cases: [(&str, &[&str]); 12] = [
            ("The Buyer\u{2019}s cost.", &["the", "buyers", "cost"]),
            ("EUR 1,250,000.50", &["eur", "1250000.50"]),
            ("1\u{A0}000 units", &["1000", "units"]),
            ("1.000 or 1,5", &["1.000", "or", "1,5"]),
            ("5% (p < 0.05)", &["5", "percent", "p", "<", "0.05"]),
            ("from -5 to \u{2212}7", &["from", "-", "5", "to", "-", "7"]),
            ("2024-05-06", &["2024", "05", "06"]),
            ("e\u{FB03}cient", &["efficient"]),
            ("agree\u{AD}ment", &["agreement"]),
            ("don\u{2019}t", &["dont"]),
            ("第三条", &["第", "三", "条"]),
            ("cafe\u{301}", &["caf\u{E9}"]),
        ];
        for (text, expected) in cases {
            assert_eq!(norms(text), expected, "{text}");
        }
    }

    #[test]
    fn only_scanner_errors_are_drift() {
        for (quote, source) in [
            ("agreernent", "agreement"),
            ("c0ntract", "contract"),
            ("l00", "100"),
            ("100", "1o0"),
            ("lf", "if"),
            ("notiee", "notice"),
            ("deliverv", "delivery"),
            ("agrement", "agreement"),
            ("liabiiity", "liability"),
            ("rnaintenanee", "maintenance"),
        ] {
            assert!(drift(quote, source).is_some(), "{quote}");
        }
        for (quote, source) in [
            ("100", "108"),
            ("not", "now"),
            ("thirty", "thirteen"),
            ("legal", "illegal"),
            ("typical", "atypical"),
            ("licensee", "licensor"),
            ("employer", "employee"),
            ("consent", "content"),
            ("accept", "except"),
            ("fail", "fall"),
            ("may", "must"),
            ("increase", "decrease"),
            ("offer", "otter"),
            ("causal", "casual"),
        ] {
            assert_eq!(drift(quote, source), None, "{quote} {source}");
        }
    }

    #[test]
    fn a_split_word_is_one_word() {
        assert!(is_split("agree", "ment", "agreement"));
        assert!(is_split("can", "not", "cannot"));
        assert!(!is_split("not", "able", "notable"));
        assert!(!is_split("1", "5", "15"));
    }
}
