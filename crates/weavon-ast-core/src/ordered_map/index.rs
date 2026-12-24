//! A hash table from a key to its position. It holds no key and no value, so
//! the program has one copy of the code for all value types.

use std::hash::{BuildHasher, RandomState};

/// A slot without an entry. No entry has the position `u32::MAX`, because
/// that many keys need more than 96 GiB.
const FREE: u64 = u64::MAX;

const fn slot(hash: u32, at: usize) -> u64 {
    (hash as u64) << 32 | at as u64
}

const fn position(slot: u64) -> usize {
    slot as u32 as usize
}

const fn hash_of(slot: u64) -> u32 {
    (slot >> 32) as u32
}

/// The positions of the keys, in an open-addressed table with linear probing.
#[derive(Clone)]
pub(super) struct Positions {
    /// The seed is random, so that a document cannot contain keys that are
    /// chosen to have equal hashes.
    seed: RandomState,
    /// At most half of the slots have an entry. The length is a power of two.
    slots: Vec<u64>,
}

impl Positions {
    pub(super) fn new(keys: &mut dyn ExactSizeIterator<Item = &str>) -> Self {
        let mut table = Self {
            seed: RandomState::new(),
            slots: vec![FREE; 2 * keys.len().next_power_of_two()],
        };
        for (at, key) in keys.enumerate() {
            table.place(slot(table.hash(key), at));
        }
        table
    }

    fn hash(&self, key: &str) -> u32 {
        self.seed.hash_one(key) as u32
    }

    fn mask(&self) -> usize {
        self.slots.len() - 1
    }

    /// Returns the position of `key`, or the hash of an absent key.
    pub(super) fn find<'k>(
        &self,
        key: &str,
        key_at: &dyn Fn(usize) -> &'k str,
    ) -> Result<usize, u32> {
        let hash = self.hash(key);
        self.find_hash(hash, &|at| key_at(at) == key).ok_or(hash)
    }

    fn find_hash(&self, hash: u32, is_key: &dyn Fn(usize) -> bool) -> Option<usize> {
        let mut home = hash as usize;
        loop {
            let found = self.slots[home & self.mask()];
            if found == FREE {
                return None;
            }
            if hash_of(found) == hash && is_key(position(found)) {
                return Some(position(found));
            }
            home = home.wrapping_add(1);
        }
    }

    fn place(&mut self, new: u64) {
        let mask = self.mask();
        let mut home = hash_of(new) as usize;
        while self.slots[home & mask] != FREE {
            home = home.wrapping_add(1);
        }
        self.slots[home & mask] = new;
    }

    /// Adds the last position, `at`, for a key with `hash`.
    pub(super) fn push(&mut self, hash: u32, at: usize) {
        if 2 * at >= self.slots.len() {
            let size = 2 * self.slots.len();
            for old in std::mem::replace(&mut self.slots, vec![FREE; size]) {
                if old != FREE {
                    self.place(old);
                }
            }
        }
        self.place(slot(hash, at));
    }

    /// Removes `key` from the position `at` of `count` positions.
    pub(super) fn remove(&mut self, key: &str, at: usize, count: usize) {
        self.remove_hash(self.hash(key), at);
        if at + 1 < count {
            self.close_gap(at);
        }
    }

    /// Makes each position after `at` one less.
    fn close_gap(&mut self, at: usize) {
        for slot in &mut self.slots {
            if *slot != FREE && position(*slot) > at {
                *slot -= 1;
            }
        }
    }

    fn remove_hash(&mut self, hash: u32, at: usize) {
        let mask = self.mask();
        let mut hole = hash as usize & mask;
        while position(self.slots[hole]) != at {
            hole = (hole + 1) & mask;
        }
        let mut next = hole;
        loop {
            next = (next + 1) & mask;
            let moved = self.slots[next];
            if moved == FREE {
                break;
            }
            let from_home = next.wrapping_sub(hash_of(moved) as usize) & mask;
            let from_hole = next.wrapping_sub(hole) & mask;
            if from_home >= from_hole {
                self.slots[hole] = moved;
                hole = next;
            }
        }
        self.slots[hole] = FREE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(hashes: &[u32]) -> Positions {
        let mut table = Positions::new(&mut std::iter::empty());
        for (at, &hash) in hashes.iter().enumerate() {
            table.push(hash, at);
        }
        table
    }

    /// Checks that each hash gives its positions, in order of insertion for
    /// equal hashes, and that an absent hash gives none.
    fn check(table: &Positions, hashes: &[u32]) {
        for (at, &hash) in hashes.iter().enumerate() {
            assert_eq!(table.find_hash(hash, &|found| found == at), Some(at));
        }
        for hash in [0x1234_5678, 0x8765_4321] {
            assert_eq!(table.find_hash(hash, &|_| true), None);
        }
        let used = table.slots.iter().filter(|&&slot| slot != FREE).count();
        assert_eq!(used, hashes.len());
        assert!(2 * used <= table.slots.len());
    }

    #[test]
    fn keys_with_equal_and_adjacent_hashes_stay_apart() {
        let equal = vec![7; 300];
        let last_slots = [u32::MAX, u32::MAX - 1, u32::MAX, 0, 1, u32::MAX, 0, 2];
        let same_slot: Vec<u32> = (0..200).map(|n| n << 16 | 3).collect();
        for hashes in [&equal[..], &last_slots, &same_slot] {
            check(&table(hashes), hashes);
        }
    }

    #[test]
    fn a_removal_in_a_cluster_keeps_the_other_keys() {
        for spread in [1, 2, 5, 64] {
            let mut hashes: Vec<u32> = (0..60)
                .map(|n: u32| (n * 7 % spread).wrapping_sub(2))
                .collect();
            let mut table = table(&hashes);
            for step in 0..60 {
                let at = step * 11 % hashes.len();
                table.remove_hash(hashes.remove(at), at);
                table.close_gap(at);
                check(&table, &hashes);
            }
        }
    }

    #[test]
    fn each_table_has_its_own_hashes() {
        let tables = [(); 2].map(|()| Positions::new(&mut std::iter::empty()));
        let [first, second] =
            tables.map(|table| ["a", "title", "author"].map(|key| table.hash(key)));
        assert_ne!(first, second);
    }
}
