//! Compact hash-indexed maps and sets with one shared non-generic table core.
//!
//! Standard `BTreeMap` and `BTreeSet` generate large per-type node, split,
//! balance, and drop routines for every distinct `(K, V)` pair. This module
//! keeps all probing, growth, rehashing, and backward-shift removal in one
//! non-generic [`HashIndex`] while preserving O(1) average lookup, insert,
//! and remove with keyed SipHash hashing. Deterministic sorted output uses
//! [`SortCold`].

use crate::gather::Keep as _;
use std::borrow::Borrow;
use std::collections::hash_map::{DefaultHasher, RandomState};
use std::fmt;
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::OnceLock;

use weavon_core::{SortCold as _, SortColdFn as _};

const EMPTY: u32 = u32::MAX;
const MIN_SLOTS: usize = 8;

static HASH_SEED: OnceLock<RandomState> = OnceLock::new();

#[inline(never)]
fn new_hasher() -> DefaultHasher {
    HASH_SEED.get_or_init(RandomState::new).build_hasher()
}

fn hash_key<Q: Hash + ?Sized>(key: &Q) -> u32 {
    let mut hasher = new_hasher();
    key.hash(&mut hasher);
    hasher.finish() as u32
}

/// Finds the position of an entry from the hash of its key. An empty index
/// has no table, so it is one pointer.
#[derive(Clone, Default)]
struct HashIndex(Option<Box<Table>>);

#[derive(Clone, Default)]
struct Table {
    /// The position of an entry, or [`EMPTY`]. The length is zero or a power
    /// of two.
    slots: Vec<u32>,
    /// The hash of each entry.
    hashes: Vec<u32>,
}

impl HashIndex {
    #[inline(never)]
    fn clear(&mut self) {
        if let Some(table) = &mut self.0 {
            table.slots.clear();
            table.hashes.clear();
        }
    }

    #[inline(never)]
    fn reserve(&mut self, additional: usize) {
        if additional > 0 {
            self.0.get_or_insert_default().reserve(additional);
        }
    }

    #[inline(never)]
    fn find(&self, hash: u32, eq: &mut dyn FnMut(usize) -> bool) -> Option<usize> {
        let table = self.0.as_ref()?;
        let (_, entry) = table.probe(hash, eq)?;
        (entry != EMPTY).then_some(entry as usize)
    }

    /// Returns the position of the entry. Without such an entry, adds the
    /// next position for it.
    #[inline(never)]
    fn find_or_add(&mut self, hash: u32, eq: &mut dyn FnMut(usize) -> bool) -> usize {
        let table = self.0.get_or_insert_default();
        let mut found = table.probe(hash, eq);
        if let Some((_, entry)) = found
            && entry != EMPTY
        {
            return entry as usize;
        }
        let new = table.hashes.len();
        if (new + 1) * 4 > table.slots.len() * 3 {
            table.reserve(1);
            found = table.probe(hash, &mut |_| false);
        }
        table.hashes.push(hash);
        if let Some((slot, _)) = found {
            table.slots[slot] = new as u32;
        }
        new
    }

    #[inline(never)]
    fn remove(&mut self, hash: u32, eq: &mut dyn FnMut(usize) -> bool) -> Option<usize> {
        let table = self.0.as_mut()?;
        let (slot, entry) = table.probe(hash, eq)?;
        if entry == EMPTY {
            return None;
        }
        table.remove(slot, entry as usize);
        Some(entry as usize)
    }

    #[inline(never)]
    fn rebuild(&mut self, len: usize, hash_at: &mut dyn FnMut(usize) -> u32) {
        self.clear();
        self.reserve(len);
        if let Some(table) = &mut self.0 {
            table.hashes.extend((0..len).map(hash_at));
            table.rehash(table.slots.len());
        }
    }
}

impl Table {
    /// Finds the slot of the entry or the free slot for it, and what it
    /// holds. A table without slots has none.
    fn probe(&self, hash: u32, eq: &mut dyn FnMut(usize) -> bool) -> Option<(usize, u32)> {
        let mask = self.slots.len().checked_sub(1)?;
        let mut slot = hash as usize & mask;
        loop {
            let entry = self.slots[slot];
            if entry == EMPTY || self.hashes[entry as usize] == hash && eq(entry as usize) {
                return Some((slot, entry));
            }
            slot = (slot + 1) & mask;
        }
    }

