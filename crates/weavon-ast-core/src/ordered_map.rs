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

/// The largest number of entries that a lookup reads one after the other.
const SCAN: usize = 16;

/// A map from text to a value that keeps the order of insertion.
///
/// The methods have the names and the results of `BTreeMap`, with one
/// difference: the order of the entries is the order of insertion.
///
/// - A new key goes to the end.
/// - A new value for a key that is present keeps the position of the key.
/// - Two maps are equal when they have equal entries in the same order.
///
/// A lookup takes constant time. A removal moves each later entry one position
/// to the front, so use [`retain`](Self::retain) to remove many entries.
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
pub struct OrderedMap<V> {
    entries: Vec<(Text, V)>,
    /// `None` means that a lookup scans the entries.
    positions: Option<Box<Positions>>,
}

impl<V> OrderedMap<V> {
    /// Makes an empty map.
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            positions: None,
        }
    }

    /// Returns the position of `key`, or its hash when the map does not have it.
    fn find(&self, key: &str) -> Result<usize, u32> {
        match &self.positions {
            Some(positions) => positions.find(key, &|at| self.entries[at].0.as_str()),
            // Most keys differ in length, and a check of the length needs no call.
            None => self
                .entries
                .iter()
                .position(|(k, _)| k.len() == key.len() && k == key)
                .ok_or(0),
        }
    }

    /// Adds the entry of a key that [`find`](Self::find) did not find.
    fn push(&mut self, hash: u32, key: Text, value: V) -> &mut V {
        let at = self.entries.len();
        self.entries.push((key, value));
        match &mut self.positions {
            Some(positions) => positions.push(hash, at),
            None if at >= SCAN => self.index(),
            None => {}
        }
        &mut self.entries[at].1
    }

    fn index(&mut self) {
        self.positions = (self.entries.len() > SCAN).then(|| {
            Box::new(Positions::new(
                &mut self.entries.iter().map(|(k, _)| k.as_str()),
            ))
        });
    }

    fn take(&mut self, at: usize) -> (Text, V) {
        if let Some(positions) = &mut self.positions {
            positions.remove(&self.entries[at].0, at, self.entries.len());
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
    pub fn get_key_value(&self, key: &str) -> Option<(&Text, &V)> {
        let (key, value) = &self.entries[self.find(key).ok()?];
        Some((key, value))
    }

    /// Returns the value of `key` for a change.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        let at = self.find(key).ok()?;
        Some(&mut self.entries[at].1)
    }

    /// Sets the value of `key` and returns the value that it replaces.
    ///
    /// A new key goes to the end. A key that is present keeps its position.
    pub fn insert(&mut self, key: Text, value: V) -> Option<V> {
        match self.find(&key) {
            Ok(at) => Some(mem::replace(&mut self.entries[at].1, value)),
            Err(hash) => {
                self.push(hash, key, value);
                None
            }
        }
    }

    /// Returns the place of `key`, with or without a value.
    pub fn entry(&mut self, key: Text) -> Entry<'_, V> {
        match self.find(&key) {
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
    pub fn remove_entry(&mut self, key: &str) -> Option<(Text, V)> {
        let at = self.find(key).ok()?;
        Some(self.take(at))
    }

    /// Returns the first entry.
    pub fn first_key_value(&self) -> Option<(&Text, &V)> {
        self.iter().next()
    }

    /// Returns the last entry.
    pub fn last_key_value(&self) -> Option<(&Text, &V)> {
        self.iter().next_back()
    }

    /// Removes the first entry and returns it.
    pub fn pop_first(&mut self) -> Option<(Text, V)> {
        (!self.is_empty()).then(|| self.take(0))
    }

    /// Removes the last entry and returns it.
    pub fn pop_last(&mut self) -> Option<(Text, V)> {
        let last = self.len().checked_sub(1)?;
        Some(self.take(last))
    }

    /// Removes each entry for which `keep` returns `false`. The other entries
    /// keep their order.
    pub fn retain(&mut self, mut keep: impl FnMut(&Text, &mut V) -> bool) {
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
        self.entries.sort_by(|(a, _), (b, _)| a.cmp(b));
        self.index();
    }

    /// Returns the entries in order.
    pub fn iter(&self) -> Iter<'_, V> {
        Iter(self.entries.iter())
    }

    /// Returns the entries in order, with values that the caller can change.
    pub fn iter_mut(&mut self) -> IterMut<'_, V> {
        IterMut(self.entries.iter_mut())
    }

    /// Returns the keys in order.
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &Text> + ExactSizeIterator + Clone {
        self.entries.iter().map(|(key, _)| key)
    }

    /// Returns the values in the order of the keys.
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + ExactSizeIterator + Clone {
        self.entries.iter().map(|(_, value)| value)
    }

    /// Returns the values in the order of the keys, for a change.
    pub fn values_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut V> + ExactSizeIterator {
        self.entries.iter_mut().map(|(_, value)| value)
    }

    /// Returns the keys in order, without the values.
    pub fn into_keys(self) -> impl DoubleEndedIterator<Item = Text> + ExactSizeIterator {
        self.entries.into_iter().map(|(key, _)| key)
    }

    /// Returns the values in the order of the keys, without the keys.
    pub fn into_values(self) -> impl DoubleEndedIterator<Item = V> + ExactSizeIterator {
        self.entries.into_iter().map(|(_, value)| value)
    }
}

