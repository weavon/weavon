//! Lookups in the compressed math symbol tables.

use std::{io::Read, sync::OnceLock};

use crate::parse::{TEMPLATES, Tokens};
use crate::tree::Class;

/// Lists the symbol commands in name order with their class, MathML text, and inline text.
pub(crate) fn symbols() -> impl Iterator<Item = (&'static str, Class, &'static str, &'static str)> {
    let table = table();
    let texts = table.mathml.iter().zip(&table.inline);
    (table.names.words.iter().zip(&table.classes))
        .zip(texts)
        .map(|((&name, &class), (&mathml, &inline))| {
            let inline = if inline.is_empty() { mathml } else { inline };
            (name, class, mathml, inline)
        })
}

/// Returns the class and MathML text of a symbol command.
pub(crate) fn symbol(name: &str) -> Option<(Class, &'static str)> {
    let table = table();
    let index = table.names.find(name)?;
    Some((*table.classes.get(index)?, *table.mathml.get(index)?))
}

/// Returns the class of a character in the symbol table.
pub(crate) fn char_class(c: char) -> Option<Class> {
    let table = table();
    let index = table.chars.binary_search(&u32::from(c)).ok()?;
    table.char_classes.get(index).copied()
}

/// Returns the character pairs of a `mathvariant` value.
pub(crate) fn variant_chars(variant: &str) -> &'static [(char, char)] {
    let table = table();
    let pairs = || {
        let index = table.variants.binary_search(&variant).ok()?;
        let end_at = |index| table.variant_ends.get(index).map(|&end| end as usize);
        let start = index.checked_sub(1).map_or(Some(0), end_at)?;
        table.variant_chars.get(start..end_at(index)?)
    };
    pairs().unwrap_or_default()
}

/// Returns the symbol that `\not` makes from a symbol.
pub(crate) fn negation(base: &str) -> Option<&'static str> {
    table().negations.get(base)
}

/// Returns `true` when `symbol` is an accent above or below a base.
pub(crate) fn is_accent_symbol(symbol: &str) -> bool {
    table().accents.binary_search(&symbol).is_ok()
}

/// Returns `true` when `\left`, `\right`, or `\middle` accepts `name`.
pub(crate) fn is_delimiter(name: &str) -> bool {
    table().delimiters.binary_search(&name).is_ok()
}

/// Returns `true` when a size command such as `\big` accepts `name`.
pub(crate) fn is_sized_delimiter(name: &str) -> bool {
    table().sized.binary_search(&name).is_ok()
}

/// Returns `true` when `code` is in the MathML unprintable range table.
pub(crate) fn is_unprintable(code: u32) -> bool {
    let bounds = &table().unprintable;
    let index = bounds.partition_point(|&bound| bound < code);
    // An odd index is between the start and the end of a range.
    index % 2 == 1 || bounds.get(index) == Some(&code)
}

/// Returns the Typst symbol spelling for `text`, if mapped.
pub(crate) fn typst_name(text: &str) -> Option<&'static str> {
    table().typst.get(text)
}

/// Returns the eqn symbol spelling for `text`, if mapped.
pub(crate) fn eqn_name(text: &str) -> Option<&'static str> {
    table().eqn.get(text)
}

/// Returns the StarMath symbol spelling for `text`, if mapped.
pub(crate) fn starmath_name(text: &str) -> Option<&'static str> {
    table().starmath.get(text)
}

/// Returns the template of a list of expected tokens.
pub(crate) fn template(tokens: Tokens) -> &'static str {
    let templates = &table().templates;
    templates.get(tokens as usize).copied().unwrap_or_default()
}

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/symbols.zlib"));

type Words = Vec<&'static str>;

/// Sorted words with their first bytes, so that a search compares numbers.
#[derive(Default)]
struct Keys {
    starts: Vec<u64>,
    words: Words,
}

impl Keys {
    #[inline(never)]
    fn read(input: &mut &'static [u8]) -> Option<Self> {
        let words = words(input)?;
        let starts = words.iter().map(|word| start(word)).collect();
        Some(Self { starts, words })
    }

