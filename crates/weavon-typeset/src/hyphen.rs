//! Language-aware Liang/Knuth pattern hyphenation.
//!
//! The pattern table (`LANGUAGES`) holds 11 audited, strictly permissive
//! languages from `hyphenation/tex-hyphen` (MIT, BSD-3-Clause, or Kuiken/Knuth
//! all-permissive notice). `build.rs` packs it.
//! The layout unpacks the trie of a language on first use.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::OnceLock;

use trie::{BORDER, LETTERS, MIN_BEFORE_BREAK, NO_LETTER, Trie, Unpacker};

pub(crate) mod trie;

/// One language, in the order of [`HyphenLang`].
struct Language {
    right_min: u8,
    /// The letters with the numbers from 27. The numbers 1 to 26 are `a` to `z`.
    others: &'static str,
    /// The number of bits in a slot number of the model of the packed trie.
    size: u32,
    data: Range<usize>,
}

include!(concat!(env!("OUT_DIR"), "/patterns.rs"));

const PATTERNS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/patterns.bin"));

/// Minimum core alphabetic character count before automatic hyphenation runs.
const MIN_WORD_CHARS: usize = 5;

/// Maximum core alphabetic character count for automatic hyphenation (guards
/// against adversarial megabyte tokens).
const MAX_WORD_CHARS: usize = 128;

/// How the layout inserts discretionary hyphens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hyphens {
    /// Disable automatic hyphenation and soft-hyphen breaks.
    None,
    /// Break only at explicit soft hyphens (`U+00AD`).
    Manual,
    /// Automatic language-aware Liang/Knuth hyphenation plus soft hyphens.
    #[default]
    Auto,
}

impl Hyphens {
    /// Parses a CSS `hyphens` value (`none`, `manual`, `auto`) or a boolean
    /// metadata value (`true`, `false`, `yes`, `no`, `on`, `off`).
    pub(crate) fn parse(value: &str) -> Option<Self> {
        weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
            "none" | "false" | "no" | "off" | "0" => Some(Self::None),
            "manual" => Some(Self::Manual),
            "auto" | "true" | "yes" | "on" | "1" => Some(Self::Auto),
            _ => None,
        }
    }
}

/// Supported hyphenation languages with verified permissive pattern data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HyphenLang {
    /// American English (`en-US`, default for `en`).
    EnUs = 0,
    /// British English (`en-GB`, `en-AU`, `en-NZ`, `en-IE`, `en-ZA`, `en-IN`).
    EnGb = 1,
    /// German reformed orthography (`de`, `de-DE`, `de-AT`, `de-CH`).
    De = 2,
    /// French (`fr`, `fr-FR`, `fr-CA`, `fr-BE`, `fr-CH`).
    Fr = 3,
    /// Spanish (`es`, `es-ES`, `es-MX`, ...).
    Es = 4,
    /// Italian (`it`, `it-IT`, ...).
    It = 5,
    /// Portuguese (`pt`, `pt-BR`, `pt-PT`).
    Pt = 6,
    /// Dutch (`nl`, `nl-NL`, `nl-BE`).
    Nl = 7,
    /// Polish (`pl`, `pl-PL`).
    Pl = 8,
    /// Danish (`da`, `da-DK`).
    Da = 9,
    /// Latin (`la`).
    La = 10,
}

impl HyphenLang {
    /// Maps a BCP-47 language tag (such as `en`, `en-US`, `en_GB`, `de-DE`,
    /// `fr-CA`) to a supported hyphenation table, or `None` if unsupported.
    pub fn from_bcp47(tag: &str) -> Option<Self> {
        let normalized = tag.trim().to_ascii_lowercase().replace('_', "-");
        let mut parts = normalized.split('-').filter(|p| !p.is_empty());
        let primary = parts.next()?;
        weavon_ast::match_name! { primary,
            "en" => {
                for subtag in parts {
                    if weavon_ast::is_name!(subtag, "gb" | "uk" | "au" | "nz" | "ie" | "za" | "in") {
                        return Some(Self::EnGb);
                    }
                    if matches!(subtag, "us" | "ca") {
                        return Some(Self::EnUs);
                    }
                }
                Some(Self::EnUs)
            },
            "de" => Some(Self::De),
            "fr" => Some(Self::Fr),
            "es" => Some(Self::Es),
            "it" => Some(Self::It),
            "pt" => Some(Self::Pt),
            "nl" => Some(Self::Nl),
            "pl" => Some(Self::Pl),
            "da" => Some(Self::Da),
            "la" => Some(Self::La),
            _ => None,
        }
    }
}

