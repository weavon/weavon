//! Finds the level of each paragraph label in one section.
//!
//! A label such as `(i)` can be a letter or a numeral, and a text file does
//! not show which. This module scores the readings of all labels of a section
//! together. It returns the best reading, and tells which labels have the same
//! address and extent in each reading that is as good as the best one.

use crate::label::{Numbering, ParagraphLabel};

const LABEL_SKIPPED: u32 = 10;
const COUNT_RESTARTED: u32 = 12;
const LIST_STARTS_LATE: u32 = 20;
const LIST_OF_ONE: u32 = 3;
const NUMERAL_COULD_BE_NEXT_LETTER: u32 = 4;

const EQUALLY_GOOD_MARGIN: u32 = LIST_OF_ONE;
const DROPPED_FROM_SEARCH_MARGIN: u32 = COUNT_RESTARTED + LIST_OF_ONE;
const MAX_LEVELS: usize = 8;
const MAX_STATES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    pub(crate) level: usize,
    pub(crate) numbering: Numbering,
    pub(crate) position: u32,
    pub(crate) until: u32,
}

pub(crate) struct Entry<'a> {
    pub(crate) label: &'a ParagraphLabel,
    pub(crate) until: Option<&'a ParagraphLabel>,
    pub(crate) optional: bool,
    pub(crate) known: Option<(usize, Numbering)>,
}

