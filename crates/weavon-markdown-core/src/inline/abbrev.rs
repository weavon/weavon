use weavon_core::Abbreviations;
use weavon_core::shared::is_haskell_alphanum;

/// Returns the trailing abbreviation candidate word of `s` (alphanumeric or `.`).
#[inline]
pub fn abbrev_tail(s: &str) -> &str {
    if s.is_ascii() {
        let bytes = s.as_bytes();
        let mut start = bytes.len();
        while start > 0 {
            let b = bytes[start - 1];
            if b.is_ascii_alphanumeric() || b == b'.' {
                start -= 1;
            } else {
                break;
            }
        }
        s.get(start..).unwrap_or(s)
    } else {
        s.rsplit(|c: char| !is_haskell_alphanum(c) && c != '.')
            .next()
            .unwrap_or(s)
    }
}

/// The last characters of the abbreviations and a filter for their words, so
/// that most words need no lookup.
pub struct AbbreviationEnds {
    ends: Vec<char>,
    ascii: [bool; 128],
    first_ascii: [bool; 128],
    bloom: [u64; 16],
    max_len: usize,
    all: Abbreviations,
    /// The empty text is an abbreviation.
    empty: bool,
    /// True when `b'.'` is the sole ending character of all abbreviations.
    pub only_dot: bool,
}

#[inline]
fn abbrev_bloom_hash(bytes: &[u8]) -> u64 {
    let mut h = (bytes.len() as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    for &b in bytes {
        h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    h ^ (h >> 32)
}

impl AbbreviationEnds {
    pub fn new(abbreviations: &Abbreviations) -> Self {
        let mut result = AbbreviationEnds {
            ends: Vec::new(),
            ascii: [false; 128],
            first_ascii: [false; 128],
            bloom: [0u64; 16],
            max_len: 0,
            all: abbreviations.clone(),
            empty: false,
            only_dot: false,
        };
        for abbreviation in abbreviations.iter() {
            if abbreviation.len() > result.max_len {
                result.max_len = abbreviation.len();
            }
            if let Some(&first) = abbreviation.as_bytes().first()
                && first < 128
            {
                result.first_ascii[usize::from(first)] = true;
            }
            let h = abbrev_bloom_hash(abbreviation.as_bytes());
            let b1 = (h as usize) & 1023;
            let b2 = ((h >> 10) as usize) & 1023;
            result.bloom[b1 >> 6] |= 1u64 << (b1 & 63);
            result.bloom[b2 >> 6] |= 1u64 << (b2 & 63);
            match abbreviation.chars().next_back() {
                Some(c) if c.is_ascii() => result.ascii[c as usize] = true,
                Some(c) => result.ends.push(c),
                None => result.empty = true,
            }
        }
        weavon_ast::SortCold::sort_cold(result.ends.as_mut_slice());
        result.ends.dedup();
        result.only_dot = !result.empty
            && result.ends.is_empty()
            && result
                .ascii
                .iter()
                .enumerate()
                .all(|(i, &v)| v == (i == usize::from(b'.')));
        result
    }

    #[inline(always)]
    pub fn is_only_dot(&self) -> bool {
        self.only_dot
    }

    #[inline]
    pub fn may_end_ascii(&self, b: u8) -> bool {
        if b.is_ascii_alphanumeric() || b == b'.' {
            self.ascii[usize::from(b)]
        } else {
            self.empty
        }
    }

    #[inline]
    pub fn has_empty(&self) -> bool {
        self.empty
    }

    #[inline]
    pub fn contains(&self, word: &str) -> bool {
        if word.len() > self.max_len {
            return false;
        }
        let bytes = word.as_bytes();
        if let Some(&first) = bytes.first()
            && first < 128
            && !self.first_ascii[usize::from(first)]
        {
            return false;
        }
        let h = abbrev_bloom_hash(bytes);
        let b1 = (h as usize) & 1023;
        let b2 = ((h >> 10) as usize) & 1023;
        if (self.bloom[b1 >> 6] & (1u64 << (b1 & 63))) == 0
            || (self.bloom[b2 >> 6] & (1u64 << (b2 & 63))) == 0
        {
            return false;
        }
        self.all.contains(word)
    }

    /// Tells whether the last word of `s`, as `join_abbreviations` takes it,
    /// can be an abbreviation. The word is empty when `s` ends with another
    /// character than a letter, a digit or a period.
    #[inline]
    pub fn may_end(&self, s: &str) -> bool {
        let Some(&last) = s.as_bytes().last() else {
            return self.empty;
        };
        if last < 128 {
            self.may_end_ascii(last)
        } else {
            match s.chars().next_back() {
                Some(c) if is_haskell_alphanum(c) => self.ends.contains(&c),
                _ => self.empty,
            }
        }
    }
}
