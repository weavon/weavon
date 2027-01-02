//! Exact string matches for fixed sets of format and command names.

use crate::pairs::{PAIRS, encode};

type Groups = &'static [&'static [&'static str]];

const fn bucket(word: &[u8], mask: usize) -> usize {
    let first = if word.is_empty() { 0 } else { word[0] as usize };
    (first + (word.len() & mask) * 7) & mask
}

// Bit 7 selects byte pairs. Bits 4 to 6 give the length field width.
// Zero selects separate length and arm bytes. The low nibble gives log2
// of the bucket count.
struct Layout {
    buckets: usize,
    length_bits: u8,
    size: usize,
    pairs: bool,
}

const fn index_end(buckets: usize, width: usize) -> usize {
    if buckets == 1 {
        1
    } else {
        1 + width * (buckets + 1)
    }
}

const fn layout(groups: Groups) -> Layout {
    let mut count = 0;
    let mut bytes = 0;
    let mut longest = 0;
    let mut packed = 0;
    let mut longest_packed = 0;
    let mut pairs = true;
    let mut i = 0;
    while i < groups.len() {
        let mut j = 0;
        while j < groups[i].len() {
            let len = groups[i][j].len();
            assert!(len <= 255);
            if len > longest {
                longest = len;
            }
            bytes += len;
            let word = groups[i][j].as_bytes();
            pairs = pairs && word.is_ascii();
            if pairs {
                let encoded = encode(word, &mut []);
                packed += encoded;
                if encoded > longest_packed {
                    longest_packed = encoded;
                }
            }
            count += 1usize;
            j += 1;
        }
        i += 1;
    }
    let buckets = (count / 4).next_power_of_two();
    let max_len = if pairs { longest_packed } else { longest };
    let bits = (usize::BITS - max_len.leading_zeros()) as u8;
    let compact = bits != 0 && bits < 8 && groups.len() <= 1 << (8 - bits);
    let payload = (if pairs { packed } else { bytes }) + count * if compact { 1 } else { 2 };
    let width = if payload + index_end(buckets, 1) <= 255 {
        1
    } else {
        2
    };
    Layout {
        buckets,
        pairs,
        length_bits: if compact { bits } else { 0 },
        size: index_end(buckets, width) + payload,
    }
}

pub const fn size(groups: Groups) -> usize {
    layout(groups).size
}

pub struct Packed<const N: usize>([u8; N]);

pub struct Names(&'static [u8]);

impl<const N: usize> Packed<N> {
    pub const fn names(&'static self) -> Names {
        Names(&self.0)
    }
}

pub const fn pack<const N: usize>(groups: Groups) -> Packed<N> {
    let Layout {
        buckets,
        length_bits,
        size,
        pairs,
    } = layout(groups);
    assert!(groups.len() <= 255 && buckets <= 256 && N <= 65535 && N == size);
    let mut data = [0; N];
    data[0] = (pairs as u8) << 7 | length_bits << 4 | buckets.trailing_zeros() as u8;
    let width = if N <= 255 { 1 } else { 2 };
    let mut pos = index_end(buckets, width);
    let mut slot = 0;
    loop {
        if buckets != 1 {
            let [lo, hi] = (pos as u16).to_le_bytes();
            data[1 + slot * width] = lo;
            if width == 2 {
                data[2 + slot * width] = hi;
            }
        }
        if slot == buckets {
            break;
        }
        let mut i = 0;
        while i < groups.len() {
            let mut j = 0;
            while j < groups[i].len() {
                let word = groups[i][j].as_bytes();
                if bucket(word, buckets - 1) == slot {
                    let tag = pos;
                    pos += if length_bits == 0 { 2 } else { 1 };
                    let len = if pairs {
                        encode(word, data.split_at_mut(pos).1)
                    } else {
                        let mut k = 0;
                        while k < word.len() {
                            data[pos + k] = word[k];
                            k += 1;
                        }
                        word.len()
                    };
                    if length_bits == 0 {
                        data[tag] = len as u8;
                        data[tag + 1] = i as u8;
                    } else {
                        data[tag] = ((i << length_bits) | len) as u8;
                    }
                    pos += len;
                }
                j += 1;
            }
            i += 1;
        }
        slot += 1;
    }
    Packed(data)
}

impl Names {
    #[inline(never)]
    pub const fn lookup(&self, word: &str) -> u8 {
        let data = self.0;
        let word = word.as_bytes();
        let bits = (data[0] >> 4) & 7;
        let mask = (1 << (data[0] & 15)) - 1;
        let (mut pos, end) = if mask == 0 {
            (1, data.len())
        } else if data.len() <= 255 {
            let offset = 1 + bucket(word, mask);
            (data[offset] as usize, data[offset + 1] as usize)
        } else {
            let offset = 1 + bucket(word, mask) * 2;
            let start = u16::from_le_bytes([data[offset], data[offset + 1]]);
            let end = u16::from_le_bytes([data[offset + 2], data[offset + 3]]);
            (start as usize, end as usize)
        };
        while pos < end {
            let tag = data[pos] as usize;
            let (len, arm) = if bits == 0 {
                pos += 2;
                (tag, data[pos - 1])
            } else {
                pos += 1;
                (tag & ((1 << bits) - 1), (tag >> bits) as u8)
            };
            if word.len() >= len && word.len() <= len * 2 {
                let mut i = 0;
                let mut j = 0;
                while i < len && j < word.len() {
                    let byte = data[pos + i];
                    if data[0] & byte & 128 != 0 {
                        let pair = (byte as usize - 128) * 2;
                        if PAIRS[pair] != word[j]
                            || j + 1 >= word.len()
                            || PAIRS[pair + 1] != word[j + 1]
                        {
                            break;
                        }
                        j += 2;
                    } else {
                        if byte != word[j] {
                            break;
                        }
                        j += 1;
                    }
                    i += 1;
                }
                if i == len && j == word.len() {
                    return arm;
                }
            }
            pos += len;
        }
        u8::MAX
    }

    #[inline(never)]
    pub fn lookup_in(&self, word: &str, column: &Column) -> Option<&'static str> {
        let slot = self.lookup(word);
        (slot != u8::MAX).then(|| column.get(usize::from(slot)))
    }
}

#[doc(hidden)]
#[macro_export]
macro_rules! match_name {
    ($key:expr, $($first:literal $(| $alt:literal)* => $expr:expr,)+ _ => $otherwise:expr $(,)?) => {{
        const GROUPS: &[&[&str]] = &[$(&[$first, $($alt),*]),+];
        const TABLE: $crate::keyword::Names =
            $crate::keyword::pack::<{ $crate::keyword::size(GROUPS) }>(GROUPS).names();
        match TABLE.lookup($key) {
            $(n if n == const { TABLE.lookup($first) } => $expr,)+
            _ => $otherwise,
        }
    }};
    ($key:expr, $($first:literal $(| $alt:literal)* => $expr:expr,)+ $other:ident => $otherwise:expr $(,)?) => {
        match $key {
            key => $crate::match_name! { key,
                $($first $(| $alt)* => $expr,)+
                _ => {
                    let $other = key;
                    $otherwise
                },
            },
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! is_name {
    ($key:expr, $($name:literal)|+ $(,)?) => {
        $crate::is_name!($key, in &[$($name),+])
    };
    ($key:expr, in $names:expr $(,)?) => {{
        const GROUPS: &[&[&str]] = &[$names];
        const TABLE: $crate::keyword::Names =
            $crate::keyword::pack::<{ $crate::keyword::size(GROUPS) }>(GROUPS).names();
        TABLE.lookup($key) == 0
    }};
}

/// UTF-8 strings stored back to back with a two-byte boundary per entry.
/// A column has no per-string pointers for the loader to relocate.
pub struct Column {
    offsets: &'static [u16],
    text: &'static str,
}

impl Column {
    pub const fn new(offsets: &'static [u16], bytes: &'static [u8]) -> Self {
        let Ok(text) = std::str::from_utf8(bytes) else {
            unreachable!()
        };
        Self { offsets, text }
    }

    #[inline(never)]
    pub fn get(&self, index: usize) -> &'static str {
        let Some(&start) = self.offsets.get(index) else {
            return "";
        };
        let Some(&end) = self.offsets.get(index + 1) else {
            return "";
        };
        self.text
            .get(usize::from(start)..usize::from(end))
            .unwrap_or_default()
    }

    /// Finds an exact match in a column sorted by its UTF-8 strings.
    pub fn find(&self, key: &str) -> Option<usize> {
        let mut start = 0;
        let mut end = self.offsets.len() - 1;
        while start < end {
            let mid = start + (end - start) / 2;
            match self.get(mid).cmp(key) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => start = mid + 1,
                std::cmp::Ordering::Greater => end = mid,
            }
        }
        None
    }
}

pub const fn boundaries<const N: usize>(words: &[&str]) -> [u16; N] {
    let mut offsets = [0; N];
    let mut i = 0;
    while i < words.len() {
        let end = offsets[i] as usize + words[i].len();
        assert!(end <= u16::MAX as usize);
        offsets[i + 1] = end as u16;
        i += 1;
    }
    offsets
}

pub const fn concatenate<const N: usize>(words: &[&str]) -> [u8; N] {
    let mut bytes = [0; N];
    let mut pos = 0;
    let mut i = 0;
    while i < words.len() {
        let word = words[i].as_bytes();
        bytes
            .split_at_mut(pos)
            .1
            .split_at_mut(word.len())
            .0
            .copy_from_slice(word);
        pos += word.len();
        i += 1;
    }
    bytes
}

#[doc(hidden)]
#[macro_export]
macro_rules! map_name {
    ($key:expr, $($first:literal $(| $alt:literal)* => $value:literal),+ $(,)?) => {{
        const GROUPS: &[&[&str]] = &[$(&[$first, $($alt),*]),+];
        const TABLE: $crate::keyword::Names =
            $crate::keyword::pack::<{ $crate::keyword::size(GROUPS) }>(GROUPS).names();
        const VALUES: &[&str] = &[$($value),+];
        const COLUMN: $crate::keyword::Column = $crate::word_column!(VALUES);
        TABLE.lookup_in($key, &COLUMN)
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! word_column {
    ([$($word:expr),+ $(,)?]) => {{
        const LIST: &[&str] = &[$($word),+];
        const OFFSETS: [u16; LIST.len() + 1] = $crate::keyword::boundaries(LIST);
        const BYTES: [u8; OFFSETS[LIST.len()] as usize] = $crate::keyword::concatenate(LIST);
        $crate::keyword::Column::new(&OFFSETS, &BYTES)
    }};
    ($rows:ident $(, $field:tt)?) => {{
        const N: usize = $rows.len();
        const WORDS: [&str; N] = {
            let mut words = [""; N];
            let mut i = 0;
            while i < N {
                words[i] = $rows[i]$(.$field)?;
                i += 1;
            }
            words
        };
        const OFFSETS: [u16; N + 1] = $crate::keyword::boundaries(&WORDS);
        const BYTES: [u8; OFFSETS[N] as usize] = $crate::keyword::concatenate(&WORDS);
        $crate::keyword::Column::new(&OFFSETS, &BYTES)
    }};
}

/// Declares an enum without fields and the list `ALL` of its variants. With
/// `names`, it also gives the method `name` with the identifier of a variant.
#[doc(hidden)]
#[macro_export]
macro_rules! listed_enum {
    (names $($item:tt)+) => {
        $crate::listed_enum! { @names $($item)+ }
        $crate::listed_enum! { $($item)+ }
    };
    (@names $(#[$meta:meta])* $vis:vis enum $name:ident { $($(#[$doc:meta])* $variant:ident),+ $(,)? }) => {
        impl $name {
            /// The identifier of the variant.
            #[inline(never)]
            $vis fn name(self) -> &'static str {
                const NAMES: $crate::keyword::Column =
                    $crate::word_column!([$(stringify!($variant)),+]);
                NAMES.get(self as usize)
            }
        }
    };
    ($(#[$meta:meta])* $vis:vis enum $name:ident { $($(#[$doc:meta])* $variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        $vis enum $name { $($(#[$doc])* $variant),+ }

        impl $name {
            /// Each variant, in the order of declaration.
            $vis const ALL: [Self; [$(stringify!($variant)),+].len()] = [$(Self::$variant),+];
        }
    };
}

/// Gives the text of the variant of a value, or the identifier of the variant
/// when the call lists no texts.
#[doc(hidden)]
#[macro_export]
macro_rules! variant_text {
    ($value:expr, $name:ident: $($variant:ident),+ $(,)?) => {
        $crate::variant_text!($value, $name: $($variant => stringify!($variant)),+)
    };
    ($value:expr, $name:ident: $($variant:ident => $text:expr),+ $(,)?) => {{
        enum Index { $($variant),+ }
        const TEXTS: $crate::keyword::Column = $crate::word_column!([$($text),+]);
        TEXTS.get(match $value { $($name::$variant { .. } => Index::$variant),+ } as usize)
    }};
}

#[cfg(test)]
mod tests {
    #[test]
    fn encoded_names_preserve_case_literals_and_padding() {
        const ASCII: &[&str] = &[
            "",
            "table",
            "tables",
            "table:",
            "table\0",
            "abcdefghijklmnopqrstuvwxyz",
            "table_1",
        ];
        const WORDS: &[&str] = &["tableÉ", "table𐀀", "table", "table_1"];
        assert!(super::layout(&[ASCII]).pairs);
        for name in ASCII.iter().chain(WORDS).copied().chain([
            "t",
            "tab",
            "tabl",
            "tableé",
            "Table",
            "table_10",
            "table\0x",
            "table𐀁",
        ]) {
            assert_eq!(
                crate::is_name!(name, in ASCII),
                ASCII.contains(&name),
                "{name:?}"
            );
            assert_eq!(
                crate::is_name!(name, in WORDS),
                WORDS.contains(&name),
                "{name:?}"
            );
        }
    }

    #[test]
    fn packed_names_require_every_byte_of_each_pair() {
        for name in [
            "the", "th", "t", "their", "another", "other", "é", "the\0", "",
        ] {
            assert_eq!(
                crate::match_name! { name,
                    "the" | "their" => 1, "other" => 2, "another" => 3, _ => 0,
                },
                match name {
                    "the" | "their" => 1,
                    "other" => 2,
                    "another" => 3,
                    _ => 0,
                }
            );
        }
    }

    #[test]
    fn packed_names_keep_literal_bytes_and_match_only_complete_words() {
        const NAMES: &[&str] = &[
            "--signing-key",
            "--verify-key",
            "abcXYZ",
            "abc",
            "ab",
            "a/b.c:d_e f",
        ];
        for word in NAMES.iter().copied().chain([
            "--signing",
            "abcXY",
            "ABC",
            "é",
            "abc\0",
            &"a".repeat(256),
        ]) {
            assert_eq!(crate::is_name!(word, in NAMES), NAMES.contains(&word));
        }
        assert_eq!(
            crate::match_name!("--verify-key", "--signing-key" => 1, "--verify-key" => 2, _ => 0),
            2
        );
    }

    #[test]
    fn fallback_binds_the_original_name_once() {
        let mut calls = 0;
        let mut next = || {
            calls += 1;
            "TaBlE".to_lowercase()
        };
        let name = crate::match_name! { next().as_str(),
            "tr" | "td" => String::new(),
            other => other.to_owned(),
        };
        assert_eq!(name, "table");
        assert_eq!(calls, 1);
    }

    #[test]
    fn aliases_share_an_arm_and_collisions_compare_the_whole_name() {
        for (name, expected) in [
            ("", 1),
            ("aa", 2),
            ("ab", 2),
            ("ac", 3),
            ("ad", 0),
            ("é", 3),
            ("E", 0),
            ("a", 0),
            ("aa\0", 0),
            ("word", 4),
        ] {
            let mut calls = 0;
            let got = crate::match_name!({calls += 1; name},
                "" => 1,
                "aa" | "ab" => 2,
                "ac" | "é" => 3,
                "word" | "name" | "key" => 4,
                _ => 0,
            );
            assert_eq!((got, calls), (expected, 1), "{name}");
        }
    }

    #[test]
    fn long_names_and_many_arms_use_separate_bytes() {
        let name = "a string that has more than thirty-one bytes";
        let result = crate::match_name! { name,
            "a" => 1, "b" => 2, "c" => 3, "d" => 4,
            "e" => 5, "f" => 6, "g" => 7, "h" => 8,
            "a string that has more than thirty-one bytes" => 9,
            _ => 0,
        };
        assert_eq!(result, 9);
        assert!(crate::is_name!("", ""));
        assert!(crate::is_name!("xy", "x" | "xy" | "xyz"));
    }

    #[test]
    fn membership_accepts_unsorted_names_and_rejects_partial_matches() {
        const TAGS: &[&str] = &["table", "h2", "tr", "hr", "td", "th", "h1", "h3", "heading"];
        for name in TAGS.iter().copied().chain(["h", "tr ", "H2", "head", ""]) {
            assert_eq!(crate::is_name!(name, in TAGS), TAGS.contains(&name));
        }
    }

    #[test]
    fn membership_rejects_prefixes_and_suffixes() {
        for word in ["abc", "ab", "bc", "AB", "abca", ""] {
            assert_eq!(
                crate::is_name!(word, "abc" | "bc" | "b"),
                matches!(word, "abc" | "bc" | "b")
            );
        }
    }

    #[test]
    fn map_name_and_literal_word_column_return_exact_values() {
        const COL: super::Column = crate::word_column!(["alpha", "beta", "gamma"]);
        assert_eq!(
            (COL.get(0), COL.get(1), COL.get(2)),
            ("alpha", "beta", "gamma")
        );
        for (key, expected) in [
            ("a", Some("one")),
            ("A", Some("one")),
            ("b", Some("two")),
            ("c", None),
        ] {
            let got = crate::map_name!(key, "a" | "A" => "one", "b" => "two");
            assert_eq!(got, expected, "{key}");
        }
    }
}