/// The unpacked hyphenation patterns of one language.
pub(crate) struct HyphenTable {
    trie: Trie,
    others: &'static str,
    right_min: usize,
}

/// Returns the hyphenation table for `lang` and unpacks it on first use.
pub(crate) fn table(lang: HyphenLang) -> Option<&'static HyphenTable> {
    static TABLES: [OnceLock<Option<HyphenTable>>; LANGUAGES.len()] =
        [const { OnceLock::new() }; LANGUAGES.len()];
    let load = || {
        let language = LANGUAGES.into_iter().nth(lang as usize)?;
        let data = Unpacker::new(PATTERNS.get(language.data)?);
        let letters = LETTERS + language.others.chars().count() as u8;
        Some(HyphenTable {
            trie: trie::code(data, letters, language.size).0,
            others: language.others,
            right_min: language.right_min.into(),
        })
    };
    TABLES.get(lang as usize)?.get_or_init(load).as_ref()
}

/// Strips soft hyphens (`U+00AD`) from `text` and returns the clean string
/// along with the byte offsets in the clean string where soft hyphens occurred.
pub(crate) fn strip_soft_hyphens(text: &str) -> (Cow<'_, str>, Vec<usize>) {
    if text.is_ascii() || !text.contains('\u{00AD}') {
        return (Cow::Borrowed(text), Vec::new());
    }
    let mut clean = String::with_capacity(text.len());
    let mut offsets = Vec::new();
    for ch in text.chars() {
        if ch == '\u{00AD}' {
            let pos = clean.len();
            if pos > 0 && offsets.last().copied() != Some(pos) {
                offsets.push(pos);
            }
        } else {
            clean.push(ch);
        }
    }
    while offsets.last().copied() == Some(clean.len()) {
        offsets.pop();
    }
    (Cow::Owned(clean), offsets)
}

#[derive(Clone, Default)]
pub(crate) struct WordBreaks {
    words: Vec<KnownWord>,
}

#[derive(Clone, Default)]
struct KnownWord {
    word: WordKey,
    lang: Option<HyphenLang>,
    breaks: u32,
}

type WordKey = [u64; 3];

impl WordBreaks {
    const BITS: u32 = 11;
    const WAYS: usize = 4;

    pub(crate) fn find(&mut self, token: &str, lang: HyphenLang, breaks: &mut Vec<usize>) {
        breaks.clear();
        let Some(core) = hyphenated_part(token) else {
            return;
        };
        let word = token.get(core.clone()).unwrap_or_default();
        if word.len() < MIN_WORD_CHARS {
            return;
        }
        let compute = || table(lang).map_or_else(Vec::new, |table| table.hyphenate_word(word));
        let Some(word) = word_key(word) else {
            breaks.extend(compute().iter().map(|offset| core.start + offset));
            return;
        };
        let set = self.set(word);
        let known = |known: &KnownWord| known.lang == Some(lang) && known.word == word;
        let place = set.iter().position(known).unwrap_or_else(|| {
            let last = set.len() - 1;
            set[last] = KnownWord {
                word,
                lang: Some(lang),
                breaks: compute().iter().fold(0, |bits, offset| bits | 1 << offset),
            };
            last
        });
        set[..=place].rotate_right(1);
        let mut bits = set[0].breaks;
        while bits != 0 {
            breaks.push(core.start + bits.trailing_zeros() as usize);
            bits &= bits - 1;
        }
    }

    fn set(&mut self, word: WordKey) -> &mut [KnownWord] {
        if self.words.is_empty() {
            self.words = vec![KnownWord::default(); Self::WAYS << Self::BITS];
        }
        let hash = word.iter().fold(0u64, |hash, part| {
            (hash.rotate_left(29) ^ part).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        }) >> (u64::BITS - Self::BITS);
        let start = hash as usize * Self::WAYS;
        &mut self.words[start..start + Self::WAYS]
    }
}

