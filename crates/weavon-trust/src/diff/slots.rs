use std::collections::BTreeMap;

use weavon_cos::ObjRef;

pub(super) type Place = [i64; 2];

/// Gives the next free number to each new place of an object.
#[derive(Default)]
pub(super) struct Slots(BTreeMap<(Option<ObjRef>, Place), usize>);

impl Slots {
    pub(super) fn of(&mut self, object: Option<ObjRef>, place: Place) -> usize {
        let next = self.0.len();
        *self.0.entry((object, place)).or_insert(next)
    }

    pub(super) fn get(&self, place: Place) -> Option<usize> {
        self.0.get(&(None, place)).copied()
    }

    /// Returns the places in their order, each one with its number.
    pub(super) fn places(&self) -> impl Iterator<Item = (Place, usize)> {
        self.0.iter().map(|(&(_, place), &slot)| (place, slot))
    }
}
