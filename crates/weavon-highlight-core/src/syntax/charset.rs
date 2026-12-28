use std::sync::Arc;

const SMALL_NON_ASCII: usize = 64;

#[derive(Debug, Clone)]
enum NonAscii {
    Small(Vec<char>),
    Bits(NonAsciiBits),
}

impl NonAscii {
    fn contains(&self, c: char) -> bool {
        match self {
            Self::Small(chars) => chars.binary_search(&c).is_ok(),
            Self::Bits(bits) => bits.contains(c),
        }
    }
}

#[derive(Debug, Clone)]
struct NonAsciiBits {
    pages: Vec<(u16, Box<[u64; 16]>)>,
    len: usize,
}

impl NonAsciiBits {
    fn new() -> Self {
        Self {
            pages: Vec::new(),
            len: 0,
        }
    }

    fn contains(&self, c: char) -> bool {
        let code = c as usize;
        let page = (code >> 10) as u16;
        let bit = code & 1023;
        self.pages
            .binary_search_by_key(&page, |&(p, _)| p)
            .ok()
            .is_some_and(|idx| (self.pages[idx].1[bit >> 6] >> (bit & 63)) & 1 != 0)
    }

    fn insert(&mut self, c: char) {
        let code = c as usize;
        let page = (code >> 10) as u16;
        let bit = code & 1023;
        let words = match self.pages.binary_search_by_key(&page, |&(p, _)| p) {
            Ok(idx) => &mut self.pages[idx].1,
            Err(idx) => {
                self.pages.insert(idx, (page, Box::new([0u64; 16])));
                &mut self.pages[idx].1
            }
        };
        let mask = 1u64 << (bit & 63);
        if (words[bit >> 6] & mask) == 0 {
            words[bit >> 6] |= mask;
            self.len += 1;
        }
    }

    fn remove(&mut self, c: char) -> bool {
        let code = c as usize;
        let page = (code >> 10) as u16;
        let bit = code & 1023;
        if let Ok(idx) = self.pages.binary_search_by_key(&page, |&(p, _)| p) {
            let words = &mut self.pages[idx].1;
            let mask = 1u64 << (bit & 63);
            if (words[bit >> 6] & mask) != 0 {
                words[bit >> 6] &= !mask;
                self.len -= 1;
                if words.iter().all(|&w| w == 0) {
                    self.pages.remove(idx);
                }
            }
        }
        self.len == 0
    }
}

enum NonAsciiIter<'a> {
    Empty,
    Small(std::slice::Iter<'a, char>),
    Bits {
        pages: &'a [(u16, Box<[u64; 16]>)],
        idx: usize,
        word: usize,
        bits: u64,
    },
}

impl Iterator for NonAsciiIter<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        match self {
            Self::Empty => None,
            Self::Small(it) => it.next().copied(),
            Self::Bits {
                pages,
                idx,
                word,
                bits,
            } => loop {
                if *bits != 0 {
                    let tz = bits.trailing_zeros() as usize;
                    *bits &= *bits - 1;
                    let code = (usize::from(pages[*idx].0) << 10) | ((*word - 1) << 6) | tz;
                    if let Some(c) = char::from_u32(code as u32) {
                        return Some(c);
                    }
                    continue;
                }
                while *idx < pages.len() {
                    let words = &pages[*idx].1;
                    while *word < 16 {
                        let w = words[*word];
                        *word += 1;
                        if w != 0 {
                            *bits = w;
                            break;
                        }
                    }
                    if *bits != 0 {
                        break;
                    }
                    *idx += 1;
                    *word = 0;
                }
                if *bits == 0 {
                    return None;
                }
            },
        }
    }
}

/// A set of characters. A bitmap holds the ASCII characters, so the test
/// for a word delimiter at each character is one bit test.
#[derive(Debug, Clone, Default)]
pub struct CharSet {
    ascii: u128,
    other: Option<Arc<NonAscii>>,
}

impl Eq for CharSet {}