    fn reserve(&mut self, additional: usize) {
        let needed = self.hashes.len().saturating_add(additional);
        self.hashes.reserve(additional);
        let least = (needed.saturating_mul(4) / 3).saturating_add(1);
        if self.slots.len() < least {
            self.rehash(least.next_power_of_two().max(MIN_SLOTS));
        }
    }

    fn rehash(&mut self, slots: usize) {
        self.slots.clear();
        self.slots.resize(slots, EMPTY);
        let mask = slots.wrapping_sub(1);
        for (entry, &hash) in self.hashes.iter().enumerate() {
            let mut slot = hash as usize & mask;
            while self.slots[slot] != EMPTY {
                slot = (slot + 1) & mask;
            }
            self.slots[slot] = entry as u32;
        }
    }

    /// Removes the entry in `slot`. The last entry takes its position.
    fn remove(&mut self, slot: usize, entry: usize) {
        let mask = self.slots.len() - 1;
        let mut hole = slot;
        let mut scan = (hole + 1) & mask;
        loop {
            let entry = self.slots[scan];
            if entry == EMPTY {
                self.slots[hole] = EMPTY;
                break;
            }
            let ideal = self.hashes[entry as usize] as usize & mask;
            if hole.wrapping_sub(ideal) & mask < scan.wrapping_sub(ideal) & mask {
                self.slots[hole] = entry;
                hole = scan;
            }
            scan = (scan + 1) & mask;
        }
        self.hashes.swap_remove(entry);
        let last = self.hashes.len() as u32;
        if let Some(&moved) = self.hashes.get(entry) {
            let mut slot = moved as usize & mask;
            while self.slots[slot] != last {
                slot = (slot + 1) & mask;
            }
            self.slots[slot] = entry as u32;
        }
    }
}

#[derive(Clone)]
pub(crate) struct CosMap<K, V> {
    index: HashIndex,
    entries: Vec<(K, V)>,
}

impl<K, V> Default for CosMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for CosMap<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K, V> CosMap<K, V> {
    pub(crate) const fn new() -> Self {
        CosMap {
            index: HashIndex(None),
            entries: Vec::new(),
        }
    }

    pub(crate) fn with_capacity(cap: usize) -> Self {
        let mut map = Self::new();
        map.index.reserve(cap);
        map.entries.reserve(cap);
        map
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.index.clear();
        self.entries.clear();
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &K> {
        self.entries.iter().map(|(k, _)| k)
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|(_, v)| v)
    }

    pub(crate) fn into_vec(self) -> Vec<(K, V)> {
        self.entries
    }

    pub(crate) fn into_sorted_vec(mut self) -> Vec<(K, V)>
    where
        K: Ord,
    {
        self.entries.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        self.entries
    }

    pub(crate) fn sorted_refs(&self) -> Vec<(&K, &V)>
    where
        K: Ord,
    {
        let mut out: Vec<(&K, &V)> = self.iter().collect();
        out.sort_cold_fn(|a, b| a.0.cmp(b.0));
        out
    }
}

impl<K: Hash + Eq, V> CosMap<K, V> {
    fn find<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
    {
        if self.entries.is_empty() {
            return None;
        }
        let entries = &self.entries;
        self.index
            .find(hash_key(key), &mut |i| entries[i].0.borrow() == key)
    }

    /// The position of the key. It is the length of the map for a new key,
    /// and the caller then adds the entry.
    fn find_or_add(&mut self, key: &K) -> usize {
        let entries = &self.entries;
        self.index
            .find_or_add(hash_key(key), &mut |i| entries[i].0 == *key)
    }

    pub(crate) fn contains_key<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.find(key).is_some()
    }

    pub(crate) fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.find(key).map(|i| &self.entries[i].1)
    }

    pub(crate) fn get_mut<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        self.find(key).map(|i| &mut self.entries[i].1)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
        let i = self.find_or_add(&key);
        if let Some((_, old)) = self.entries.get_mut(i) {
            return Some(std::mem::replace(old, value));
        }
        self.entries.push((key, value));
        None
    }

    pub(crate) fn get_or_insert(&mut self, key: K, value: V) -> &mut V {
        self.get_or_insert_with(key, || value)
    }

    pub(crate) fn get_or_insert_with(&mut self, key: K, value: impl FnOnce() -> V) -> &mut V {
        let i = self.find_or_add(&key);
        if i == self.entries.len() {
            self.entries.push((key, value()));
        }
        &mut self.entries[i].1
    }

    pub(crate) fn get_or_default(&mut self, key: K) -> &mut V
    where
        V: Default,
    {
        self.get_or_insert_with(key, V::default)
    }

    pub(crate) fn remove<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        if self.entries.is_empty() {
            return None;
        }
        let entries = &self.entries;
        let i = self
            .index
            .remove(hash_key(key), &mut |i| entries[i].0.borrow() == key)?;
        Some(self.entries.swap_remove(i).1)
    }
}

