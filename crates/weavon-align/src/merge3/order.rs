//! The merge of two orders of one base sequence. It reads only indices.

use weavon_ast::align::Budget;
use weavon_ast::slicing::SliceExt as _;

use super::ConflictKind;
use crate::pairing::pair_sequences;
use crate::positions::Positions;

const MAX_MOVE_CELLS: usize = 250_000;
const MOVE_PERCENT: u32 = 80;

/// Where a side has an item of the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Link {
    pub(super) at: u32,
    pub(super) moved: bool,
    pub(super) equal: bool,
}

/// The link of each base item in one side.
#[derive(Debug, Clone)]
pub(super) struct Links {
    pub(super) of: Vec<Option<Link>>,
    pub(super) len: usize,
}

impl Links {
    pub(super) fn identity(len: usize) -> Self {
        let link = |at| {
            Some(Link {
                at,
                moved: false,
                equal: false,
            })
        };
        Self {
            of: (0..len as u32).map(link).collect(),
            len,
        }
    }

    /// Aligns two sequences by their keys, and then by `percent`. An item
    /// that `movable` accepts can have its partner at any place.
    pub(super) fn new(
        base: &[u64],
        side: &[u64],
        least: u32,
        percent: &mut dyn FnMut(usize, usize, &mut Budget<'_>) -> u32,
        movable: &dyn Fn(usize) -> bool,
        budget: &mut Budget<'_>,
    ) -> Self {
        let mut score = |i: usize, j: usize, budget: &mut Budget<'_>| {
            let percent = percent(i, j, budget);
            if percent < least { 0 } else { percent }
        };
        let mut of = vec![None; base.len()];
        let mut free: Vec<bool> = vec![true; side.len()];
        let mut link = |i: usize, j: usize, moved: bool, free: &mut [bool]| {
            *of.at_mut(i) = Some(Link {
                at: j as u32,
                moved,
                equal: false,
            });
            *free.at_mut(j) = false;
        };
        let mut left: Vec<usize> = Vec::new();
        let mut next = 0;
        for (i, j) in pair_sequences(base, side, &mut score, budget) {
            left.extend(next..i as usize);
            next = i as usize + 1;
            link(i as usize, j as usize, false, &mut free);
        }
        left.extend(next..base.len());
        left.retain(|&i| movable(i));

        let mut targets: Vec<usize> = (0..side.len()).filter(|&j| free.copy_at(j)).collect();
        let keys: Vec<u64> = targets.iter().map(|&j| side.copy_at(j)).collect();
        let mut by_key = Positions::new(&keys);
        left.retain(|&i| {
            let found = by_key.take(base.copy_at(i));
            if let Some(at) = found {
                link(i, targets.copy_at(at as usize), true, &mut free);
            }
            found.is_none()
        });
        targets.retain(|&j| free.copy_at(j));
        if left.len().saturating_mul(targets.len()) <= MAX_MOVE_CELLS {
            for i in left {
                let mut best = (MOVE_PERCENT - 1, None);
                for &j in targets.iter().filter(|&&j| free.copy_at(j)) {
                    if !budget.spend(1) {
                        break;
                    }
                    let percent = score(i, j, budget);
                    if percent > best.0 {
                        best = (percent, Some(j));
                    }
                }
                if let Some(j) = best.1 {
                    link(i, j, true, &mut free);
                }
            }
        }
        Self {
            of,
            len: side.len(),
        }
    }

    pub(super) fn mark_equal(&mut self, equal: &mut dyn FnMut(u32, u32) -> bool) {
        for (base, link) in self.of.iter_mut().enumerate() {
            if let Some(link) = link {
                link.equal = equal(base as u32, link.at);
            }
        }
    }

    fn get(&self, base: usize) -> Option<Link> {
        self.of.get(base).copied().flatten()
    }

