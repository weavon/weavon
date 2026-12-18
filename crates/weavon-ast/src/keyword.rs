//! Exact string matches for fixed sets of format and command names.

type Groups = &'static [&'static [&'static str]];

const fn buckets(groups: Groups) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < groups.len() {
        count += groups[i].len();
        i += 1;
    }
    (count / 4).next_power_of_two()
}

const fn bucket(word: &[u8], mask: usize) -> usize {
    let first = if word.is_empty() { 0 } else { word[0] as usize };
    (first + (word.len() & mask) * 7) & mask
}

pub const fn size(groups: Groups) -> usize {
    let mut n = 1 + 2 * (buckets(groups) + 1);
    let mut i = 0;
    while i < groups.len() {
        let mut j = 0;
        while j < groups[i].len() {
            n += groups[i][j].len() + 2;
            j += 1;
        }
        i += 1;
    }
    n
}

pub struct Packed<const N: usize>([u8; N]);

pub struct Names(&'static [u8]);

impl<const N: usize> Packed<N> {
    pub const fn names(&'static self) -> Names {
        Names(&self.0)
    }
}

pub const fn pack<const N: usize>(groups: Groups) -> Packed<N> {
    let count = buckets(groups);
    assert!(groups.len() <= 255 && count <= 256 && N <= 65535 && N == size(groups));
    let mut data = [0; N];
    data[0] = (count - 1) as u8;
    let mut pos = 1 + 2 * (count + 1);
    let mut slot = 0;
    loop {
        let [lo, hi] = (pos as u16).to_le_bytes();
        data[1 + slot * 2] = lo;
        data[2 + slot * 2] = hi;
        if slot == count {
            break;
        }
        let mut i = 0;
        while i < groups.len() {
            let mut j = 0;
            while j < groups[i].len() {
                let word = groups[i][j].as_bytes();
                if bucket(word, count - 1) == slot {
                    assert!(word.len() <= 255);
                    data[pos] = word.len() as u8;
                    data[pos + 1] = i as u8;
                    pos += 2;
                    let mut k = 0;
                    while k < word.len() {
                        data[pos] = word[k];
                        pos += 1;
                        k += 1;
                    }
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
        let offset = 1 + bucket(word, data[0] as usize) * 2;
        let mut pos = u16::from_le_bytes([data[offset], data[offset + 1]]) as usize;
        let end = u16::from_le_bytes([data[offset + 2], data[offset + 3]]) as usize;
        while pos < end {
            let len = data[pos] as usize;
            if len == word.len() {
                let mut i = 0;
                while i < len && data[pos + 2 + i] == word[i] {
                    i += 1;
                }
                if i == len {
                    return data[pos + 1];
                }
            }
            pos += 2 + len;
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
}

#[doc(hidden)]
#[macro_export]
macro_rules! is_name {
    ($key:expr, $($name:literal)|+ $(,)?) => {
        $crate::match_name!($key, $($name)|+ => true, _ => false)
    };
}

#[cfg(test)]
mod tests {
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
    fn membership_rejects_prefixes_and_suffixes() {
        for word in ["abc", "ab", "bc", "AB", "abca", ""] {
            assert_eq!(
                crate::is_name!(word, "abc" | "bc" | "b"),
                matches!(word, "abc" | "bc" | "b")
            );
        }
    }
}