impl<K: Hash + Eq, V> Extend<(K, V)> for CosMap<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

impl<K: Hash + Eq, V> FromIterator<(K, V)> for CosMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut map = Self::new();
        map.extend(iter);
        map
    }
}

#[derive(Clone)]
pub(crate) struct CosSet<K> {
    index: HashIndex,
    keys: Vec<K>,
}

impl<K> Default for CosSet<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: fmt::Debug> fmt::Debug for CosSet<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<K> CosSet<K> {
    pub(crate) const fn new() -> Self {
        CosSet {
            index: HashIndex(None),
            keys: Vec::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.keys.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &K> {
        self.keys.iter()
    }

    pub(crate) fn into_sorted_vec(mut self) -> Vec<K>
    where
        K: Ord,
    {
        self.keys.sort_cold();
        self.keys
    }
}

impl<K: Hash + Eq> CosSet<K> {
    #[inline(never)]
    pub(crate) fn insert(&mut self, key: K) -> bool {
        let keys = &self.keys;
        let i = self
            .index
            .find_or_add(hash_key(&key), &mut |i| keys[i] == key);
        let is_new = i == self.keys.len();
        if is_new {
            self.keys.push(key);
        }
        is_new
    }

    #[inline(never)]
    pub(crate) fn contains<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        !self.is_empty()
            && self
                .index
                .find(hash_key(key), &mut |i| self.keys[i].borrow() == key)
                .is_some()
    }

    pub(crate) fn retain(&mut self, keep: impl FnMut(&K) -> bool) {
        let before = self.keys.len();
        self.keys.keep(keep);
        if self.keys.len() != before {
            let keys = &self.keys;
            self.index.rebuild(keys.len(), &mut |i| hash_key(&keys[i]));
        }
    }
}

impl<K: Hash + Eq> Extend<K> for CosSet<K> {
    fn extend<I: IntoIterator<Item = K>>(&mut self, iter: I) {
        for k in iter {
            self.insert(k);
        }
    }
}

impl<K: Hash + Eq> FromIterator<K> for CosSet<K> {
    fn from_iter<I: IntoIterator<Item = K>>(iter: I) -> Self {
        let mut set = Self::new();
        set.extend(iter);
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_insert_get_remove_and_sorted_order() {
        let mut map = CosMap::new();
        for i in (0u32..500).rev() {
            assert_eq!(map.insert(i, i * 2), None);
        }
        assert_eq!(map.len(), 500);
        for i in 0u32..500 {
            assert_eq!(map.get(&i), Some(&(i * 2)));
        }
        for i in (0u32..500).step_by(3) {
            assert_eq!(map.insert(i, i * 3), Some(i * 2));
        }
        for i in (0u32..500).step_by(2) {
            let expected = if i % 3 == 0 { i * 3 } else { i * 2 };
            assert_eq!(map.remove(&i), Some(expected));
            assert_eq!(map.remove(&i), None);
        }
        assert_eq!(map.len(), 250);
        for i in 0u32..500 {
            if i % 2 == 0 {
                assert_eq!(map.get(&i), None);
            } else {
                let expected = if i % 3 == 0 { i * 3 } else { i * 2 };
                assert_eq!(map.get(&i), Some(&expected));
            }
        }
        for i in (0u32..500).step_by(2) {
            assert_eq!(map.insert(i, i), None);
        }
        let sorted = map.into_sorted_vec();
        assert_eq!(sorted.len(), 500);
        assert!(sorted.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn set_retain_and_borrowed_lookup() {
        let mut set: CosSet<String> = ["beta", "alpha", "gamma", "alpha"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(set.len(), 3);
        assert!(set.contains("alpha"));
        assert!(!set.contains("delta"));
        set.retain(|s| s != "beta");
        assert_eq!(set.len(), 2);
        assert!(!set.contains("beta"));
        assert!(set.contains("gamma"));
        assert_eq!(set.into_sorted_vec(), vec!["alpha", "gamma"]);
    }
}
