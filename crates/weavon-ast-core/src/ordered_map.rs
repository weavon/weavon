//! A map from text to a value that keeps the order of insertion.

mod index;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;
use std::iter::FusedIterator;
use std::ops::Index;
use std::{mem, slice, vec};

use crate::Text;
use index::Positions;

const SCAN_LIMIT: usize = 16;

/// A map from text to a value that keeps the order of insertion.
///
/// The keys are [`Text`], or another type `K` that holds text. A method with a name
/// from `BTreeMap` works as in `BTreeMap`, but the order of the entries is the
/// order of insertion.
///
/// - A new key goes to the end.
/// - A new value for a key that is present keeps the position of the key.
/// - Two maps are equal when they have equal entries in the same order.
///
/// A lookup takes constant time. A removal moves each later entry one position
/// toward the front, so use [`retain`](Self::retain) to remove many entries.
///
/// ```
/// use weavon_ast_core::OrderedMap;
///
/// let mut map = OrderedMap::from([("title".into(), 1), ("author".into(), 2)]);
/// map.insert("date".into(), 3);
/// map.insert("title".into(), 4);
/// let entries: Vec<_> = map.iter().map(|(key, value)| (key.as_str(), *value)).collect();
/// assert_eq!(entries, [("title", 4), ("author", 2), ("date", 3)]);
/// ```
pub struct OrderedMap<V, K = Text> {
    entries: Vec<(K, V)>,
    positions: Option<Box<Positions>>,
}

impl<V> OrderedMap<V> {
    /// Makes an empty map with [`Text`] keys. `OrderedMap::default` makes a map
    /// with keys of another type.
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            positions: None,
        }
    }
}

impl<V, K: AsRef<str>> OrderedMap<V, K> {
    fn find(&self, key: &str) -> Result<usize, Option<u32>> {
        match &self.positions {
            Some(positions) => positions
                .find(key, &|at| self.entries[at].0.as_ref())
                .map_err(Some),
            None => self
                .entries
                .iter()
                .position(|(k, _)| k.as_ref() == key)
                .ok_or(None),
        }
    }

    fn push(&mut self, hash: Option<u32>, key: K, value: V) -> &mut V {
        let at = self.entries.len();
        self.entries.push((key, value));
        match (&mut self.positions, hash) {
            (Some(positions), Some(hash)) => positions.push(hash, at),
            _ if at >= SCAN_LIMIT => self.index(),
            _ => {}
        }
        &mut self.entries[at].1
    }

    fn index(&mut self) {
        self.positions = (self.entries.len() > SCAN_LIMIT).then(|| {
            Box::new(Positions::new(
                &mut self.entries.iter().map(|(k, _)| k.as_ref()),
            ))
        });
    }

    fn take(&mut self, at: usize) -> (K, V) {
        if let Some(positions) = &mut self.positions {
            positions.remove(self.entries[at].0.as_ref(), at, self.entries.len());
        }
        self.entries.remove(at)
    }

    /// Returns the number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the map has no entry.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Removes each entry.
    pub fn clear(&mut self) {
        self.positions = None;
        self.entries.clear();
    }

    /// Returns `true` when the map has `key`.
    pub fn contains_key(&self, key: &str) -> bool {
        self.find(key).is_ok()
    }

    /// Returns the value of `key`.
    pub fn get(&self, key: &str) -> Option<&V> {
        self.get_key_value(key).map(|(_, value)| value)
    }

    /// Returns the entry of `key`.
    pub fn get_key_value(&self, key: &str) -> Option<(&K, &V)> {
        let (key, value) = &self.entries[self.find(key).ok()?];
        Some((key, value))
    }