pub(crate) struct Reading {
    pub(crate) places: Vec<Option<Place>>,
    pub(crate) certain: Vec<bool>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Level {
    numbering: Numbering,
    position: u32,
    single: bool,
}

struct State {
    stack: Vec<Level>,
    cost: u32,
}

struct Edge {
    from: usize,
    cost: u32,
    place: Option<Place>,
}

struct Layer {
    costs: Vec<u32>,
    edges: Vec<Vec<Edge>>,
}

fn closing_cost(closed: &[Level]) -> u32 {
    closed
        .iter()
        .filter(|level| level.single)
        .fold(0, |cost, _| cost + LIST_OF_ONE)
}

fn cost_of(stack: &[Level], place: Place, label: &ParagraphLabel) -> Option<u32> {
    if let Some(level) = stack.get(place.level) {
        if level.numbering != place.numbering {
            return None;
        }
        let step = match place.position {
            next if next == level.position + 1 => 0,
            later if later > level.position => LABEL_SKIPPED,
            _ => COUNT_RESTARTED,
        };
        return Some(step + closing_cost(&stack[place.level + 1..]));
    }
    let Some(parent) = stack.last() else {
        return Some(if place.position == 1 {
            0
        } else {
            LIST_STARTS_LATE
        });
    };
    if parent.numbering == place.numbering {
        return None;
    }
    let next_letter = label.position_in(parent.numbering);
    Some(if place.position != 1 {
        LIST_STARTS_LATE
    } else if next_letter.is_some_and(|position| position > parent.position) {
        NUMERAL_COULD_BE_NEXT_LETTER
    } else {
        0
    })
}

fn stack_after(stack: &[Level], place: Place) -> Vec<Level> {
    let continues = stack
        .get(place.level)
        .is_some_and(|level| level.numbering == place.numbering);
    let mut after = stack[..place.level].to_vec();
    after.push(Level {
        numbering: place.numbering,
        position: place.until,
        single: !continues && place.until == place.position,
    });
    after
}

pub(crate) fn read(entries: &[Entry<'_>]) -> Reading {
    let mut states = vec![State {
        stack: Vec::new(),
        cost: 0,
    }];
    let mut layers = vec![Layer {
        costs: vec![0],
        edges: vec![Vec::new()],
    }];
    let mut overfull = false;
    for entry in entries {
        let (next, layer, dropped) = advance(&states, entry);
        states = next;
        layers.push(layer);
        overfull |= dropped;
    }
    let to_end = states
        .iter()
        .map(|state| closing_cost(&state.stack))
        .collect();
    let options = good_places(&layers, to_end);
    let places = options
        .iter()
        .map(|options| options.first().copied().flatten())
        .collect();
    let certain = if overfull {
        vec![false; entries.len()]
    } else {
        certain_labels(&options)
    };
    Reading { places, certain }
}

fn advance(states: &[State], entry: &Entry<'_>) -> (Vec<State>, Layer, bool) {
    let edges: Vec<Edge> = states
        .iter()
        .enumerate()
        .flat_map(|(from, state)| edges(from, &state.stack, entry))
        .collect();
    let total = |edge: &Edge| states[edge.from].cost + edge.cost;
    let limit = edges.iter().map(total).min().unwrap_or(0) + DROPPED_FROM_SEARCH_MARGIN;
    let mut reached: Vec<(State, Edge)> = edges
        .into_iter()
        .filter(|edge| total(edge) <= limit)
        .map(|edge| {
            let before = &states[edge.from].stack;
            let stack = edge
                .place
                .map_or_else(|| before.clone(), |place| stack_after(before, place));
            let cost = total(&edge);
            (State { stack, cost }, edge)
        })
        .collect();
    reached.sort_by(|(a, _), (b, _)| a.stack.cmp(&b.stack).then(a.cost.cmp(&b.cost)));
    let mut merged: Vec<(State, Vec<Edge>)> = Vec::new();
    for (state, edge) in reached {
        match merged.last_mut() {
            Some((last, edges)) if last.stack == state.stack => {
                if state.cost <= last.cost + EQUALLY_GOOD_MARGIN {
                    edges.push(edge);
                }
            }
            _ => merged.push((state, vec![edge])),
        }
    }
    merged.sort_by_key(|(state, _)| state.cost);
    let cheapest = merged.first().map_or(0, |(state, _)| state.cost);
    let overfull = merged
        .get(MAX_STATES)
        .is_some_and(|(state, _)| state.cost <= cheapest + EQUALLY_GOOD_MARGIN);
    merged.truncate(MAX_STATES);
    let (states, edges): (Vec<State>, Vec<Vec<Edge>>) = merged.into_iter().unzip();
    let costs = states.iter().map(|state| state.cost).collect();
    (states, Layer { costs, edges }, overfull)
}

fn good_places(layers: &[Layer], mut to_end: Vec<u32>) -> Vec<Vec<Option<Place>>> {
    let total = |cost: &u32, rest: &u32| cost.saturating_add(*rest);
    let ends = layers.last().map_or(&[][..], |layer| &layer.costs);
    let best = ends.iter().zip(&to_end).map(|(c, r)| total(c, r)).min();
    let limit = best.unwrap_or(0) + EQUALLY_GOOD_MARGIN;
    let mut on_best_path = ends
        .iter()
        .zip(&to_end)
        .position(|(cost, rest)| Some(total(cost, rest)) == best)
        .unwrap_or(0);
    let mut options = Vec::with_capacity(layers.len());
    for pair in layers.windows(2).rev() {
        let [before, layer] = pair else { continue };
        let mut rest_before = vec![u32::MAX; before.costs.len()];
        let mut best_edge: Option<(u32, &Edge)> = None;
        let mut here: Vec<Option<Place>> = Vec::new();
        for (state, edges) in layer.edges.iter().enumerate() {
            for edge in edges {
                let rest = edge.cost.saturating_add(to_end[state]);
                let through = total(&before.costs[edge.from], &rest);
                if through > limit {
                    continue;
                }
                rest_before[edge.from] = rest_before[edge.from].min(rest);
                if !here.contains(&edge.place) {
                    here.push(edge.place);
                }
                if state == on_best_path && best_edge.is_none_or(|(cost, _)| through < cost) {
                    best_edge = Some((through, edge));
                }
            }
        }
        if let Some((_, edge)) = best_edge {
            here.sort_by_key(|place| *place != edge.place);
            on_best_path = edge.from;
        }
        options.push(here);
        to_end = rest_before;
    }
    options.reverse();
    options
}

fn certain_labels(options: &[Vec<Option<Place>>]) -> Vec<bool> {
    let mut addressed = vec![false; options.len()];
    let mut bounded = vec![true; options.len()];
    let mut open: [Option<usize>; MAX_LEVELS] = [None; MAX_LEVELS];
    let mut previous: Option<usize> = None;
    for (i, places) in options.iter().enumerate() {
        let level = |place: &Option<Place>| place.map(|place| place.level);
        if places.iter().all(Option::is_none) {
            continue;
        }
        if places.contains(&None)
            && let Some(previous) = previous
        {
            bounded[previous] = false;
        }
        previous = Some(i);
        for (depth, slot) in open.iter_mut().enumerate() {
            let Some(outer) = *slot else { continue };
            let ends = places.iter().all(|p| level(p).is_some_and(|l| l <= depth));
            let goes_on = places.iter().all(|p| level(p).is_none_or(|l| l > depth));
            if !ends && !goes_on {
                bounded[outer] = false;
            }
            if !goes_on {
                *slot = None;
            }
        }
        if let [Some(place)] = places[..] {
            addressed[i] = match place.level.checked_sub(1) {
                None => true,
                Some(outer) => open[outer].is_some_and(|outer| addressed[outer]),
            };
            open[place.level] = Some(i);
        }
    }
    addressed
        .iter()
        .zip(bounded)
        .map(|(addressed, bounded)| *addressed && bounded)
        .collect()
}

fn edges(from: usize, stack: &[Level], entry: &Entry<'_>) -> Vec<Edge> {
    let mut edges = Vec::new();
    if entry.optional && entry.known.is_none() {
        edges.push(Edge {
            from,
            cost: 0,
            place: None,
        });
    }
    let mut first = None;
    for (numbering, position) in entry.label.readings() {
        let until = match entry.until {
            None => position,
            Some(label) => match label.position_in(numbering) {
                Some(until) if until > position => until,
                _ => continue,
            },
        };
        for level in 0..=stack.len().min(MAX_LEVELS - 1) {
            let place = Place {
                level,
                numbering,
                position,
                until,
            };
            first.get_or_insert(place);
            if entry.known.is_some_and(|known| known != (level, numbering)) {
                continue;
            }
            if let Some(cost) = cost_of(stack, place, entry.label) {
                let place = Some(place);
                edges.push(Edge { from, cost, place });
            }
        }
    }
    if edges.is_empty() {
        edges.push(Edge {
            from,
            cost: LIST_STARTS_LATE + closing_cost(stack),
            place: first,
        });
    }
    edges
}
