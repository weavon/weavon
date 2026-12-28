//! Definitions that end with their TeX group, as in TeX: a local
//! definition is undone at the end of the group, a global one stays.

use std::collections::HashMap;

use weavon_ast::Text;

/// Inline-vec threshold before promoting to a `HashMap`. Most LaTeX documents
/// define only a handful of macros (e.g., `\labelenumi`), so linear scan over
/// up to 8 entries avoids hashing and bucket allocation altogether while
/// preserving O(1) lookup for macro-heavy documents.
const SMALL_LIMIT: usize = 8;

#[derive(Debug, Clone)]
enum Store<V> {
    Small(Vec<(Text, (V, u32))>),
    Map(HashMap<Text, (V, u32)>),
}

impl<V> Default for Store<V> {
    fn default() -> Self {
        Self::Small(Vec::new())
    }
}

impl<V> Store<V> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Small(entries) => entries.len(),
            Self::Map(map) => map.len(),
        }
    }

    #[inline]
    fn get(&self, name: &str) -> Option<&(V, u32)> {
        match self {
            Self::Small(entries) => {
                let len = name.len();
                for (key, val) in entries {
                    if key.len() == len && key == name {
                        return Some(val);
                    }
                }
                None
            }
            Self::Map(map) => map.get(name),
        }
    }

    #[inline]
    fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    #[inline(never)]
    fn insert(&mut self, name: Text, value: (V, u32)) -> Option<(V, u32)> {
        match self {
            Self::Small(entries) => {
                let len = name.len();
                for (key, slot) in entries.iter_mut() {
                    if key.len() == len && *key == name {
                        return Some(std::mem::replace(slot, value));
                    }
                }
                if entries.len() < SMALL_LIMIT {
                    entries.push((name, value));
                    return None;
                }
                let mut map = HashMap::with_capacity(entries.len() + 1);
                for (k, v) in std::mem::take(entries) {
                    map.insert(k, v);
                }
                let old = map.insert(name, value);
                *self = Self::Map(map);
                old
            }
            Self::Map(map) => map.insert(name, value),
        }
    }

    #[inline(never)]
    fn remove(&mut self, name: &str) {
        match self {
            Self::Small(entries) => {
                if let Some(pos) = entries.iter().position(|(k, _)| k == name) {
                    entries.swap_remove(pos);
                }
            }
            Self::Map(map) => {
                map.remove(name);
            }
        }
    }

    fn for_each_mut(&mut self, mut f: impl FnMut(&mut V)) {
        match self {
            Self::Small(entries) => {
                for (_, (value, _)) in entries {
                    f(value);
                }
            }
            Self::Map(map) => {
                for (value, _) in map.values_mut() {
                    f(value);
                }
            }
        }
    }
}

/// A table of definitions with the save stack of TeX. Each value carries
/// the group level of its definition; level 0 is the document level and
/// the level of each global definition.
#[derive(Debug, Clone)]
pub struct Scoped<V> {
    values: Store<V>,
    saved: Vec<Saved<V>>,
    /// Conservative bitmask of the first ASCII byte of every key ever defined
    /// in this table (bit 127 covers any non-ASCII leading byte).
    first_bytes: u128,
    /// Fast boolean flag indicating whether at least one entry is currently active.
    has_entries: bool,
}

/// The value that a local definition replaced.
#[derive(Debug, Clone)]
struct Saved<V> {
    /// The group level of the local definition.
    level: u32,
    name: Text,
    /// The value and its level before the definition.
    old: Option<(V, u32)>,
}

impl<V> Default for Scoped<V> {
    fn default() -> Self {
        Self {
            values: Store::default(),
            saved: Vec::new(),
            first_bytes: 0,
            has_entries: false,
        }
    }
}

impl<V> Scoped<V> {
    #[inline(always)]
    pub fn active_first_byte_mask(&self) -> u128 {
        if self.has_entries {
            self.first_bytes
        } else {
            0
        }
    }