impl PartialEq for CharSet {
    fn eq(&self, other: &Self) -> bool {
        self.ascii == other.ascii
            && match (&self.other, &other.other) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    Arc::ptr_eq(a, b) || self.non_ascii_iter().eq(other.non_ascii_iter())
                }
                _ => false,
            }
    }
}

impl CharSet {
    /// Tests whether `c` is in the set.
    #[inline(always)]
    pub fn contains(&self, c: char) -> bool {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii >> b & 1 == 1,
            _ => self.contains_non_ascii(c),
        }
    }

    #[cold]
    #[inline(never)]
    fn contains_non_ascii(&self, c: char) -> bool {
        self.other.as_deref().is_some_and(|other| other.contains(c))
    }

    pub fn insert(&mut self, c: char) {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii |= 1 << b,
            _ => self.insert_non_ascii(c),
        }
    }

    #[cold]
    #[inline(never)]
    fn insert_non_ascii(&mut self, c: char) {
        match self.other.as_mut() {
            None => {
                self.other = Some(Arc::new(NonAscii::Small(vec![c])));
            }
            Some(arc) => {
                if arc.contains(c) {
                    return;
                }
                let other = Arc::make_mut(arc);
                match other {
                    NonAscii::Small(chars) => {
                        if let Err(pos) = chars.binary_search(&c) {
                            if chars.len() < SMALL_NON_ASCII {
                                chars.insert(pos, c);
                            } else {
                                let mut bits = NonAsciiBits::new();
                                for &existing in chars.iter() {
                                    bits.insert(existing);
                                }
                                bits.insert(c);
                                *other = NonAscii::Bits(bits);
                            }
                        }
                    }
                    NonAscii::Bits(bits) => bits.insert(c),
                }
            }
        }
    }

    pub fn remove(&mut self, c: char) {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii &= !(1 << b),
            _ => self.remove_non_ascii(c),
        }
    }

    #[cold]
    #[inline(never)]
    fn remove_non_ascii(&mut self, c: char) {
        let Some(arc) = self.other.as_mut() else {
            return;
        };
        if !arc.contains(c) {
            return;
        }
        let empty = match Arc::make_mut(arc) {
            NonAscii::Small(chars) => {
                if let Ok(pos) = chars.binary_search(&c) {
                    chars.remove(pos);
                }
                chars.is_empty()
            }
            NonAscii::Bits(bits) => bits.remove(c),
        };
        if empty {
            self.other = None;
        }
    }

    /// Tests whether the set has a character that is not ASCII.
    pub fn has_non_ascii(&self) -> bool {
        self.other.is_some()
    }

    /// The bitmap of ASCII characters in the set.
    #[inline(always)]
    pub fn ascii_mask(&self) -> u128 {
        self.ascii
    }

    /// The bitmap of the set, for a set of ASCII characters only.
    pub fn ascii_only(&self) -> Option<u128> {
        self.other.is_none().then_some(self.ascii)
    }

    fn non_ascii_iter(&self) -> NonAsciiIter<'_> {
        match self.other.as_deref() {
            None => NonAsciiIter::Empty,
            Some(NonAscii::Small(chars)) => NonAsciiIter::Small(chars.iter()),
            Some(NonAscii::Bits(bits)) => NonAsciiIter::Bits {
                pages: &bits.pages,
                idx: 0,
                word: 0,
                bits: 0,
            },
        }
    }

    /// The characters in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = char> + '_ {
        (0..128u8)
            .filter(|b| self.ascii >> b & 1 == 1)
            .map(char::from)
            .chain(self.non_ascii_iter())
    }
}

impl Extend<char> for CharSet {
    fn extend<I: IntoIterator<Item = char>>(&mut self, chars: I) {
        for c in chars {
            self.insert(c);
        }
    }
}

impl FromIterator<char> for CharSet {
    fn from_iter<I: IntoIterator<Item = char>>(chars: I) -> Self {
        let mut set = CharSet::default();
        set.extend(chars);
        set
    }
}

