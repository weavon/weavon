use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hash, Hasher};
use std::ops::Range;

use weavon_ast::Inline;
use weavon_ast::SortCold as _;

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
    slots: VecDeque<Option<Layer>>,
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

    pub(super) fn into_innermost_first(self) -> impl Iterator<Item = Layer> {
        self.slots.into_iter().rev().flatten()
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
        if self.layer_count == 0 {
            self.slots.reserve_exact(1);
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
        for (place, layer) in self.layers() {
            add_place(&mut index, place, &layer.wrapper);
        }
        self.index = Some(index);
    }

    fn places(&self) -> Range<i64> {
        self.first..self.first + self.slots.len() as i64
    }

    fn layers(&self) -> impl DoubleEndedIterator<Item = (i64, &Layer)> {
        let slots = self.slots.iter().enumerate();
        slots.filter_map(|(at, slot)| Some((self.first + at as i64, slot.as_ref()?)))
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
            for layer in inner.slots.into_iter().flatten() {
                self.push(Edge::End, layer);
            }
        }
    }

    pub(super) fn shared_places(
        &self,
        other: &Layers,
        is_shared: &dyn Fn(&Inline) -> bool,
    ) -> Vec<i64> {
        if self.layer_count <= other.layer_count {
            let shares = |layer: &Layer| {
                is_shared(&layer.wrapper) && other.first_place(&layer.wrapper).is_some()
            };
            let own = self.layers();
            return own
                .filter_map(|(place, layer)| shares(layer).then_some(place))
                .collect();
        }
        let mut places = Vec::new();
        for (place, layer) in other.layers() {
            let is_first = other.first_place(&layer.wrapper) == Some(place);
            if is_first && is_shared(&layer.wrapper) {
                places.extend(self.places_of(&layer.wrapper));
            }
        }
        places.sort_cold();
        places
    }

    pub(super) fn copies_missing_from(&self, places: &[i64], other: &Layers) -> usize {
        let copies = |layers: &Layers, wrapper: &Inline| -> usize {
            let places = layers.places_of(wrapper);
            places
                .filter_map(|place| Some(layers.get(place)?.count))
                .sum()
        };
        let layers = places.iter().filter_map(|place| {
            let wrapper = &self.get(*place)?.wrapper;
            let is_first = self.first_place(wrapper) == Some(*place);
            is_first.then(|| copies(self, wrapper).saturating_sub(copies(other, wrapper)))
        });
        layers.sum()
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
            let layers = self.layers();
            let places: Vec<i64> = layers
                .filter_map(|(place, layer)| layer.needs_content.then_some(place))
                .collect();
            self.remove_all(&mut places.into_iter());
        }
    }

    pub(super) fn split_after(&mut self, ends: fn(&Inline) -> bool) -> Layers {
        let end = self.layers().rev().find(|(_, layer)| ends(&layer.wrapper));
        let Some(end) = end.map(|(place, _)| place) else {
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
        self.places_of(wrapper).next()
    }

    fn places_of<'a>(&'a self, wrapper: &'a Inline) -> impl Iterator<Item = i64> + 'a {
        let indexed = self.index.as_ref().map(|index| {
            let places = index.get(&hash(index, wrapper));
            places.into_iter().flatten().copied()
        });
        let all = self.index.is_none().then(|| self.places());
        let places = indexed
            .into_iter()
            .flatten()
            .chain(all.into_iter().flatten());
        places.filter(|place| {
            let layer = self.get(*place);
            layer.is_some_and(|layer| layer.wrapper == *wrapper)
        })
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