/// The place of a key in an [`OrderedMap`].
pub enum Entry<'a, V> {
    /// The map has the key.
    Occupied(OccupiedEntry<'a, V>),
    /// The map does not have the key.
    Vacant(VacantEntry<'a, V>),
}

/// The place of a key that an [`OrderedMap`] has.
pub struct OccupiedEntry<'a, V> {
    map: &'a mut OrderedMap<V>,
    at: usize,
}

/// The place of a key that an [`OrderedMap`] does not have.
pub struct VacantEntry<'a, V> {
    map: &'a mut OrderedMap<V>,
    hash: u32,
    key: Text,
}

impl<'a, V> Entry<'a, V> {
    /// Returns the key.
    pub fn key(&self) -> &Text {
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

impl<'a, V> OccupiedEntry<'a, V> {
    /// Returns the key.
    pub fn key(&self) -> &Text {
        &self.map.entries[self.at].0
    }

    /// Returns the value.
    pub fn get(&self) -> &V {
        &self.map.entries[self.at].1
    }

    /// Returns the value for a change.
    pub fn get_mut(&mut self) -> &mut V {
        &mut self.map.entries[self.at].1
    }

    /// Returns the value for a change, for as long as the borrow of the map.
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
    pub fn remove_entry(self) -> (Text, V) {
        self.map.take(self.at)
    }
}

impl<'a, V> VacantEntry<'a, V> {
    /// Returns the key.
    pub fn key(&self) -> &Text {
        &self.key
    }

    /// Returns the key and gives up the place.
    pub fn into_key(self) -> Text {
        self.key
    }

    /// Adds the key at the end of the map, and returns its value.
    pub fn insert(self, value: V) -> &'a mut V {
        self.map.push(self.hash, self.key, value)
    }
}

/// The entries of an [`OrderedMap`] in order.
pub struct Iter<'a, V>(slice::Iter<'a, (Text, V)>);

/// The entries of an [`OrderedMap`] in order, with values that the caller can change.
pub struct IterMut<'a, V>(slice::IterMut<'a, (Text, V)>);

impl<V> Clone for Iter<'_, V> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

macro_rules! iterator {
    ($name:ident, $value:ty) => {
        impl<'a, V> Iterator for $name<'a, V> {
            type Item = (&'a Text, $value);

            fn next(&mut self) -> Option<Self::Item> {
                self.0.next().map(|(key, value)| (&*key, value))
            }

            fn size_hint(&self) -> (usize, Option<usize>) {
                self.0.size_hint()
            }
        }

        impl<V> DoubleEndedIterator for $name<'_, V> {
            fn next_back(&mut self) -> Option<Self::Item> {
                self.0.next_back().map(|(key, value)| (&*key, value))
            }
        }

        impl<V> ExactSizeIterator for $name<'_, V> {}
        impl<V> FusedIterator for $name<'_, V> {}
    };
}

iterator!(Iter, &'a V);
iterator!(IterMut, &'a mut V);

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V: Clone> Clone for OrderedMap<V> {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            positions: self.positions.clone(),
        }
    }
}

impl<V: PartialEq> PartialEq for OrderedMap<V> {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl<V: Eq> Eq for OrderedMap<V> {}

impl<V: fmt::Debug> fmt::Debug for OrderedMap<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self).finish()
    }
}

/// Returns the value of a key. The program stops when the map does not have
/// the key, as with `BTreeMap`. Use [`OrderedMap::get`] for a key from a document.
impl<V> Index<&str> for OrderedMap<V> {
    type Output = V;

    #[expect(
        clippy::expect_used,
        reason = "`Index` has no other way to refuse a key"
    )]
    fn index(&self, key: &str) -> &V {
        self.get(key).expect("no entry found for key")
    }
}

impl<V> Extend<(Text, V)> for OrderedMap<V> {
    fn extend<I: IntoIterator<Item = (Text, V)>>(&mut self, entries: I) {
        for (key, value) in entries {
            self.insert(key, value);
        }
    }
}

impl<V> FromIterator<(Text, V)> for OrderedMap<V> {
    fn from_iter<I: IntoIterator<Item = (Text, V)>>(entries: I) -> Self {
        let mut map = Self::new();
        map.extend(entries);
        map
    }
}

impl<V, const N: usize> From<[(Text, V); N]> for OrderedMap<V> {
    fn from(entries: [(Text, V); N]) -> Self {
        entries.into_iter().collect()
    }
}

impl<V> From<BTreeMap<Text, V>> for OrderedMap<V> {
    fn from(map: BTreeMap<Text, V>) -> Self {
        map.into_iter().collect()
    }
}

impl<V> IntoIterator for OrderedMap<V> {
    type Item = (Text, V);
    type IntoIter = vec::IntoIter<(Text, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a, V> IntoIterator for &'a OrderedMap<V> {
    type Item = (&'a Text, &'a V);
    type IntoIter = Iter<'a, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, V> IntoIterator for &'a mut OrderedMap<V> {
    type Item = (&'a Text, &'a mut V);
    type IntoIter = IterMut<'a, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