    #[inline(never)]
    fn find(&self, word: &str) -> Option<usize> {
        let start = start(word);
        let first = self.starts.partition_point(|&other| other < start);
        let same = self
            .starts
            .iter()
            .skip(first)
            .take_while(|&&other| other == start);
        let words = self.words.iter().skip(first);
        let place = same.zip(words).position(|(_, &other)| other == word)?;
        Some(first + place)
    }
}

/// The first bytes of `word` as a number that sorts as the bytes do.
fn start(word: &str) -> u64 {
    let mut start = [0; 8];
    for (slot, &byte) in start.iter_mut().zip(word.as_bytes()) {
        *slot = byte;
    }
    u64::from_be_bytes(start)
}

/// Pairs of words, sorted by the first word.
#[derive(Default)]
struct WordMap {
    keys: Keys,
    values: Words,
}

impl WordMap {
    fn read(input: &mut &'static [u8]) -> Option<Self> {
        Some(Self {
            keys: Keys::read(input)?,
            values: words(input)?,
        })
    }

    fn get(&self, key: &str) -> Option<&'static str> {
        self.values.get(self.keys.find(key)?).copied()
    }
}

/// The columns of the tables, in the order of `build.rs`.
#[derive(Default)]
struct Table {
    names: Keys,
    classes: Vec<Class>,
    mathml: Words,
    /// The inline text of each symbol, or no text when it is the MathML text.
    inline: Words,
    chars: Vec<u32>,
    char_classes: Vec<Class>,
    variants: Words,
    /// The end of the characters of each variant. The next variant starts there.
    variant_ends: Vec<u32>,
    variant_chars: Vec<(char, char)>,
    negations: WordMap,
    accents: Words,
    delimiters: Words,
    sized: Words,
    /// The first and the last character of each range.
    unprintable: Vec<u32>,
    typst: WordMap,
    eqn: WordMap,
    starmath: WordMap,
    templates: Words,
}

fn table() -> &'static Table {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    static TABLE: OnceLock<Box<Table>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let bytes = BYTES.get_or_init(|| {
            let mut bytes = Vec::new();
            // A failure leaves a short column, which `load` refuses.
            let _ = flate2::read::ZlibDecoder::new(BLOB).read_to_end(&mut bytes);
            bytes
        });
        Table::load(bytes).unwrap_or_default()
    })
}

impl Table {
    #[inline(never)]
    fn load(mut input: &'static [u8]) -> Option<Box<Self>> {
        let input = &mut input;
        Some(Box::new(Self {
            names: Keys::read(input)?,
            classes: classes(input)?,
            mathml: words(input)?,
            inline: words(input)?,
            chars: numbers(input)?,
            char_classes: classes(input)?,
            variants: words(input)?,
            variant_ends: numbers(input)?,
            variant_chars: {
                let plain = numbers(input)?;
                let styled = numbers(input)?;
                let mut pairs = Vec::with_capacity(plain.len());
                for (plain, styled) in plain.into_iter().zip(styled) {
                    pairs.push((char::from_u32(plain)?, char::from_u32(styled)?));
                }
                pairs
            },
            negations: WordMap::read(input)?,
            accents: words(input)?,
            delimiters: words(input)?,
            sized: words(input)?,
            unprintable: numbers(input)?,
            typst: WordMap::read(input)?,
            eqn: WordMap::read(input)?,
            starmath: WordMap::read(input)?,
            templates: words(input).filter(|list| list.len() == TEMPLATES.len())?,
        }))
    }
}

