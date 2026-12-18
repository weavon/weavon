//! Exact string matches for fixed sets of format and command names.

type Groups = &'static [&'static [&'static str]];

const fn bucket(word: &[u8], mask: usize) -> usize {
    let first = if word.is_empty() { 0 } else { word[0] as usize };
    (first + (word.len() & mask) * 7) & mask
}

// Codes 0..=13 take one nibble. Code 14 selects the next 16 characters.
// Code 15 introduces a literal byte. A final 15 by itself pads an odd length.
const LETTERS: &[u8; 30] = b"etaoirnlscpdm-ufghbxkyvwqjz _/";
const CODES: [u8; 256] = {
    let mut codes = [u8::MAX; 256];
    let mut i = 0;
    while i < LETTERS.len() {
        codes[LETTERS[i] as usize] = i as u8;
        i += 1;
    }
    codes
};

const fn encoded_len(word: &[u8]) -> usize {
    let mut nibbles = 0usize;
    let mut i = 0;
    while i < word.len() {
        nibbles += match CODES[word[i] as usize] {
            0..=13 => 1,
            14..=29 => 2,
            _ => 3,
        };
        i += 1;
    }
    nibbles.div_ceil(2)
}

const fn encode(data: &mut [u8], start: usize, word: &[u8]) {
    let mut at = start;
    let mut pending = 0u16;
    let mut bits = 0;
    let mut i = 0;
    while i < word.len() {
        let (value, width) = match CODES[word[i] as usize] {
            code @ 0..=13 => (code as u16, 4),
            code @ 14..=29 => (14 | ((code as u16 - 14) << 4), 8),
            _ => (15 | ((word[i] as u16) << 4), 12),
        };
        pending |= value << bits;
        bits += width;
        while bits >= 8 {
            data[at] = pending as u8;
            at += 1;
            bits -= 8;
            pending >>= 8;
        }
        i += 1;
    }
    if bits != 0 {
        data[at] = pending as u8 | 0xf0;
    }
}

const fn nibble(data: &[u8], index: usize) -> u8 {
    (data[index / 2] >> ((index & 1) * 4)) & 15
}

const fn matches_encoded(data: &[u8], start: usize, len: usize, word: &[u8]) -> bool {
    let mut at = start * 2;
    let end = at + len * 2;
    let mut i = 0;
    while i < word.len() && at < end {
        let code = nibble(data, at);
        at += 1;
        let byte = match code {
            0..=13 => LETTERS[code as usize],
            14 => {
                at += 1;
                LETTERS[14 + nibble(data, at - 1) as usize]
            }
            _ if at == end => return false,
            _ => {
                at += 2;
                nibble(data, at - 2) | (nibble(data, at - 1) << 4)
            }
        };
        if word[i] != byte {
            return false;
        }
        i += 1;
    }
    i == word.len() && (at == end || (at + 1 == end && nibble(data, at) == 15))
}

// The header stores the encoding flag, the number of length bits in each
// tag (zero for separate length and arm bytes), and log2 of the bucket count.
struct Layout {
    buckets: usize,
    length_bits: u8,
    size: usize,
    encoded: bool,
}

const fn index_end(buckets: usize) -> usize {
    if buckets == 1 {
        1
    } else {
        1 + 2 * (buckets + 1)
    }
}

const fn layout(groups: Groups) -> Layout {
    let mut packed = 0;
    let mut max_packed = 0;
    let mut count = 0;
    let mut bytes = 0;
    let mut longest = 0;
    let mut i = 0;
    while i < groups.len() {
        let mut j = 0;
        while j < groups[i].len() {
            let len = groups[i][j].len();
            assert!(len <= 255);
            if len > longest {
                longest = len;
            }
            let n = encoded_len(groups[i][j].as_bytes());
            packed += n;
            if n > max_packed {
                max_packed = n;
            }
            bytes += len;
            count += 1usize;
            j += 1;
        }
        i += 1;
    }
    let buckets = (count / 4).next_power_of_two();
    let encoded = packed < bytes && max_packed <= longest;
    if encoded {
        bytes = packed;
        longest = max_packed;
    }
    let bits = (usize::BITS - longest.leading_zeros()) as u8;
    let compact = bits != 0 && bits < 8 && groups.len() <= 1 << (8 - bits);
    Layout {
        encoded,
        buckets,
        length_bits: if compact { bits } else { 0 },
        size: index_end(buckets) + bytes + count * if compact { 1 } else { 2 },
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
        encoded,
        buckets,
        length_bits,
        size,
    } = layout(groups);
    assert!(groups.len() <= 255 && buckets <= 256 && N <= 65535 && N == size);
    let mut data = [0; N];
    data[0] = (encoded as u8) << 7 | length_bits << 4 | buckets.trailing_zeros() as u8;
    let mut pos = index_end(buckets);
    let mut slot = 0;
    loop {
        if buckets != 1 {
            let [lo, hi] = (pos as u16).to_le_bytes();
            data[1 + slot * 2] = lo;
            data[2 + slot * 2] = hi;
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
                    let len = if encoded {
                        encoded_len(word)
                    } else {
                        word.len()
                    };
                    if length_bits == 0 {
                        data[pos] = len as u8;
                        data[pos + 1] = i as u8;
                        pos += 2;
                    } else {
                        data[pos] = ((i << length_bits) | len) as u8;
                        pos += 1;
                    }
                    if encoded {
                        encode(&mut data, pos, word);
                    } else {
                        let mut k = 0;
                        while k < len {
                            data[pos + k] = word[k];
                            k += 1;
                        }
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
            if data[0] & 0x80 != 0 {
                if matches_encoded(data, pos, len, word) {
                    return arm;
                }
            } else if len == word.len() {
                let mut i = 0;
                while i < len && data[pos + i] == word[i] {
                    i += 1;
                }
                if i == len {
                    return arm;
                }
            }
            pos += len;
        }
        u8::MAX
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

#[cfg(test)]
mod tests {
    #[test]
    fn encoded_names_preserve_case_literals_and_padding() {
        const WORDS: &[&str] = &[
            "",
            "table",
            "tables",
            "table:",
            "tableÉ",
            "table\0",
            "table𐀀",
            "abcdefghijklmnopqrstuvwxyz",
            "table_1",
        ];
        const GROUPS: &[&[&str]] = &[WORDS];
        assert!(super::layout(GROUPS).encoded);
        for name in WORDS.iter().copied().chain([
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
                crate::is_name!(name, in WORDS),
                WORDS.contains(&name),
                "{name:?}"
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
}