    fn deleted(&self, base: usize) -> bool {
        base < self.of.len() && self.get(base).is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Triple {
    pub(super) base: Option<u32>,
    pub(super) ours: Option<u32>,
    pub(super) theirs: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Clash {
    pub(super) kind: ConflictKind,
    pub(super) base: Vec<u32>,
    pub(super) ours: Vec<u32>,
    pub(super) theirs: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Slot {
    One(Triple),
    Clash(Clash),
}

/// An item of a side that is not at its base place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lane {
    New(u32),
    /// The base index of a moved item.
    Moved(u32),
}

struct Side<'l> {
    links: &'l Links,
    /// The new and the moved items before each base item, and at the end.
    runs: Vec<Vec<Lane>>,
    /// The gap that has each moved item, by its base index.
    gaps: Vec<Option<usize>>,
    /// The new items that took the place of a deleted base item that the
    /// other side edited, by the base index.
    instead: Vec<Vec<u32>>,
}

impl<'l> Side<'l> {
    fn new(links: &'l Links, other: &Links) -> Self {
        let mut of: Vec<Option<(u32, bool)>> = vec![None; links.len];
        for (base, link) in links.of.iter().enumerate() {
            if let Some(link) = link {
                *of.at_mut(link.at as usize) = Some((base as u32, link.moved));
            }
        }
        let mut runs = vec![Vec::new(); links.of.len() + 1];
        let mut gaps = vec![None; links.of.len()];
        let mut gap = 0;
        for (at, base) in of.into_iter().enumerate() {
            match base {
                Some((base, false)) => gap = base as usize + 1,
                Some((base, true)) => {
                    *gaps.at_mut(base as usize) = Some(gap);
                    runs.at_mut(gap).push(Lane::Moved(base));
                }
                None => runs.at_mut(gap).push(Lane::New(at as u32)),
            }
        }
        let mut instead = vec![Vec::new(); links.of.len()];
        for (gap, run) in runs.iter_mut().enumerate() {
            let Some(items) = new_items(run).filter(|items| !items.is_empty()) else {
                continue;
            };
            let replaced = (gap..links.of.len())
                .take_while(|&base| links.get(base).is_none_or(|link| link.moved))
                .find(|&base| {
                    let edited = |link: Link| !link.equal && !link.moved;
                    links.deleted(base) && other.get(base).is_some_and(edited)
                });
            if let Some(base) = replaced {
                *instead.at_mut(base) = items;
                run.clear();
            }
        }
        Self {
            links,
            runs,
            gaps,
            instead,
        }
    }
}

/// The items of a run that has no moved item.
fn new_items(run: &[Lane]) -> Option<Vec<u32>> {
    run.iter()
        .map(|lane| match lane {
            Lane::New(at) => Some(*at),
            Lane::Moved(_) => None,
        })
        .collect()
}

/// Merges two orders of one base. `same` tells whether a new item of ours
/// and a new item of theirs are equal.
pub(super) fn merge_order(
    ours: &Links,
    theirs: &Links,
    same: &mut dyn FnMut(u32, u32) -> bool,
) -> Vec<Slot> {
    let mut merge = Order {
        ours: Side::new(ours, theirs),
        theirs: Side::new(theirs, ours),
        placed: vec![false; ours.of.len()],
        out: Vec::new(),
    };
    for base in 0..=ours.of.len() {
        merge.gap(base, same);
        merge.item(base);
    }
    merge.out
}

struct Order<'l> {
    ours: Side<'l>,
    theirs: Side<'l>,
    /// The moved base items that have their place.
    placed: Vec<bool>,
    out: Vec<Slot>,
}

impl Order<'_> {
    fn clash(&mut self, kind: ConflictKind, base: Vec<u32>, ours: Vec<u32>, theirs: Vec<u32>) {
        self.out.push(Slot::Clash(Clash {
            kind,
            base,
            ours,
            theirs,
        }));
    }

    fn gap(&mut self, gap: usize, same: &mut dyn FnMut(u32, u32) -> bool) {
        let ours = std::mem::take(self.ours.runs.at_mut(gap));
        let theirs = std::mem::take(self.theirs.runs.at_mut(gap));
        let mut equal = |(ours, theirs): (&Lane, &Lane)| match (ours, theirs) {
            (Lane::New(ours), Lane::New(theirs)) => same(*ours, *theirs),
            (ours, theirs) => ours == theirs,
        };
        let shortest = ours.len().min(theirs.len());
        let head = ours
            .iter()
            .zip(&theirs)
            .take_while(|&pair| equal(pair))
            .count();
        let tail = ours
            .iter()
            .rev()
            .zip(theirs.iter().rev())
            .take(shortest - head)
            .take_while(|&pair| equal(pair))
            .count();
        let middle = |run: &[Lane]| run.at(head..run.len() - tail).to_vec();
        self.both(ours.at(..head), theirs.at(..head));
        self.middle(gap, &middle(&ours), &middle(&theirs));
        self.both(
            ours.at(ours.len() - tail..),
            theirs.at(theirs.len() - tail..),
        );
    }