    /// Returns the value of `key`, which the caller can change.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        let at = self.find(key).ok()?;
        Some(&mut self.entries[at].1)
    }

    /// Sets the value of `key` and returns the value that it replaces.
    ///
    /// A new key goes to the end. A key that is present keeps its position.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        match self.find(key.as_ref()) {
            Ok(at) => Some(mem::replace(&mut self.entries[at].1, value)),
            Err(hash) => {
                self.push(hash, key, value);
                None
            }
        }
    }

    /// Returns the place of `key`, with or without a value.
    pub fn entry(&mut self, key: K) -> Entry<'_, V, K> {
        match self.find(key.as_ref()) {
            Ok(at) => Entry::Occupied(OccupiedEntry { map: self, at }),
            Err(hash) => Entry::Vacant(VacantEntry {
                map: self,
                hash,
                key,
            }),
        }
    }

    /// Removes `key` and returns its value. The other entries keep their order.
    pub fn remove(&mut self, key: &str) -> Option<V> {
        self.remove_entry(key).map(|(_, value)| value)
    }

    /// Removes `key` and returns its entry. The other entries keep their order.
    pub fn remove_entry(&mut self, key: &str) -> Option<(K, V)> {
        let at = self.find(key).ok()?;
        Some(self.take(at))
    }

    /// Returns the first entry.
    pub fn first_key_value(&self) -> Option<(&K, &V)> {
        self.iter().next()
    }

    /// Returns the last entry.
    pub fn last_key_value(&self) -> Option<(&K, &V)> {
        self.iter().next_back()
    }

    /// Removes the first entry and returns it.
    pub fn pop_first(&mut self) -> Option<(K, V)> {
        (!self.is_empty()).then(|| self.take(0))
    }

    /// Removes the last entry and returns it.
    pub fn pop_last(&mut self) -> Option<(K, V)> {
        let last = self.len().checked_sub(1)?;
        Some(self.take(last))
    }

    /// Removes each entry for which `keep` returns `false`. The other entries
    /// keep their order.
    pub fn retain(&mut self, mut keep: impl FnMut(&K, &mut V) -> bool) {
        self.positions = None;
        self.entries.retain_mut(|(key, value)| keep(key, value));
        self.index();
    }

    /// Inserts each entry of `other` into this map. `other` is empty after that.
    pub fn append(&mut self, other: &mut Self) {
        self.extend(mem::take(other));
    }

    /// Sorts the entries by key, in the order of a `BTreeMap`.
    pub fn sort_keys(&mut self) {
        self.positions = None;
        let len = self.entries.len();
        let sift = |entries: &mut [(K, V)], mut root: usize, end: usize| loop {
            let mut child = root * 2 + 1;
            if child >= end {
                break;
            }
            if child + 1 < end && entries[child].0.as_ref() < entries[child + 1].0.as_ref() {
                child += 1;
            }
            if entries[root].0.as_ref() >= entries[child].0.as_ref() {
                break;
            }
            entries.swap(root, child);
            root = child;
        };
        for start in (0..len / 2).rev() {
            sift(&mut self.entries, start, len);
        }
        for end in (1..len).rev() {
            self.entries.swap(0, end);
            sift(&mut self.entries, 0, end);
        }
        self.index();
    }

    /// Returns the entries in order.
    pub fn iter(&self) -> Iter<'_, V, K> {
        Iter(self.entries.iter())
    }

    /// Returns the entries in order, with values that the caller can change.
    pub fn iter_mut(&mut self) -> IterMut<'_, V, K> {
        IterMut(self.entries.iter_mut())
    }

    /// Returns the keys in order.
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> + ExactSizeIterator + Clone {
        self.entries.iter().map(|(key, _)| key)
    }

    /// Returns the values in the order of the keys.
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + ExactSizeIterator + Clone {
        self.entries.iter().map(|(_, value)| value)
    }

    /// Returns the values in the order of the keys. The caller can change them.
    pub fn values_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut V> + ExactSizeIterator {
        self.entries.iter_mut().map(|(_, value)| value)
    }

    /// Returns the keys in order, without the values.
    pub fn into_keys(self) -> impl DoubleEndedIterator<Item = K> + ExactSizeIterator {
        self.entries.into_iter().map(|(key, _)| key)
    }

    /// Returns the values in the order of the keys, without the keys.
    pub fn into_values(self) -> impl DoubleEndedIterator<Item = V> + ExactSizeIterator {
        self.entries.into_iter().map(|(_, value)| value)
    }
}

/// The place of a key in an [`OrderedMap`].
pub enum Entry<'a, V, K = Text> {
    /// The map has the key.
    Occupied(OccupiedEntry<'a, V, K>),
    /// The map does not have the key.
    Vacant(VacantEntry<'a, V, K>),
}

/// The place of a key that an [`OrderedMap`] has.
pub struct OccupiedEntry<'a, V, K = Text> {
    map: &'a mut OrderedMap<V, K>,
    at: usize,
}

/// The place of a key that an [`OrderedMap`] does not have.
pub struct VacantEntry<'a, V, K = Text> {
    map: &'a mut OrderedMap<V, K>,
    hash: Option<u32>,
    key: K,
}

impl<'a, V, K: AsRef<str>> Entry<'a, V, K> {
    /// Returns the key.
    pub fn key(&self) -> &K {
        match self {
            Self::Occupied(entry) => entry.key(),
            Self::Vacant(entry) => entry.key(),
        }
    }

    /// Returns the value. An absent key gets `value` first.
    pub fn or_insert(self, value: V) -> &'a mut V {
        self.or_insert_with(|| value)
    }

    /// Returns the value. An absent key gets the result of `value` first.
    pub fn or_insert_with(self, value: impl FnOnce() -> V) -> &'a mut V {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => entry.insert(value()),
        }
    }

    /// Returns the value. An absent key gets the default value first.
    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }

    /// Changes the value of a key that is present.
    pub fn and_modify(mut self, change: impl FnOnce(&mut V)) -> Self {
        if let Self::Occupied(entry) = &mut self {
            change(entry.get_mut());
        }
        self
    }
}