fn word_key(word: &str) -> Option<WordKey> {
    let mut key = [0; 24];
    key.get_mut(..word.len())?.copy_from_slice(word.as_bytes());
    let (parts, _) = key.as_chunks();
    let mut out = WordKey::default();
    for (out, part) in out.iter_mut().zip(parts) {
        *out = u64::from_le_bytes(*part);
    }
    Some(out)
}

/// Returns the part of `token` between its first and its last letter. Returns
/// `None` for a URL, an email address, a path, an identifier or a token with a
/// digit.
fn hyphenated_part(token: &str) -> Option<Range<usize>> {
    if token.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return Some(0..token.len());
    }
    let mut part: Option<Range<usize>> = None;
    for (at, c) in token.char_indices() {
        if c.is_alphabetic() {
            part = Some(part.map_or(at, |part| part.start)..at + c.len_utf8());
        } else if matches!(c, '@' | '/' | '\\' | '_' | ':') || c.is_numeric() {
            return None;
        }
    }
    part.filter(|_| !token.contains("www."))
}

/// Computes discretionary hyphenation byte offsets for a single clean word
/// token (with `U+00AD` already stripped and any explicit soft-hyphen offsets
/// supplied in `soft_offsets`).
///
/// Returns sorted, unique byte offsets into `word` where a discretionary `-`
/// may be inserted on a line break.
pub(crate) fn opportunities(
    word: &str,
    soft_offsets: &[usize],
    lang: Option<HyphenLang>,
    mode: Hyphens,
) -> Vec<usize> {
    match mode {
        Hyphens::None => Vec::new(),
        Hyphens::Manual => soft_offsets
            .iter()
            .copied()
            .filter(|&o| o > 0 && o < word.len() && word.is_char_boundary(o))
            .collect(),
        Hyphens::Auto => {
            if !soft_offsets.is_empty() {
                return soft_offsets
                    .iter()
                    .copied()
                    .filter(|&o| o > 0 && o < word.len() && word.is_char_boundary(o))
                    .collect();
            }
            let Some(lang) = lang else {
                return Vec::new();
            };
            let Some(tbl) = table(lang) else {
                return Vec::new();
            };
            tbl.hyphenate_token(word)
        }
    }
}

impl HyphenTable {
    /// Returns byte offsets inside `token` (which may have leading or trailing
    /// punctuation) where automatic hyphenation is permitted.
    fn hyphenate_token(&self, token: &str) -> Vec<usize> {
        let Some(part) = hyphenated_part(token) else {
            return Vec::new();
        };
        let mut breaks = self.hyphenate_word(token.get(part.clone()).unwrap_or_default());
        for offset in &mut breaks {
            *offset += part.start;
        }
        breaks
    }

    /// Returns the byte offsets inside `core` where automatic hyphenation is
    /// permitted.
    fn hyphenate_word(&self, core: &str) -> Vec<usize> {
        // Core must be strictly alphabetic (no internal hyphens, apostrophes,
        // dots, or symbols; compound hyphenated words already break at `-`).
        let mut char_starts: Vec<usize> = Vec::with_capacity(core.len());
        let mut letters: Vec<u8> = Vec::with_capacity(core.len() + 2);
        let mut has_lowercase = false;
        letters.push(BORDER);
        for (offset, ch) in core.char_indices() {
            if !ch.is_alphabetic() {
                return Vec::new();
            }
            has_lowercase |= ch.is_lowercase();
            let mut lc = ch.to_lowercase();
            // Skip words whose case folding changes character count (e.g. U+0130).
            let (Some(first), None) = (lc.next(), lc.next()) else {
                return Vec::new();
            };
            char_starts.push(offset);
            letters.push(self.number(first));
        }
        letters.push(BORDER);
        let word_len = char_starts.len();
        if !has_lowercase || !(MIN_WORD_CHARS..=MAX_WORD_CHARS).contains(&word_len) {
            return Vec::new();
        }

        // Standard Liang algorithm over `.word.`. The border before the word
        // moves each place by one.
        let mut levels = vec![0u8; letters.len()];
        self.trie.raise_levels(&letters, &mut levels);
        let mut out = Vec::new();
        let end = word_len.saturating_sub(self.right_min.saturating_sub(1));
        for (at, &start) in char_starts
            .iter()
            .enumerate()
            .take(end)
            .skip(MIN_BEFORE_BREAK)
        {
            if levels.get(at + 1).is_some_and(|level| level % 2 == 1) {
                out.push(start);
            }
        }
        out
    }

