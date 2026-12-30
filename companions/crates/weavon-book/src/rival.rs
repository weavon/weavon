use crate::Result;
use alloc::{collections::BinaryHeap, vec::Vec};
use core::cmp::Reverse;
use weavon_base::{BoundedVec, Fuel};
use weavon_flow::{
    CompletionBounds, IncrementalBook, PageDpState, optimize::EnumeratedPageStep,
    optimize::enumerate_page_transitions_into,
};

/// Cuts tried from the end of the book, rivals kept at a cut, and pages expanded for each cut.
pub(crate) const CUTS: usize = 8;
const KEPT: usize = 2;
const EXPANSIONS: usize = 256;

/// A page start of the chosen path in the last chapter.
#[derive(Clone, Copy)]
pub(crate) struct Cut {
    pub prefix: u128,
    pub page: usize,
    pub block: usize,
    pub state: PageDpState,
    pub chosen: EnumeratedPageStep,
}

/// The rest of a legal layout that leaves the chosen path at a cut.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Tail {
    pub cost: u128,
    pub breaks: Vec<u64>,
    pub first: u128,
    pub block: usize,
    pub state: PageDpState,
}

pub(crate) struct Search<'a> {
    pub book: &'a IncrementalBook,
    pub bounds: &'a CompletionBounds<'a>,
    pub base: usize,
}

impl Search<'_> {
    /// The cheapest rivals at the last cut that has one, with the cut they leave from.
    pub fn nearest(
        &self,
        cuts: &[Cut],
        ends: &[u64],
        f: &mut Fuel,
    ) -> Result<Option<(Cut, Vec<Tail>)>> {
        for cut in cuts.iter().rev().take(CUTS) {
            let found = self.leaving(cut, &ends[cut.page..], f)?;
            if !found.is_empty() {
                return Ok(Some((*cut, found.into_vec())));
            }
        }
        Ok(None)
    }

    fn leaving(&self, cut: &Cut, chosen: &[u64], f: &mut Fuel) -> Result<BoundedVec<Tail>> {
        let chapter = self.book.chapter_count() - 1;
        let blocks = self.book.chapter_blocks(chapter).unwrap_or_default();
        let mut found: BoundedVec<Tail> = BoundedVec::new();
        let mut edges = BoundedVec::new();
        let mut open = BinaryHeap::new();
        let mut next = Some(Tail {
            cost: 0,
            breaks: Vec::new(),
            first: 0,
            block: cut.block,
            state: cut.state,
        });
        for _ in 0..EXPANSIONS {
            let Some(at) = next.take() else {
                break;
            };
            if at.block == blocks.len()
                && at.state.boundary.is_flushed()
                && at.state.continuation_slots == 0
            {
                if at.breaks != chosen && found.iter().all(|t| t.breaks != at.breaks) {
                    found.push(at, f)?;
                    if found.len() == KEPT {
                        break;
                    }
                }
            } else {
                while edges.pop().is_some() {}
                enumerate_page_transitions_into(
                    blocks,
                    at.block,
                    at.state,
                    self.book.config(),
                    &self.book.committed_solution().target_digits,
                    &mut edges,
                    f,
                )?;
                let root = at.breaks.is_empty();
                for edge in edges.iter().filter(|e| !root || **e != cut.chosen) {
                    let end = edge.step.end_block;
                    let Some(rest) = self.bounds.after(chapter, end, &edge.next_state)? else {
                        continue;
                    };
                    let cost = at.cost.saturating_add(edge.step.page_cost);
                    let depth = at.breaks.len() + 1;
                    f.reserve(2 * size_of::<Reverse<(u128, Tail)>>() + depth * size_of::<u64>())?;
                    let mut breaks = Vec::with_capacity(depth);
                    breaks.extend_from_slice(&at.breaks);
                    breaks.push(((self.base + end) as u64).saturating_add(edge.step.page));
                    let tail = Tail {
                        cost,
                        breaks,
                        first: if root { cost } else { at.first },
                        block: end,
                        state: edge.next_state,
                    };
                    open.push(Reverse((cost.saturating_add(rest), tail)));
                }
            }
            next = open.pop().map(|Reverse((_, tail))| tail);
        }
        Ok(found)
    }
}