impl<'a, V, K: AsRef<str>> OccupiedEntry<'a, V, K> {
    /// Returns the key.
    pub fn key(&self) -> &K {
        &self.map.entries[self.at].0
    }

    /// Returns the value.
    pub fn get(&self) -> &V {
        &self.map.entries[self.at].1
    }

    /// Returns the value, which the caller can change.
    pub fn get_mut(&mut self) -> &mut V {
        &mut self.map.entries[self.at].1
    }

    /// Returns the value, which the caller can change for as long as the borrow
    /// of the map.
    pub fn into_mut(self) -> &'a mut V {
        &mut self.map.entries[self.at].1
    }

    /// Sets the value and returns the value that it replaces.
    pub fn insert(&mut self, value: V) -> V {
        mem::replace(self.get_mut(), value)
    }

    /// Removes the entry and returns its value.
    pub fn remove(self) -> V {
        self.remove_entry().1
    }

    /// Removes the entry and returns it.
    pub fn remove_entry(self) -> (K, V) {
        self.map.take(self.at)
    }
}

impl<'a, V, K: AsRef<str>> VacantEntry<'a, V, K> {
    /// Returns the key.
    pub fn key(&self) -> &K {
        &self.key
    }

    /// Returns the key and gives up the place.
    pub fn into_key(self) -> K {
        self.key
    }

    /// Adds the key at the end of the map, and returns its value.
    pub fn insert(self, value: V) -> &'a mut V {
        self.map.push(self.hash, self.key, value)
    }
}

/// The entries of an [`OrderedMap`] in order.
pub struct Iter<'a, V, K = Text>(slice::Iter<'a, (K, V)>);

/// The entries of an [`OrderedMap`] in order, with values that the caller can change.
pub struct IterMut<'a, V, K = Text>(slice::IterMut<'a, (K, V)>);

impl<V, K> Clone for Iter<'_, V, K> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

macro_rules! iterator {
    ($name:ident, $value:ty) => {
        impl<'a, V, K> Iterator for $name<'a, V, K> {
            type Item = (&'a K, $value);

            fn next(&mut self) -> Option<Self::Item> {
                self.0.next().map(|(key, value)| (&*key, value))
            }

            fn size_hint(&self) -> (usize, Option<usize>) {
                self.0.size_hint()
            }
        }

        impl<V, K> DoubleEndedIterator for $name<'_, V, K> {
            fn next_back(&mut self) -> Option<Self::Item> {
                self.0.next_back().map(|(key, value)| (&*key, value))
            }
        }

        impl<V, K> ExactSizeIterator for $name<'_, V, K> {}
        impl<V, K> FusedIterator for $name<'_, V, K> {}
    };
}

iterator!(Iter, &'a V);
iterator!(IterMut, &'a mut V);

impl<V, K> Default for OrderedMap<V, K> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            positions: None,
        }
    }
}

impl<V: Clone, K: Clone> Clone for OrderedMap<V, K> {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            positions: self.positions.clone(),
        }
    }
}

impl<V: PartialEq, K: PartialEq> PartialEq for OrderedMap<V, K> {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl<V: Eq, K: Eq> Eq for OrderedMap<V, K> {}

impl<V: fmt::Debug, K: AsRef<str> + fmt::Debug> fmt::Debug for OrderedMap<V, K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self).finish()
    }
}

/// Returns the value of a key. Panics when the map does not have the key, as
/// `BTreeMap` does. Use [`OrderedMap::get`] for a key from a document.
impl<Q: AsRef<str> + ?Sized, V, K: AsRef<str>> Index<&Q> for OrderedMap<V, K> {
    type Output = V;

    #[expect(
        clippy::expect_used,
        reason = "`Index` has no other way to refuse a key"
    )]
    fn index(&self, key: &Q) -> &V {
        self.get(key.as_ref()).expect("no entry found for key")
    }
}

impl<V, K: AsRef<str>> Extend<(K, V)> for OrderedMap<V, K> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, entries: I) {
        for (key, value) in entries {
            self.insert(key, value);
        }
    }
}

impl<V, K: AsRef<str>> FromIterator<(K, V)> for OrderedMap<V, K> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(entries: I) -> Self {
        let mut map = Self::default();
        map.extend(entries);
        map
    }
}

impl<V, const N: usize> From<[(Text, V); N]> for OrderedMap<V> {
    fn from(entries: [(Text, V); N]) -> Self {
        entries.into_iter().collect()
    }
}

impl<V, K: AsRef<str>> From<BTreeMap<K, V>> for OrderedMap<V, K> {
    fn from(map: BTreeMap<K, V>) -> Self {
        map.into_iter().collect()
    }
}

impl<V, K> IntoIterator for OrderedMap<V, K> {
    type Item = (K, V);
    type IntoIter = vec::IntoIter<(K, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a, V, K: AsRef<str>> IntoIterator for &'a OrderedMap<V, K> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, V, K>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, V, K: AsRef<str>> IntoIterator for &'a mut OrderedMap<V, K> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, V, K>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
