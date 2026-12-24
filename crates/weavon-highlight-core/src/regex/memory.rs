use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::time::Instant;

use super::is_past;

/// A hasher for keys that are small numbers, addresses or characters: one
/// multiplication instead of SipHash.
#[derive(Default)]
pub struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0 ^ n).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 29
    }
}

pub(crate) type AddressMap<K, V> = HashMap<K, V, BuildHasherDefault<AddressHasher>>;

/// The most sequence boundaries of one pattern that [`Arrivals`] tells apart.
pub const BOUNDARIES: usize = 8;

/// The number of states that arrived at each sequence boundary of a pattern.
pub type Arrivals = [u16; BOUNDARIES];

/// The state that the matchers keep between the calls on one line.
#[derive(Debug, Default)]
pub struct LineMemory {
    pub deadline: Option<Instant>,
    pub probe: HashSet<(usize, usize)>,
    pub slow: HashSet<usize>,
    /// The numbers of the programs of the ordered matcher that stopped on this
    /// line.
    pub stopped: HashSet<u64>,
    pub long_tries: usize,
    /// The steps of the set search on this line.
    pub set_steps: usize,
    pub contexts: Vec<Context>,
    /// Zero before the first [`Key::Fork`]. It grows when a fork stops before
    /// its end, so that later searches do not use what that fork learned.
    pub stopped_forks: usize,
    pub entries: AddressMap<Key, Failed>,
}

/// The texts of the groups that a back-reference reads, after the number of
/// the place where the pattern of the texts ends.
pub(super) type Context = (usize, Box<[Option<Box<str>>]>);

/// What an entry of [`LineMemory`] is about. `id` is the number of a
/// repetition, and `context` is an index of [`LineMemory::contexts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// The last run of a repetition of one character, from `first` to `up_to`.
    Run { id: u64 },
    /// The rest of the pattern fails at each end of the repetition after
    /// `first`, up to and including `up_to`.
    Ends { id: u64, context: usize },
    /// The rest of the pattern fails after each of `first` passes of a loop
    /// from the pass that ends at `at`. A lazy loop continues at `up_to`, the
    /// end of the last of them.
    Passes { id: u64, context: usize, at: usize },
    /// The bits of `first` are the offsets from `64 * block` where no more
    /// passes of a loop and no rest of the pattern give a match.
    Heads {
        id: u64,
        context: usize,
        block: usize,
    },
    /// A pass of the loop can end in more than one state.
    Fork { id: u64 },
    /// The context with this hash is at the index `first`.
    Context { hash: u64 },
}

/// The offsets are byte offsets in the line.
#[derive(Clone, Copy, Debug, Default)]
pub struct Failed {
    pub first: u64,
    pub up_to: usize,
    pub arrivals: Arrivals,
}

const MAX_KNOWN: usize = 1 << 17;
const MAX_KEPT_CAPACITY: usize = 1 << 10;

impl LineMemory {
    pub fn is_late(&self) -> bool {
        is_past(self.deadline)
    }

    #[inline]
    pub fn known(&self, key: Key) -> Option<Failed> {
        if self.entries.is_empty() {
            return None;
        }
        self.entries.get(&key).copied()
    }

    /// Returns false when the memory is full.
    pub fn learn(&mut self, key: Key, failed: Failed) -> bool {
        if self.entries.len() >= MAX_KNOWN && !self.entries.contains_key(&key) {
            return false;
        }
        self.entries.insert(key, failed);
        true
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    pub fn clear(&mut self) {
        clear_set(&mut self.probe);
        clear_set(&mut self.slow);
        clear_set(&mut self.stopped);
        if self.entries.capacity() > MAX_KEPT_CAPACITY {
            self.entries = AddressMap::default();
        } else if !self.entries.is_empty() {
            self.entries.clear();
        }
        self.long_tries = 0;
        self.set_steps = 0;
        self.stopped_forks = 0;
        self.contexts.clear();
    }
}

/// A clear of a large table costs its capacity, also for one entry, so this
/// releases a large table.
fn clear_set<T>(set: &mut HashSet<T>) {
    if set.capacity() > MAX_KEPT_CAPACITY {
        *set = HashSet::default();
    } else if !set.is_empty() {
        set.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_releases_the_large_tables_of_a_line() {
        let mut memory = LineMemory::default();
        memory.stopped.extend(0..100_000);
        memory.probe.extend((0..100_000).map(|at| (at, at)));
        memory.clear();
        assert!(memory.stopped.is_empty() && memory.probe.is_empty());
        assert!(memory.stopped.capacity() <= MAX_KEPT_CAPACITY);
        assert!(memory.probe.capacity() <= MAX_KEPT_CAPACITY);
    }
}
