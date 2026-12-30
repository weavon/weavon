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

use weavon_core::SortCold as _;

const EMPTY: u32 = u32::MAX;
const MIN_SLOTS: usize = 8;

static HASH_SEED: OnceLock<RandomState> = OnceLock::new();

#[inline(never)]
fn new_hasher() -> DefaultHasher {
    HASH_SEED.get_or_init(RandomState::new).build_hasher()
}

fn hash_key<Q: Hash + ?Sized>(key: &Q) -> u64 {
    let mut hasher = new_hasher();
    key.hash(&mut hasher);
    hasher.finish()
}

#[derive(Clone, Default)]
struct HashIndex {
    slots: Vec<u32>,
    hashes: Vec<u64>,
}

impl HashIndex {
    #[inline(never)]
    fn clear(&mut self) {
        self.slots.clear();
        self.hashes.clear();
    }

    #[inline(never)]
    fn reserve_slots(&mut self, additional: usize) {
        let needed = self.hashes.len().saturating_add(additional);
        if needed == 0 {
            return;
        }
        let min_cap = (needed.saturating_mul(4) / 3).saturating_add(1);
        if self.slots.len() >= min_cap {
            return;
        }
        let new_cap = min_cap.next_power_of_two().max(MIN_SLOTS);
        self.rehash(new_cap);
    }

    #[inline(never)]
    fn rehash(&mut self, new_cap: usize) {
        debug_assert!(new_cap.is_power_of_two());
        self.slots.clear();
        self.slots.resize(new_cap, EMPTY);
        let mask = new_cap - 1;
        for (idx, &hash) in self.hashes.iter().enumerate() {
            let mut pos = (hash as usize) & mask;
            while self.slots[pos] != EMPTY {
                pos = (pos + 1) & mask;
            }
            self.slots[pos] = idx as u32;
        }
    }

