//! A stable sort by number keys with one shared copy of the sort code.
//!
//! The standard `sort_by` makes one copy of its algorithm for each element type
//! and each comparison.

pub(crate) fn sort_by_keys<T>(items: &mut [T], keys: &[fn(&T) -> u32]) {
    if items.len() < 2 {
        return;
    }
    let mut sources = {
        let items = &*items;
        let mut get = |at: usize, key: usize| keys[key](&items[at]);
        sorted_indices(items.len(), keys.len(), &mut get)
    };
    for start in 0..items.len() {
        let mut place = start;
        loop {
            let source = std::mem::replace(&mut sources[place], place as u64) as u32 as usize;
            if source == start {
                break;
            }
            items.swap(place, source);
            place = source;
        }
    }
}

pub(crate) fn total_cmp_key(value: f32) -> u32 {
    let bits = value.to_bits();
    if bits >> 31 == 0 {
        bits | 1 << 31
    } else {
        !bits
    }
}

#[inline(never)]
pub(crate) fn sort_u64(items: &mut [u64]) {
    let len = items.len();
    if len < 2 {
        return;
    }
    let sift = |slice: &mut [u64], mut root: usize, end: usize| {
        while let Some(mut child) = root.checked_mul(2).and_then(|c| c.checked_add(1)) {
            if child >= end {
                break;
            }
            if child + 1 < end && slice[child] < slice[child + 1] {
                child += 1;
            }
            if slice[root] < slice[child] {
                slice.swap(root, child);
                root = child;
            } else {
                break;
            }
        }
    };
    for start in (0..len / 2).rev() {
        sift(items, start, len);
    }
    for end in (1..len).rev() {
        items.swap(0, end);
        sift(items, 0, end);
    }
}

trait KeyOf {
    fn key(&mut self, at: usize, key: usize) -> u32;
}

impl<F: FnMut(usize, usize) -> u32> KeyOf for F {
    fn key(&mut self, at: usize, key: usize) -> u32 {
        self(at, key)
    }
}

fn sorted_indices(len: usize, keys: usize, key_of: &mut dyn KeyOf) -> Vec<u64> {
    let mut entries: Vec<u64> = (0..len as u64).collect();
    let mut before = Vec::new();
    for key in (0..keys).rev() {
        for (place, entry) in (0u64..).zip(&mut entries) {
            *entry = u64::from(key_of.key(*entry as u32 as usize, key)) << 32 | place;
        }
        sort_u64(&mut entries);
        for entry in &mut entries {
            *entry = before
                .get(*entry as u32 as usize)
                .copied()
                .unwrap_or(*entry);
        }
        if key > 0 {
            before.clone_from(&entries);
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::{sort_by_keys, total_cmp_key};

    #[test]
    fn gives_the_result_of_the_standard_stable_sort() {
        let numbers = [
            0.0,
            -0.0,
            1.5,
            -1.5,
            f32::MAX,
            f32::INFINITY,
            f32::NAN,
            -f32::NAN,
        ];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        for len in 0..200 {
            let mut items: Vec<(f32, u32, String)> = (0..len)
                .map(|place| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    let number = numbers[(seed % 8) as usize];
                    (number, (seed >> 8) as u32 % 3, place.to_string())
                })
                .collect();
            let mut expected = items.clone();
            expected.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
            sort_by_keys(&mut items, &[|item| total_cmp_key(item.0), |item| !item.1]);
            assert_eq!(format!("{items:?}"), format!("{expected:?}"));
        }
    }
}