#[inline(never)]
fn column(input: &mut &'static [u8]) -> Option<&'static [u8]> {
    let len = varint(input)? as usize;
    let (column, rest) = input.split_at_checked(len)?;
    *input = rest;
    Some(column)
}

#[inline(never)]
fn words(input: &mut &'static [u8]) -> Option<Words> {
    Some(
        std::str::from_utf8(column(input)?)
            .ok()?
            .split('\0')
            .collect(),
    )
}

#[inline(never)]
fn classes(input: &mut &'static [u8]) -> Option<Vec<Class>> {
    let class = |&tag: &u8| Class::ALL.get(usize::from(tag)).copied();
    column(input)?.iter().map(class).collect()
}

#[inline(never)]
fn numbers(input: &mut &'static [u8]) -> Option<Vec<u32>> {
    let mut data = column(input)?;
    let mut out = Vec::with_capacity(data.len());
    let mut last = 0u32;
    while !data.is_empty() {
        let delta = varint(&mut data)?;
        last = last.wrapping_add((delta >> 1) ^ (delta & 1).wrapping_neg());
        out.push(last);
    }
    Some(out)
}

fn varint(input: &mut &[u8]) -> Option<u32> {
    let mut value = 0u32;
    let mut shift = 0u32;
    loop {
        let (&byte, rest) = input.split_first()?;
        *input = rest;
        value |= u32::from(byte & 0x7F).checked_shl(shift)?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
    }
}

#[cfg(test)]
#[path = "../data/format_symbols.rs"]
mod format_symbols;
#[cfg(test)]
#[path = "../data/symbols.rs"]
mod original;
#[cfg(test)]
#[path = "../data/unprintable.rs"]
mod unprintable;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_table_preserves_each_lookup() {
        let rows = SYMBOLS
            .map(|(name, class, mathml, inline)| (text(name), class, text(mathml), text(inline)));
        assert!(symbols().eq(rows));
        for (name, class, mathml, _) in symbols() {
            assert_eq!(symbol(name), Some((class, mathml)), "{name}");
        }
        for (c, class) in original::CHARS {
            assert_eq!(char_class(c), Some(class), "{c}");
        }
        for (key, (start, end)) in original::VARIANTS {
            assert_eq!(
                variant_chars(text(key)),
                &original::VARIANT_CHARS[usize::from(start)..usize::from(end)]
            );
        }
        for (key, value) in original::NEGATIONS {
            assert_eq!(negation(text(key)), Some(text(value)));
        }
        for key in original::ACCENT_SYMBOLS {
            assert!(is_accent_symbol(text(key)));
        }
        for key in original::DELIMITERS {
            assert!(is_delimiter(text(key)));
        }
        for key in original::SIZED {
            assert!(is_delimiter(text(key)));
        }
        for (list, text) in table().templates.iter().zip(TEMPLATES) {
            assert_eq!(*list, text);
        }
        assert_eq!(symbol("\0"), None);
        assert_eq!(char_class('\0'), None);
        assert_eq!(negation("\0"), None);
        assert!(variant_chars("\0").is_empty());
        assert!(!is_accent_symbol("\0"));
        assert!(!is_delimiter("\0"));
    }

    #[test]
    fn unprintable_ranges_include_both_ends() {
        let ranges = unprintable::UNPRINTABLE;
        let known = |code| {
            ranges
                .iter()
                .any(|&(start, end)| (start..=end).contains(&code))
        };
        for &(start, end) in ranges {
            for code in [start - 1, start, end, end + 1] {
                assert_eq!(is_unprintable(code), known(code), "{code:x}");
            }
        }
    }

    #[test]
    fn each_format_name_is_the_one_of_the_unpacked_table() {
        type Lookup = fn(&str) -> Option<&'static str>;
        let formats: [(_, Lookup); 3] = [
            (format_symbols::TYPST, typst_name),
            (format_symbols::EQN, eqn_name),
            (format_symbols::STARMATH, starmath_name),
        ];
        for (rows, lookup) in formats {
            for &(text, name) in rows {
                assert_eq!(lookup(text), Some(name), "{text}");
            }
            assert_eq!(lookup("not-in-table"), None);
        }
    }

    use original::{ACCENT_SYMBOLS, DELIMITERS, NEGATIONS, SIZED, SYMBOL_TEXT, SYMBOLS, VARIANTS};

    fn text((start, end): (u16, u16)) -> &'static str {
        &SYMBOL_TEXT[usize::from(start)..usize::from(end)]
    }

    fn feed_bytes(fp: &mut u64, bytes: &[u8]) {
        for &b in bytes {
            *fp = (*fp ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        *fp = (*fp ^ 0xFF).wrapping_mul(0x0100_0000_01b3);
    }

    #[test]
    fn packed_tables_match_pre_pack_fingerprints() {
        let mut fp = 0xcbf2_9ce4_8422_2325_u64;
        for &(name, cls, mathml, inl) in &SYMBOLS {
            let n = SYMBOL_TEXT
                .get(usize::from(name.0)..usize::from(name.1))
                .expect("span");
            let m = SYMBOL_TEXT
                .get(usize::from(mathml.0)..usize::from(mathml.1))
                .expect("span");
            let i = SYMBOL_TEXT
                .get(usize::from(inl.0)..usize::from(inl.1))
                .expect("span");
            assert_eq!(symbol(n), Some((cls, m)));
            feed_bytes(&mut fp, n.as_bytes());
            feed_bytes(&mut fp, m.as_bytes());
            feed_bytes(&mut fp, i.as_bytes());
        }
        assert_eq!(fp, 0x8e82_1cc6_7ca5_0a03);

        assert!(VARIANTS.windows(2).all(|w| text(w[0].0) < text(w[1].0)));
        let mut fp = 0xcbf2_9ce4_8422_2325_u64;
        for &(name, range) in &VARIANTS {
            let n = SYMBOL_TEXT
                .get(usize::from(name.0)..usize::from(name.1))
                .expect("span");
            let pairs = variant_chars(n);
            assert_eq!(pairs.len(), usize::from(range.1 - range.0));
            assert!(pairs.windows(2).all(|w| w[0].0 < w[1].0));
            feed_bytes(&mut fp, n.as_bytes());
            feed_bytes(&mut fp, &(pairs.len() as u32).to_le_bytes());
            for &(a, b) in pairs {
                feed_bytes(&mut fp, &u32::from(a).to_le_bytes());
                feed_bytes(&mut fp, &u32::from(b).to_le_bytes());
            }
        }
        assert_eq!(fp, 0x3672_ed07_e0c2_1f0e);
        assert!(variant_chars("unknown").is_empty());

        assert!(NEGATIONS.windows(2).all(|w| text(w[0].0) < text(w[1].0)));
        let mut fp = 0xcbf2_9ce4_8422_2325_u64;
        for &(k, v) in &NEGATIONS {
            let ks = SYMBOL_TEXT
                .get(usize::from(k.0)..usize::from(k.1))
                .expect("span");
            let vs = SYMBOL_TEXT
                .get(usize::from(v.0)..usize::from(v.1))
                .expect("span");
            assert_eq!(negation(ks), Some(vs));
            feed_bytes(&mut fp, ks.as_bytes());
            feed_bytes(&mut fp, vs.as_bytes());
        }
        assert_eq!(fp, 0x3d92_f2a9_5022_4ccd);
        assert_eq!(negation("unknown"), None);

        let check_list = |table: &[(u16, u16)], lookup: fn(&str) -> bool, expected: u64| {
            assert!(table.windows(2).all(|w| text(w[0]) < text(w[1])));
            let mut fp = 0xcbf2_9ce4_8422_2325_u64;
            for &sp in table {
                let s = SYMBOL_TEXT
                    .get(usize::from(sp.0)..usize::from(sp.1))
                    .expect("span");
                assert!(lookup(s), "{s}");
                feed_bytes(&mut fp, s.as_bytes());
            }
            assert_eq!(fp, expected);
            assert!(!lookup(""));
            assert!(!lookup("not-in-table"));
        };
        check_list(&ACCENT_SYMBOLS, is_accent_symbol, 0x2894_87ca_ec15_bf81);
        check_list(&DELIMITERS, is_delimiter, 0xe2d8_9b29_0076_baa0);
        check_list(&SIZED, is_sized_delimiter, 0x8fcb_7c0d_c23a_db57);
    }
}