    #[inline(always)]
    pub fn may_contain_byte(&self, b: u8) -> bool {
        self.has_entries && (self.first_bytes & (1u128 << b.min(127))) != 0
    }
    #[inline]
    pub fn get(&self, name: &str) -> Option<&V> {
        if !self.has_entries {
            return None;
        }
        self.values.get(name).map(|(value, _)| value)
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        !self.has_entries
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    #[inline]
    pub fn contains_key(&self, name: &str) -> bool {
        self.has_entries && self.values.contains_key(name)
    }

    pub fn for_each_mut(&mut self, mut f: impl FnMut(&mut V)) {
        self.values.for_each_mut(&mut f);
        for saved in &mut self.saved {
            if let Some((value, _)) = &mut saved.old {
                f(value);
            }
        }
    }

    /// Defines `name` in the group at `level`, or at level 0 when `global`.
    pub fn define(&mut self, name: Text, value: V, level: u32, global: bool) {
        if let Some(&b) = name.as_bytes().first() {
            self.first_bytes |= 1u128 << b.min(127);
        }
        self.has_entries = true;
        let level = if global { 0 } else { level };
        if level == 0 {
            self.values.insert(name, (value, 0));
            return;
        }
        let old = self.values.insert(name.clone(), (value, level));
        if old.as_ref().is_none_or(|(_, at)| *at != level) {
            self.saved.push(Saved { level, name, old });
        }
    }

    #[inline]
    pub fn has_saved_above(&self, level: u32) -> bool {
        self.saved.last().is_some_and(|saved| saved.level > level)
    }

    /// Ends each group deeper than `level`: each local definition there
    /// gives back the value before it. A value that a global definition
    /// set stays. It gives true when a local definition ended.
    #[inline]
    pub fn end_groups(&mut self, level: u32) -> bool {
        self.end_groups_with(level, |_, _, _| {})
    }

    #[inline(never)]
    pub fn end_groups_with(
        &mut self,
        level: u32,
        mut ended: impl FnMut(&Text, &V, Option<&V>),
    ) -> bool {
        if self.saved.is_empty() {
            return false;
        }
        let mut popped = false;
        while self.saved.last().is_some_and(|saved| saved.level > level) {
            let Some(Saved { name, old, .. }) = self.saved.pop() else {
                break;
            };
            popped = true;
            match self.values.get(&name) {
                Some((_, 0)) => continue,
                Some((value, _)) => ended(&name, value, old.as_ref().map(|(value, _)| value)),
                None => {}
            }
            match old {
                Some(old) => {
                    self.values.insert(name, old);
                }
                None => self.values.remove(&name),
            }
        }
        if popped {
            self.has_entries = self.values.len() > 0;
            if !self.has_entries {
                self.first_bytes = 0;
            }
        }
        popped
    }
}

#[cfg(test)]
mod tests {
    use super::Scoped;

    #[test]
    fn a_group_undoes_its_local_definitions_and_keeps_global_ones() {
        let mut table = Scoped::default();
        table.define("a".into(), 1, 0, false);
        table.define("a".into(), 2, 1, false);
        table.define("b".into(), 3, 1, false);
        table.define("c".into(), 4, 2, true);
        table.define("a".into(), 5, 2, false);
        table.end_groups(1);
        assert_eq!(table.get("a"), Some(&2));
        table.end_groups(0);
        assert_eq!(table.get("a"), Some(&1));
        assert_eq!(table.get("b"), None);
        assert_eq!(table.get("c"), Some(&4));
    }

    #[test]
    fn a_global_definition_replaces_the_value_of_each_outer_group() {
        let mut table = Scoped::default();
        table.define("a".into(), 1, 1, false);
        table.define("a".into(), 2, 2, true);
        table.define("a".into(), 3, 2, false);
        table.end_groups(1);
        assert_eq!(table.get("a"), Some(&2));
        table.end_groups(0);
        assert_eq!(table.get("a"), Some(&2));
    }
}
