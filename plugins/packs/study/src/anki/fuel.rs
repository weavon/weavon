//! The fuel of the notes and the cards of a collection.
//!
//! The budget of the run fits the restricted limit of a host. A collection with
//! many usual notes can use more fuel than this budget, and it fits the default
//! limit. So the fuel of usual notes waits. The run takes the waiting fuel when
//! the collection is not usual, and then the collection must fit the budget.

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

use crate::entity;

use super::field::Units;
use super::{UNITS, collection};

/// The fuel of a run that fits the default limit.
const MAX_UNITS: u64 = 49_000_000;
/// The fuel of a run at the end of its notes, before the first text. A larger
/// collection must fit the budget, so the restricted limit does not end its run.
const MAX_UNITS_WITH_NOTES: u64 = 24_000_000;
/// The fuel that the database takes for the row of a note, for a byte of its
/// text, and for the row of a card.
const UNITS_PER_NOTE_ROW: u64 = 800;
const UNITS_PER_READ_BYTE: u64 = 16;
const UNITS_PER_CARD_ROW: u64 = 1_100;
const UNITS_PER_CARD: u64 =
    UNITS_PER_CARD_ROW + collection::UNITS_PER_CARD + collection::UNITS_PER_SORTED_CARD;
/// The other measured fuel of a note, and the fuel of each of its fields.
const UNITS_PER_NOTE: u64 = 1_500;
const UNITS_PER_FIELD: u64 = 950;
/// A usual note has this number of cards or less.
const USUAL_CARDS: usize = 2;
/// A usual note has a text of this length or less. The fuel of its words, marks,
/// and fields together is `USUAL_STEPS` or less.
const USUAL_BYTES: usize = 10_000;
const USUAL_STEPS: u64 = 300_000;
/// More than the fuel of a usual note.
const USUAL_NOTE: u64 = 2_000_000;
/// The fuel above the fuel of usual notes that a usual collection can have.
const MAX_UNUSUAL: u64 = 1_000_000;

pub(super) struct NoteFuel<'w> {
    work: &'w Work,
    waiting: u64,
    unusual: u64,
    is_usual: bool,
    has_table: bool,
}

impl<'w> NoteFuel<'w> {
    /// Starts the count for a collection with `notes` and `cards`. When the
    /// collection can be usual, the budget first gets the fuel that the rows of
    /// the notes and of the usual cards take later.
    pub(super) fn new(work: &'w Work, notes: usize, cards: usize) -> Self {
        let usual_cards = cards.min(notes.saturating_mul(USUAL_CARDS));
        let units = |count: usize, units: u64| (count as u64).saturating_mul(units);
        let unusual = units(cards - usual_cards, UNITS_PER_CARD);
        let spent = UNITS.saturating_sub(work.left());
        let is_usual = spent.saturating_add(units(notes, UNITS_PER_NOTE_ROW + UNITS_PER_NOTE))
            <= MAX_UNITS_WITH_NOTES
            && unusual <= MAX_UNUSUAL;
        let waiting = if is_usual {
            units(notes, UNITS_PER_NOTE_ROW) + units(usual_cards, UNITS_PER_CARD)
        } else {
            0
        };
        work.give_back(waiting);
        NoteFuel {
            work,
            waiting,
            unusual,
            is_usual,
            has_table: false,
        }
    }

    /// The most units of a note. A note with more units passes the limit.
    pub(super) fn max_note(&self) -> u64 {
        self.work.left() + USUAL_NOTE + MAX_UNUSUAL
    }

    /// Takes the fuel to write the texts of a note.
    pub(super) fn note(&mut self, texts: &Units) -> Result<(), Failure> {
        let steps = texts.steps + UNITS_PER_NOTE + texts.fields as u64 * UNITS_PER_FIELD;
        let usual = steps.min(USUAL_STEPS) + texts.of_bytes(USUAL_BYTES);
        let read = texts.len(USUAL_BYTES) as u64 * UNITS_PER_READ_BYTE;
        self.work.give_back(read);
        self.waiting += read;
        if texts.needs_table && !self.has_table {
            self.has_table = true;
            self.waiting += entity::UNITS_PER_TABLE;
        }
        self.spend(usual, steps + texts.of_bytes(usize::MAX) - usual)
    }

    /// Takes the fuel of steps that a usual collection does not have.
    pub(super) fn unusual(&mut self, steps: usize, units: u64) -> Result<(), Failure> {
        self.spend(0, (steps as u64).saturating_mul(units))
    }

    fn spend(&mut self, usual: u64, unusual: u64) -> Result<(), Failure> {
        self.work.spend(1, unusual)?;
        self.unusual = self.unusual.saturating_add(unusual);
        self.waiting += usual;
        if self.is_usual && self.unusual <= MAX_UNUSUAL {
            return self.check();
        }
        self.is_usual = false;
        self.take()
    }

    fn take(&mut self) -> Result<(), Failure> {
        self.work.spend(1, std::mem::take(&mut self.waiting))
    }

    fn check(&self) -> Result<(), Failure> {
        let fits = self.waiting <= self.work.left().saturating_add(MAX_UNITS - UNITS);
        fits.then_some(()).ok_or(Failure::Limit)
    }

    /// Ends the count. When the waiting fuel is more than the budget has, the
    /// other steps of the run have `MAX_UNUSUAL` units or less.
    pub(super) fn end(mut self) -> Result<(), Failure> {
        if self.waiting <= self.work.left() {
            return self.take();
        }
        self.check()?;
        let left = self.work.left();
        self.work.spend(1, left.saturating_sub(MAX_UNUSUAL))
    }
}