    fn both(&mut self, ours: &[Lane], theirs: &[Lane]) {
        for (ours, theirs) in ours.iter().zip(theirs) {
            match (ours, theirs) {
                (&Lane::New(ours), &Lane::New(theirs)) => self.out.push(Slot::One(Triple {
                    base: None,
                    ours: Some(ours),
                    theirs: Some(theirs),
                })),
                _ => self.lane(*ours, true),
            }
        }
    }

    fn middle(&mut self, gap: usize, ours: &[Lane], theirs: &[Lane]) {
        let around = |side: &Side<'_>| {
            let before = gap.checked_sub(1);
            before.is_some_and(|before| side.links.deleted(before)) && side.links.deleted(gap)
        };
        let base = || vec![gap as u32 - 1, gap as u32];
        match (new_items(ours), new_items(theirs)) {
            (Some(ours), Some(theirs)) if !ours.is_empty() && !theirs.is_empty() => {
                self.clash(ConflictKind::InsertInsert, Vec::new(), ours, theirs);
            }
            (Some(new), _) if !new.is_empty() && theirs.is_empty() && around(&self.theirs) => {
                self.clash(ConflictKind::InsertDelete, base(), new, Vec::new());
            }
            (_, Some(new)) if !new.is_empty() && ours.is_empty() && around(&self.ours) => {
                self.clash(ConflictKind::InsertDelete, base(), Vec::new(), new);
            }
            _ => {
                for &lane in ours {
                    self.lane(lane, true);
                }
                for &lane in theirs {
                    self.lane(lane, false);
                }
            }
        }
    }

    fn lane(&mut self, lane: Lane, is_ours: bool) {
        let base = match lane {
            Lane::New(at) => {
                self.out.push(Slot::One(Triple {
                    base: None,
                    ours: is_ours.then_some(at),
                    theirs: (!is_ours).then_some(at),
                }));
                return;
            }
            Lane::Moved(base) => base,
        };
        if std::mem::replace(self.placed.at_mut(base as usize), true) {
            return;
        }
        let ours = self.ours.links.get(base as usize).map(|link| link.at);
        let theirs = self.theirs.links.get(base as usize).map(|link| link.at);
        let gap = |side: &Side<'_>| side.gaps.copy_at(base as usize);
        let gaps = (gap(&self.ours), gap(&self.theirs));
        let kind = match gaps {
            _ if ours.is_none() || theirs.is_none() => ConflictKind::MoveDelete,
            (Some(ours), Some(theirs)) if ours != theirs => ConflictKind::MoveMove,
            _ => {
                self.out.push(Slot::One(Triple {
                    base: Some(base),
                    ours,
                    theirs,
                }));
                return;
            }
        };
        let list = |at: Option<u32>| at.into_iter().collect();
        self.clash(kind, vec![base], list(ours), list(theirs));
    }

    fn item(&mut self, base: usize) {
        let kind = ConflictKind::EditDelete;
        let index = base as u32;
        match (self.ours.links.get(base), self.theirs.links.get(base)) {
            (Some(ours), Some(theirs)) if !ours.moved && !theirs.moved => {
                self.out.push(Slot::One(Triple {
                    base: Some(index),
                    ours: Some(ours.at),
                    theirs: Some(theirs.at),
                }));
            }
            (None, Some(theirs)) if !theirs.moved && !theirs.equal => {
                let ours = std::mem::take(self.ours.instead.at_mut(base));
                self.clash(kind, vec![index], ours, vec![theirs.at]);
            }
            (Some(ours), None) if !ours.moved && !ours.equal => {
                let theirs = std::mem::take(self.theirs.instead.at_mut(base));
                self.clash(kind, vec![index], vec![ours.at], theirs);
            }
            _ => {}
        }
    }
}
