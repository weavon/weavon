use super::Entry;
use weavon_archive::gather::Gather as _;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;

#[derive(Default)]
pub(super) struct Entries {
    dense: Vec<Option<Entry>>,
    sparse: crate::U32Map<Entry>,
    len: usize,
}

impl Entries {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn get(&self, id: u32) -> Option<Entry> {
        match self.dense.get(id as usize) {
            Some(Some(entry)) => Some(*entry),
            _ => self.sparse.get(&id).copied(),
        }
    }

    pub(super) fn insert(&mut self, id: u32, entry: Entry) {
        let index = id as usize;
        if let Some(slot @ Some(_)) = self.dense.get_mut(index) {
            *slot = Some(entry);
        } else if self.sparse.contains_key(&id) {
            self.sparse.insert(id, entry);
        } else {
            self.len += 1;
            if index < self.dense.len() {
                *self.dense.at_mut(index) = Some(entry);
            } else if index <= dense_limit(self.len) {
                self.dense.resize(index + 1, None);
                *self.dense.at_mut(index) = Some(entry);
            } else {
                self.sparse.insert(id, entry);
            }
        }
    }

    pub(super) fn insert_if_absent(&mut self, id: u32, entry: Entry) {
        if self.get(id).is_none() {
            self.insert(id, entry);
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Entries::default();
    }

    pub(super) fn ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.sparse.keys().gather();
        for (id, entry) in (0..=u32::MAX).zip(&self.dense) {
            if entry.is_some() {
                ids.push(id);
            }
        }
        ids.sort_cold();
        ids
    }
}

fn dense_limit(entries: usize) -> usize {
    entries.saturating_mul(2).saturating_add(4096)
}
