//! Bloom filter of known LaTeX control words.

/// One word in each line. A line with `#` is a comment.
const KNOWN_WORDS: &str = include_str!("../../data/known_words.txt");

/// The hash reads only the start of a word, because a word in the input has no
/// length limit.
#[inline(always)]
const fn fnv1a_64(bytes: &[u8]) -> u64 {
    let len = if bytes.len() < 64 { bytes.len() } else { 64 };
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut i = 0;
    while i < len {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    h
}

#[inline(always)]
const fn filter_bits(word: &[u8]) -> [usize; 2] {
    let h = fnv1a_64(word);
    [(h as usize) & 2047, ((h >> 11) as usize) & 2047]
}

const KNOWN_WORD_FILTER: [u64; 32] = {
    let text = KNOWN_WORDS.as_bytes();
    let mut bits = [0u64; 32];
    let (mut start, mut end) = (0, 0);
    while end < text.len() {
        if text[end] == b'\n' {
            if text[start] != b'#' {
                let [b1, b2] = filter_bits(text.split_at(end).0.split_at(start).1);
                bits[b1 >> 6] |= 1u64 << (b1 & 63);
                bits[b2 >> 6] |= 1u64 << (b2 & 63);
            }
            start = end + 1;
        }
        end += 1;
    }
    bits
};

/// Fast conservative Bloom filter over every control word that has special
/// handling in inline, block, definition, or argument-grammar dispatch.
/// Returning `false` guarantees the command goes straight to `unknown_inline`.
#[inline(always)]
pub fn is_maybe_known_word(bytes: &[u8]) -> bool {
    is_maybe_known_word_for(bytes, true)
}

/// Like [`is_maybe_known_word`], scoped to whether native polyglossia/babel
/// `text<language>` commands are active.
#[inline(always)]
pub fn is_maybe_known_word_for(bytes: &[u8], native_features: bool) -> bool {
    if native_features && bytes.len() > 4 && bytes.starts_with(b"text") && bytes != b"textbar" {
        return true;
    }
    let [b1, b2] = filter_bits(bytes);
    (KNOWN_WORD_FILTER[b1 >> 6] & (1u64 << (b1 & 63))) != 0
        && (KNOWN_WORD_FILTER[b2 >> 6] & (1u64 << (b2 & 63))) != 0
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn known_word_filter_has_no_false_negatives() {
        let words = KNOWN_WORDS.lines().filter(|line| !line.starts_with('#'));
        assert!(words.clone().count() > 400);
        for word in words {
            assert!(
                is_maybe_known_word(word.as_bytes()),
                "known word {word:?} missed Bloom filter"
            );
            assert!(
                is_maybe_known_word_for(word.as_bytes(), false),
                "known word {word:?} missed non-native Bloom filter"
            );
        }
        assert!(!is_maybe_known_word_for(b"textbar", false));
        assert!(!is_maybe_known_word_for(b"textbar", true));
        assert!(!is_maybe_known_word_for(b"tightlist", false));
        assert!(!is_maybe_known_word_for(b"NormalTok", false));
    }

    #[test]
    fn each_sectioning_name_is_a_known_word() {
        for (name, _) in crate::parse::SectionUnit::NAMES {
            assert!(
                KNOWN_WORDS.lines().any(|word| word == name),
                "{name:?} is not in KNOWN_WORDS"
            );
        }
    }
}