    /// The number of a letter in the patterns. A letter that no pattern has
    /// gets a number that is in no node.
    fn number(&self, letter: char) -> u8 {
        match letter {
            'a'..='z' => letter as u8 - b'a' + 1,
            _ => {
                let mut others = self.others.chars();
                let at = others.position(|other| other == letter);
                at.map_or(NO_LETTER, |at| LETTERS + at as u8)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::Read as _;

    use super::*;

    const ALL: [HyphenLang; LANGUAGES.len()] = [
        HyphenLang::EnUs,
        HyphenLang::EnGb,
        HyphenLang::De,
        HyphenLang::Fr,
        HyphenLang::Es,
        HyphenLang::It,
        HyphenLang::Pt,
        HyphenLang::Nl,
        HyphenLang::Pl,
        HyphenLang::Da,
        HyphenLang::La,
    ];

    /// A search in the source patterns, without a trie.
    struct Source {
        code: String,
        right_min: usize,
        patterns: HashMap<String, Vec<u8>>,
        exceptions: HashMap<String, Vec<usize>>,
    }

    impl Source {
        fn all() -> Vec<Self> {
            let file = include_bytes!("hyphen_data/patterns.bin");
            let entries = file[8..].as_chunks::<20>().0.iter();
            entries
                .take(file[5].into())
                .map(|entry| {
                    let number =
                        |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap());
                    let (start, len) = (number(12) as usize, number(16) as usize);
                    let mut raw = Vec::new();
                    flate2::read::ZlibDecoder::new(&file[start..start + len])
                        .read_to_end(&mut raw)
                        .unwrap();
                    let code = String::from_utf8(entry[..8].to_vec()).unwrap();
                    assert_eq!(entry[8], 2);
                    Self::new(code, entry[9].into(), &raw)
                })
                .collect()
        }

        fn new(code: String, right_min: usize, raw: &[u8]) -> Self {
            let mut source = Self {
                code,
                right_min,
                patterns: HashMap::new(),
                exceptions: HashMap::new(),
            };
            let mut rest = raw;
            let mut pattern = Vec::new();
            while rest[0] != 255 {
                let end = rest[1..].iter().position(|&byte| byte == 0).unwrap() + 1;
                pattern.truncate(rest[0].into());
                pattern.extend_from_slice(&rest[1..end]);
                rest = &rest[end + 1..];
                let mut letters = String::new();
                let mut levels = vec![0];
                for c in std::str::from_utf8(&pattern).unwrap().chars() {
                    if let Some(digit) = c.to_digit(10) {
                        *levels.last_mut().unwrap() = digit as u8;
                    } else {
                        letters.push(c);
                        levels.push(0);
                    }
                }
                source.patterns.insert(letters, levels);
            }
            let exceptions = std::str::from_utf8(&rest[1..]).unwrap();
            for exception in exceptions.split_terminator('\0') {
                let mut breaks = Vec::new();
                let mut word = String::new();
                for part in exception.split_inclusive('-') {
                    word.push_str(part.trim_end_matches('-'));
                    if part.ends_with('-') {
                        breaks.push(word.chars().count());
                    }
                }
                source.exceptions.insert(word, breaks);
            }
            source
        }

        /// The letters before each break of a word in lowercase.
        fn breaks(&self, word: &str) -> Vec<usize> {
            let text = format!(".{word}.");
            let places: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
            let count = places.len() - 2;
            if !(MIN_WORD_CHARS..=MAX_WORD_CHARS).contains(&count) {
                return Vec::new();
            }
            let mut levels = vec![0; places.len() + 1];
            for (start, &from) in places.iter().enumerate() {
                for &to in places[start + 1..].iter().chain([&text.len()]) {
                    let part = self.patterns.get(&text[from..to]);
                    for (slot, &level) in levels[start..].iter_mut().zip(part.into_iter().flatten())
                    {
                        *slot = level.max(*slot);
                    }
                }
            }
            let exception = self.exceptions.get(word);
            (2..=count.saturating_sub(self.right_min))
                .filter(|&at| match exception {
                    Some(breaks) => breaks.contains(&at),
                    None => levels[at + 1] % 2 == 1,
                })
                .collect()
        }
    }

    #[test]
    fn packed_patterns_break_words_like_the_source_patterns() {
        for (lang, source) in ALL.into_iter().zip(Source::all()) {
            assert_eq!(source.code.trim_end_matches('\0'), lang_code(lang));
            let mut parts: Vec<&str> = source
                .patterns
                .keys()
                .map(|pattern| pattern.trim_matches('.'))
                .filter(|part| part.chars().all(char::is_alphabetic))
                .collect();
            parts.sort_unstable();
            let pairs = parts.iter().enumerate().map(|(at, part)| {
                let other = parts[at * 7919 % parts.len()];
                format!("{part}{other}")
            });
            let words = parts.iter().map(|&part| part.to_owned()).chain(pairs);
            let words = words.chain(source.exceptions.keys().cloned());
            let mut with_breaks = 0;
            for word in words {
                let starts: Vec<usize> = word.char_indices().map(|(at, _)| at).collect();
                let expected = source.breaks(&word);
                let expected: Vec<usize> = expected.into_iter().map(|at| starts[at]).collect();
                let found = table(lang).unwrap().hyphenate_word(&word);
                assert_eq!(found, expected, "{word} {lang:?}");
                with_breaks += usize::from(!found.is_empty());
            }
            assert_ne!(with_breaks, 0, "{lang:?}");
        }
    }

    fn lang_code(lang: HyphenLang) -> &'static str {
        match lang {
            HyphenLang::EnUs => "en-us",
            HyphenLang::EnGb => "en-gb",
            HyphenLang::De => "de",
            HyphenLang::Fr => "fr",
            HyphenLang::Es => "es",
            HyphenLang::It => "it",
            HyphenLang::Pt => "pt",
            HyphenLang::Nl => "nl",
            HyphenLang::Pl => "pl",
            HyphenLang::Da => "da",
            HyphenLang::La => "la",
        }
    }

    fn hyphenated(word: &str, lang: HyphenLang) -> String {
        let (clean, soft) = strip_soft_hyphens(word);
        let breaks = opportunities(&clean, &soft, Some(lang), Hyphens::Auto);
        let mut out = String::new();
        let mut prev = 0;
        for b in breaks {
            out.push_str(&clean[prev..b]);
            out.push('-');
            prev = b;
        }
        out.push_str(&clean[prev..]);
        out
    }

    #[test]
    fn maps_bcp47_tags_to_supported_languages() {
        assert_eq!(HyphenLang::from_bcp47("en"), Some(HyphenLang::EnUs));
        assert_eq!(HyphenLang::from_bcp47("en-US"), Some(HyphenLang::EnUs));
        assert_eq!(HyphenLang::from_bcp47("en_GB"), Some(HyphenLang::EnGb));
        assert_eq!(HyphenLang::from_bcp47("en-AU"), Some(HyphenLang::EnGb));
        assert_eq!(HyphenLang::from_bcp47("de-DE"), Some(HyphenLang::De));
        assert_eq!(HyphenLang::from_bcp47("fr-CA"), Some(HyphenLang::Fr));
        assert_eq!(HyphenLang::from_bcp47("es-MX"), Some(HyphenLang::Es));
        assert_eq!(HyphenLang::from_bcp47("it"), Some(HyphenLang::It));
        assert_eq!(HyphenLang::from_bcp47("pt-BR"), Some(HyphenLang::Pt));
        assert_eq!(HyphenLang::from_bcp47("nl-BE"), Some(HyphenLang::Nl));
        assert_eq!(HyphenLang::from_bcp47("pl"), Some(HyphenLang::Pl));
        assert_eq!(HyphenLang::from_bcp47("da"), Some(HyphenLang::Da));
        assert_eq!(HyphenLang::from_bcp47("la"), Some(HyphenLang::La));
        assert_eq!(HyphenLang::from_bcp47("ja"), None);
    }

    #[test]
    fn hyphenates_english_german_french_and_spanish_words() {
        assert_eq!(hyphenated("hyphenation", HyphenLang::EnUs), "hy-phen-ation");
        assert_eq!(hyphenated("algorithm", HyphenLang::EnUs), "al-go-rithm");
        assert_eq!(hyphenated("typography", HyphenLang::EnUs), "ty-pog-ra-phy");
        assert_eq!(
            hyphenated("\u{201C}typography,\u{201D}", HyphenLang::EnUs),
            "\u{201C}ty-pog-ra-phy,\u{201D}"
        );
        // Exception dictionary check (`as-so-ciate` is in hyph-en-us.hyp.txt).
        assert_eq!(hyphenated("associate", HyphenLang::EnUs), "as-so-ciate");
        // German compound word.
        assert_eq!(
            hyphenated("Wahrscheinlichkeit", HyphenLang::De),
            "Wahr-schein-lich-keit"
        );
        // French word.
        assert_eq!(hyphenated("typographie", HyphenLang::Fr), "ty-po-gra-phie");
        // Spanish word with accent.
        assert_eq!(
            hyphenated("tipograf\u{00ED}a", HyphenLang::Es),
            "ti-po-gra-f\u{00ED}a"
        );
    }

    #[test]
    fn skips_short_words_acronyms_urls_emails_and_respects_modes() {
        assert_eq!(hyphenated("word", HyphenLang::EnUs), "word");
        assert_eq!(hyphenated("UNESCO", HyphenLang::EnUs), "UNESCO");
        assert_eq!(
            hyphenated("https://example.org/typography", HyphenLang::EnUs),
            "https://example.org/typography"
        );
        assert_eq!(
            hyphenated("alice@typography.org", HyphenLang::EnUs),
            "alice@typography.org"
        );
        assert_eq!(
            hyphenated("snake_case_name", HyphenLang::EnUs),
            "snake_case_name"
        );
        assert_eq!(hyphenated("version2026", HyphenLang::EnUs), "version2026");

        // Soft hyphen handling across None / Manual / Auto.
        let (clean, soft) = strip_soft_hyphens("super\u{00AD}nova");
        assert_eq!(clean, "supernova");
        assert_eq!(soft, vec![5]);
        assert!(opportunities(&clean, &soft, Some(HyphenLang::EnUs), Hyphens::None).is_empty());
        assert_eq!(
            opportunities(&clean, &soft, Some(HyphenLang::EnUs), Hyphens::Manual),
            vec![5]
        );
        // Explicit soft hyphen takes precedence over auto patterns on that word.
        assert_eq!(
            opportunities(&clean, &soft, Some(HyphenLang::EnUs), Hyphens::Auto),
            vec![5]
        );
        // Manual mode never auto-hyphenates words without soft hyphens.
        assert!(
            opportunities("typography", &[], Some(HyphenLang::EnUs), Hyphens::Manual).is_empty()
        );
    }

    #[test]
    fn known_words_have_the_breaks_of_a_new_search() {
        let mut words = WordBreaks::default();
        let mut breaks = Vec::new();
        let long = "Donaudampfschifffahrtsgesellschaft";
        let mut tokens: Vec<String> = [
            "",
            "it",
            "typesetting",
            "(typesetting),",
            "\u{201C}algorithm\u{201D}",
            "don't",
            "Caf\u{E9}kultur",
            "\u{FC}bersetzungen",
            "person@example.com",
            "www.example.org",
            "version2",
            long,
        ]
        .map(str::to_owned)
        .into();
        let parts = ["con", "ter", "mina", "tion", "rep", "able", "ing", "den"];
        for a in parts {
            for b in parts {
                for c in parts {
                    for d in parts {
                        for e in ["", "s", "er"] {
                            tokens.push(format!("{a}{b}{c}{d}{e}"));
                        }
                    }
                }
            }
        }
        assert!(tokens.len() > WordBreaks::WAYS << WordBreaks::BITS);
        for lang in [HyphenLang::EnUs, HyphenLang::De, HyphenLang::EnUs] {
            for token in &tokens {
                words.find(token, lang, &mut breaks);
                let expected = opportunities(token, &[], Some(lang), Hyphens::Auto);
                assert_eq!(breaks, expected, "{token} {lang:?}");
            }
        }
    }
}