/// The delimiters of a word when the definition does not change them.
pub fn standard_delims() -> CharSet {
    " \n\t.():!+,-<=>%&*/;?[]^{|}~\\".chars().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charset_promotes_between_small_and_paged_bitmap_and_preserves_order() {
        let mut small = CharSet::default();
        let mut promoted = CharSet::default();
        let kept = ['\u{00e9}', '\u{03b1}', '\u{2014}', '\u{4e2d}', '\u{1f600}'];
        for &c in &kept {
            small.insert(c);
            promoted.insert(c);
        }
        let extra: Vec<char> = (0..64u32)
            .rev()
            .filter_map(|i| char::from_u32(0x0500 + i))
            .collect();
        for &c in &extra {
            promoted.insert(c);
        }
        assert!(matches!(small.other.as_deref(), Some(NonAscii::Small(_))));
        assert!(matches!(promoted.other.as_deref(), Some(NonAscii::Bits(_))));
        assert_ne!(small, promoted);
        for &c in &extra {
            promoted.remove(c);
        }
        assert_eq!(small, promoted);
        assert_eq!(promoted.iter().collect::<Vec<_>>(), kept);
        for &c in &kept {
            promoted.remove(c);
        }
        assert!(!promoted.has_non_ascii());
        assert_eq!(promoted.ascii_only(), Some(0));
        assert_eq!(promoted, CharSet::default());

        let mut huge = CharSet::default();
        let descending: Vec<char> = (0..200_000u32)
            .rev()
            .filter_map(|i| char::from_u32(0x100 + i))
            .collect();
        for &c in &descending {
            huge.insert(c);
        }
        assert_eq!(huge.iter().count(), descending.len());
        assert!(huge.contains('\u{100}'));
        assert!(huge.contains(*descending.first().expect("non-empty")));
        for &c in &descending {
            huge.remove(c);
        }
        assert!(!huge.has_non_ascii());
    }

    #[test]
    fn charset_shares_non_ascii_storage_across_clones_and_compacts_sparse_pages() {
        let scattered: Vec<char> = (1..1088u32)
            .filter_map(|p| {
                let code = p * 1024 + 512;
                (!(0xd800..=0xdfff).contains(&code)).then(|| char::from_u32(code))?
            })
            .collect();
        assert_eq!(scattered.len(), 1085);

        let set: CharSet = scattered.iter().copied().collect();
        let mut cloned = set.clone();
        assert_eq!(set, cloned);
        assert_eq!(
            set.other.as_deref().map(std::ptr::from_ref),
            cloned.other.as_deref().map(std::ptr::from_ref),
            "cloning CharSet must share non-ASCII storage"
        );

        let existing = scattered[0];
        cloned.insert(existing);
        cloned.remove('\u{00e9}');
        assert_eq!(
            set.other.as_deref().map(std::ptr::from_ref),
            cloned.other.as_deref().map(std::ptr::from_ref),
            "no-op insert or remove must keep sharing"
        );

        cloned.remove(existing);
        assert!(set.contains(existing));
        assert!(!cloned.contains(existing));
        assert_ne!(set, cloned);

        cloned.insert('\u{00e9}');
        assert!(!set.contains('\u{00e9}'));
        assert!(cloned.contains('\u{00e9}'));
        assert_eq!(set.iter().collect::<Vec<_>>(), scattered);

        let sparse_17: CharSet = (0..17u32)
            .filter_map(|i| {
                char::from_u32(if i == 16 {
                    0x10ffff
                } else {
                    0x100 + i * 0x10000
                })
            })
            .collect();
        assert!(matches!(
            sparse_17.other.as_deref(),
            Some(NonAscii::Small(_))
        ));

        let sparse_80: CharSet = (0..80u32)
            .filter_map(|i| {
                let code = if i == 79 {
                    0x10ffff
                } else {
                    0x100 + i * 0x2000
                };
                (!(0xd800..=0xdfff).contains(&code)).then(|| char::from_u32(code))?
            })
            .collect();
        let Some(NonAscii::Bits(bits)) = sparse_80.other.as_deref() else {
            panic!("expected Bits variant for 80 scattered non-ASCII chars");
        };
        assert!(
            bits.pages.len() <= 80,
            "sparse page table allocated {} slots for <= 80 pages",
            bits.pages.len()
        );
    }
}
