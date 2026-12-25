use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, Hasher};
use std::ops::Range;

use weavon_ast::Inline;
use weavon_ast::SortCold as _;

use super::deque::Deque;

const MAX_SCAN: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    Start,
    End,
}

/// `count` equal wrappers, each directly in the one before it. `wrapper` has
/// no children.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Layer {
    pub(super) wrapper: Inline,
    pub(super) count: usize,
    pub(super) needs_content: bool,
}

type Index = HashMap<u64, Vec<i64>>;

/// Nested wrappers, from the outer one to the inner one.
#[derive(Debug, Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Layers {
    /// A removed layer leaves an empty slot, so that the places of the other
    /// layers stay valid until `drop_empty_slots`. After it, the first and the
    /// last slot are never empty.
    slots: Deque<Option<Layer>>,
    first: i64,
    layer_count: usize,
    index: Option<Box<Index>>,
    depth: usize,
    needing_content: usize,
}

impl Layers {
    pub(super) fn is_empty(&self) -> bool {
        self.layer_count == 0
    }

    pub(super) fn depth(&self) -> usize {
        self.depth
    }

    pub(super) fn into_innermost_first(self) -> Vec<Layer> {
        self.slots.into_rev_vec().into_iter().flatten().collect()
    }

    pub(super) fn push(&mut self, edge: Edge, layer: Layer) {
        self.depth += layer.count;
        let beside = match edge {
            Edge::Start => self.slots.front_mut(),
            Edge::End => self.slots.back_mut(),
        };
        if let Some(Some(beside)) = beside
            && beside.wrapper == layer.wrapper
        {
            beside.count += layer.count;
            return;
        }
        self.layer_count += 1;
        self.needing_content += usize::from(layer.needs_content);
        let place = match edge {
            Edge::Start => {
                self.first -= 1;
                self.first
            }
            Edge::End => self.places().end,
        };
        if let Some(index) = &mut self.index {
            add_place(index, place, &layer.wrapper);
        }
        match edge {
            Edge::Start => self.slots.push_front(Some(layer)),
            Edge::End => self.slots.push_back(Some(layer)),
        }
        if self.index.is_none() && self.layer_count > MAX_SCAN {
            self.make_index();
        }
    }

    fn make_index(&mut self) {
        let mut index = Box::new(Index::new());
        for at in 0..self.slots.len() {
            if let Some(Some(layer)) = self.slots.get(at) {
                add_place(&mut index, self.first + at as i64, &layer.wrapper);
            }
        }
        self.index = Some(index);
    }

    fn places(&self) -> Range<i64> {
        self.first..self.first + self.slots.len() as i64
    }

    fn slot(&self, place: i64) -> usize {
        usize::try_from(place - self.first).unwrap_or(usize::MAX)
    }

    fn get(&self, place: i64) -> Option<&Layer> {
        self.slots.get(self.slot(place))?.as_ref()
    }

    pub(super) fn append(&mut self, mut inner: Layers) {
        if self.layer_count < inner.layer_count {
            for layer in std::mem::take(self).into_innermost_first() {
                inner.push(Edge::Start, layer);
            }
            *self = inner;
        } else {
            for layer in inner.slots.into_vec().into_iter().flatten() {
                self.push(Edge::End, layer);
            }
        }
    }

    pub(super) fn shared_places(
        &self,
        other: &Layers,
        is_shared: &dyn Fn(&Inline) -> bool,
    ) -> Vec<i64> {
        let mut places = Vec::new();
        if self.layer_count <= other.layer_count {
            for at in 0..self.slots.len() {
                if let Some(Some(layer)) = self.slots.get(at)
                    && is_shared(&layer.wrapper)
                    && other.first_place(&layer.wrapper).is_some()
                {
                    places.push(self.first + at as i64);
                }
            }
            return places;
        }
        for at in 0..other.slots.len() {
            if let Some(Some(layer)) = other.slots.get(at) {
                let place = other.first + at as i64;
                if other.first_place(&layer.wrapper) == Some(place) && is_shared(&layer.wrapper) {
                    self.push_places(&layer.wrapper, &mut places);
                }
            }
        }
        places.sort_cold();
        places
    }

    pub(super) fn copies_missing_from(&self, places: &[i64], other: &Layers) -> usize {
        let mut missing = 0;
        for &place in places {
            if let Some(layer) = self.get(place)
                && self.first_place(&layer.wrapper) == Some(place)
            {
                let own = self.copy_count(&layer.wrapper);
                let theirs = other.copy_count(&layer.wrapper);
                missing += own.saturating_sub(theirs);
            }
        }
        missing
    }

    #[inline(never)]
    pub(super) fn remove_all(&mut self, places: &mut dyn Iterator<Item = i64>) -> Vec<Layer> {
        let removed = places.filter_map(|place| self.remove(place));
        let removed = removed.collect();
        self.drop_empty_slots();
        removed
    }