    #[inline(never)]
    fn find(&self, hash: u64, eq: &mut dyn FnMut(usize) -> bool) -> Option<usize> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut pos = (hash as usize) & mask;
        loop {
            let entry = self.slots[pos];
            if entry == EMPTY {
                return None;
            }
            let idx = entry as usize;
            if self.hashes[idx] == hash && eq(idx) {
                return Some(idx);
            }
            pos = (pos + 1) & mask;
        }
    }

    #[inline(never)]
    fn insert_new(&mut self, hash: u64) -> usize {
        if self.slots.is_empty() || (self.hashes.len() + 1) * 4 > self.slots.len() * 3 {
            let new_cap = if self.slots.is_empty() {
                MIN_SLOTS
            } else {
                self.slots.len() * 2
            };
            self.rehash(new_cap);
        }
        let idx = self.hashes.len();
        self.hashes.push(hash);
        let mask = self.slots.len() - 1;
        let mut pos = (hash as usize) & mask;
        while self.slots[pos] != EMPTY {
            pos = (pos + 1) & mask;
        }
        self.slots[pos] = idx as u32;
        idx
    }

    #[inline(never)]
    fn remove_at(&mut self, hash: u64, eq: &mut dyn FnMut(usize) -> bool) -> Option<usize> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut pos = (hash as usize) & mask;
        let idx = loop {
            let entry = self.slots[pos];
            if entry == EMPTY {
                return None;
            }
            let idx = entry as usize;
            if self.hashes[idx] == hash && eq(idx) {
                break idx;
            }
            pos = (pos + 1) & mask;
        };

        let mut hole = pos;
        let mut scan = (hole + 1) & mask;
        loop {
            let entry = self.slots[scan];
            if entry == EMPTY {
                self.slots[hole] = EMPTY;
                break;
            }
            let ideal = (self.hashes[entry as usize] as usize) & mask;
            let dist_hole = hole.wrapping_sub(ideal) & mask;
            let dist_scan = scan.wrapping_sub(ideal) & mask;
            if dist_hole < dist_scan {
                self.slots[hole] = entry;
                hole = scan;
            }
            scan = (scan + 1) & mask;
        }

        let last = self.hashes.len() - 1;
        self.hashes.swap_remove(idx);
        if idx != last {
            let moved_hash = self.hashes[idx];
            let mut p = (moved_hash as usize) & mask;
            loop {
                if self.slots[p] == last as u32 {
                    self.slots[p] = idx as u32;
                    break;
                }
                p = (p + 1) & mask;
            }
        }
        Some(idx)
    }

    #[inline(never)]
    fn rebuild(&mut self, len: usize, hash_at: &mut dyn FnMut(usize) -> u64) {
        self.hashes.clear();
        self.hashes.reserve(len);
        for i in 0..len {
            self.hashes.push(hash_at(i));
        }
        if len == 0 {
            self.slots.clear();
            return;
        }
        let min_cap = (len.saturating_mul(4) / 3).saturating_add(1);
        let new_cap = min_cap.next_power_of_two().max(MIN_SLOTS);
        self.rehash(new_cap);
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
            index: HashIndex {
                slots: Vec::new(),
                hashes: Vec::new(),
            },
            entries: Vec::new(),
        }
    }

    pub(crate) fn with_capacity(cap: usize) -> Self {
        let mut map = Self::new();
        map.index.reserve_slots(cap);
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
        self.entries.sort_cold_by(|a, b| a.0.cmp(&b.0));
        self.entries
    }

    pub(crate) fn sorted_refs(&self) -> Vec<(&K, &V)>
    where
        K: Ord,
    {
        let mut out: Vec<(&K, &V)> = self.iter().collect();
        out.sort_cold_by(|a, b| a.0.cmp(b.0));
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
        let hash = hash_key(key);
        self.index
            .find(hash, &mut |i| self.entries[i].0.borrow() == key)
    }

    fn locate(&self, key: &K) -> Result<usize, u64> {
        let hash = hash_key(key);
        match self.index.find(hash, &mut |i| self.entries[i].0 == *key) {
            Some(i) => Ok(i),
            None => Err(hash),
        }
    }

    fn push_new(&mut self, hash: u64, key: K, value: V) -> usize {
        let i = self.index.insert_new(hash);
        self.entries.push((key, value));
        i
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
        match self.locate(&key) {
            Ok(i) => Some(std::mem::replace(&mut self.entries[i].1, value)),
            Err(hash) => {
                self.push_new(hash, key, value);
                None
            }
        }
    }

    pub(crate) fn get_or_insert(&mut self, key: K, value: V) -> &mut V {
        let i = match self.locate(&key) {
            Ok(i) => i,
            Err(hash) => self.push_new(hash, key, value),
        };
        &mut self.entries[i].1
    }

    pub(crate) fn get_or_insert_with(&mut self, key: K, value: impl FnOnce() -> V) -> &mut V {
        let i = match self.locate(&key) {
            Ok(i) => i,
            Err(hash) => {
                let val = value();
                self.push_new(hash, key, val)
            }
        };
        &mut self.entries[i].1
    }

    pub(crate) fn get_or_default(&mut self, key: K) -> &mut V
    where
        V: Default,
    {
        let i = match self.locate(&key) {
            Ok(i) => i,
            Err(hash) => self.push_new(hash, key, V::default()),
        };
        &mut self.entries[i].1
    }

    pub(crate) fn remove<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        if self.entries.is_empty() {
            return None;
        }
        let hash = hash_key(key);
        let idx = self
            .index
            .remove_at(hash, &mut |i| self.entries[i].0.borrow() == key)?;
        Some(self.entries.swap_remove(idx).1)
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
pub(crate) struct CosSet<K>(CosMap<K, ()>);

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
        CosSet(CosMap::new())
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &K> {
        self.0.keys()
    }

    pub(crate) fn into_sorted_vec(self) -> Vec<K>
    where
        K: Ord,
    {
        let mut out: Vec<K> = self.0.entries.into_iter().map(|(k, ())| k).collect();
        out.sort_cold();
        out
    }
}

impl<K: Hash + Eq> CosSet<K> {
    pub(crate) fn insert(&mut self, key: K) -> bool {
        self.0.insert(key, ()).is_none()
    }

    pub(crate) fn contains<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.0.contains_key(key)
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        let before = self.0.entries.len();
        self.0.entries.keep(|(k, ())| keep(k));
        if self.0.entries.len() != before {
            let entries = &self.0.entries;
            self.0
                .index
                .rebuild(entries.len(), &mut |i| hash_key(&entries[i].0));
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