    fn remove(&mut self, place: i64) -> Option<Layer> {
        let slot = self.slot(place);
        let layer = self.slots.get_mut(slot)?.take()?;
        self.layer_count -= 1;
        self.depth -= layer.count;
        self.needing_content -= usize::from(layer.needs_content);
        if let Some(index) = &mut self.index {
            let hash = hash(index, &layer.wrapper);
            if let Some(places) = index.get_mut(&hash)
                && let Ok(at) = places.binary_search(&place)
            {
                places.remove(at);
                if places.is_empty() {
                    index.remove(&hash);
                }
            }
        }
        Some(layer)
    }

    fn drop_empty_slots(&mut self) {
        while let Some(None) = self.slots.front() {
            self.slots.pop_front();
            self.first += 1;
        }
        while let Some(None) = self.slots.back() {
            self.slots.pop_back();
        }
        if self.slots.len() > 2 * self.layer_count + MAX_SCAN {
            self.slots.retain(Option::is_some);
            self.make_index();
        }
    }

    pub(super) fn remove_outermost_copies(&mut self, wrapper: &Inline, mut count: usize) {
        while count > 0
            && let Some(place) = self.first_place(wrapper)
            && let slot = self.slot(place)
            && let Some(Some(layer)) = self.slots.get_mut(slot)
        {
            if layer.count > count {
                layer.count -= count;
                self.depth -= count;
                return;
            }
            count -= layer.count;
            self.remove_all(&mut std::iter::once(place));
        }
    }

    pub(super) fn remove_needing_content(&mut self) {
        if self.needing_content > 0 {
            let mut places = Vec::new();
            for at in 0..self.slots.len() {
                if let Some(Some(layer)) = self.slots.get(at)
                    && layer.needs_content
                {
                    places.push(self.first + at as i64);
                }
            }
            self.remove_all(&mut places.into_iter());
        }
    }

    pub(super) fn split_after(&mut self, ends: fn(&Inline) -> bool) -> Layers {
        let mut end = None;
        for at in (0..self.slots.len()).rev() {
            if let Some(Some(layer)) = self.slots.get(at)
                && ends(&layer.wrapper)
            {
                end = Some(self.first + at as i64);
                break;
            }
        }
        let Some(end) = end else {
            return std::mem::take(self);
        };
        let mut inner = Layers::default();
        for layer in self.remove_all(&mut (end + 1..self.places().end).rev()) {
            inner.push(Edge::Start, layer);
        }
        inner
    }

    pub(super) fn any_stays_empty(&self) -> bool {
        self.needing_content < self.layer_count
    }

    fn first_place(&self, wrapper: &Inline) -> Option<i64> {
        if let Some(index) = &self.index {
            for &place in index.get(&hash(index, wrapper))? {
                if self.get(place).is_some_and(|l| l.wrapper == *wrapper) {
                    return Some(place);
                }
            }
            return None;
        }
        self.places()
            .find(|&place| self.get(place).is_some_and(|l| l.wrapper == *wrapper))
    }

    fn push_places(&self, wrapper: &Inline, out: &mut Vec<i64>) {
        if let Some(index) = &self.index {
            if let Some(places) = index.get(&hash(index, wrapper)) {
                for &place in places {
                    if self.get(place).is_some_and(|l| l.wrapper == *wrapper) {
                        out.push(place);
                    }
                }
            }
            return;
        }
        for place in self.places() {
            if self.get(place).is_some_and(|l| l.wrapper == *wrapper) {
                out.push(place);
            }
        }
    }

    fn copy_count(&self, wrapper: &Inline) -> usize {
        let mut total = 0;
        if let Some(index) = &self.index {
            if let Some(places) = index.get(&hash(index, wrapper)) {
                for &place in places {
                    if let Some(layer) = self.get(place)
                        && layer.wrapper == *wrapper
                    {
                        total += layer.count;
                    }
                }
            }
            return total;
        }
        for place in self.places() {
            if let Some(layer) = self.get(place)
                && layer.wrapper == *wrapper
            {
                total += layer.count;
            }
        }
        total
    }
}

fn add_place(index: &mut Index, place: i64, wrapper: &Inline) {
    let places = index.entry(hash(index, wrapper)).or_default();
    match places.first() {
        Some(&first) if place < first => places.insert(0, place),
        _ => places.push(place),
    }
}

fn hash(index: &Index, wrapper: &Inline) -> u64 {
    let mut hasher = index.hasher().build_hasher();
    std::mem::discriminant(wrapper).hash(&mut hasher);
    match wrapper {
        Inline::Span(b) => b.0.hash(&mut hasher),
        Inline::Link(b) => (&b.0, &b.2).hash(&mut hasher),
        _ => {}
    }
    hasher.finish()
}
