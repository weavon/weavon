//! The fuel of the notes and the cards of a collection.
//!
//! The measured fuel of a note is that of the largest note of its type. A usual
//! note uses less, so a collection with many usual notes can have more units than
//! the budget of the run. So the fuel of usual notes waits. The run takes the
//! waiting fuel when the collection is not usual, and then the collection must fit
//! the budget. The writer of the output also asks the host for the fuel that is
//! left.

use weavon_plugin_kit::entity;
use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::{Failure, Input};

use super::collection;
use super::field::Units;

/// The units that the run of one collection can have. The numbers scale with the
/// fuel of the host.
#[derive(Clone, Copy)]
pub(super) struct Caps {
    /// The budget for the steps of a package that can give no output, and for the
    /// texts of a collection that is not usual. Each step takes its measured fuel
    /// or more, so this budget can be near the limit of the host.
    pub(super) budget: u64,
    /// The units above the budget that a usual collection can have.
    above_budget: u64,
    /// The units of a usual collection at the end of its notes, before the first
    /// text.
    with_notes: u64,
}

impl Caps {
    pub(super) fn of(input: &Input) -> Caps {
        Caps {
            budget: input.scale(22_000_000),
            above_budget: input.scale(27_000_000),
            with_notes: input.scale(24_000_000),
        }
    }
}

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
    above_budget: u64,
    waiting: u64,
    unusual: u64,
    is_usual: bool,
    has_table: bool,
}

impl<'w> NoteFuel<'w> {
    /// Starts the count for a collection with `notes` and `cards`. When the
    /// collection can be usual, the budget first gets the fuel that the rows of
    /// the notes and of the usual cards take later.
    pub(super) fn new(work: &'w Work, caps: Caps, notes: usize, cards: usize) -> Self {
        let usual_cards = cards.min(notes.saturating_mul(USUAL_CARDS));
        let units = |count: usize, units: u64| (count as u64).saturating_mul(units);
        let unusual = units(cards - usual_cards, UNITS_PER_CARD);
        let spent = caps.budget.saturating_sub(work.left());
        let is_usual = spent.saturating_add(units(notes, UNITS_PER_NOTE_ROW + UNITS_PER_NOTE))
            <= caps.with_notes
            && unusual <= MAX_UNUSUAL;
        let waiting = if is_usual {
            units(notes, UNITS_PER_NOTE_ROW) + units(usual_cards, UNITS_PER_CARD)
        } else {
            0
        };
        work.give_back(waiting);
        NoteFuel {
            work,
            above_budget: caps.above_budget,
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

    /// Takes the waiting fuel from the budget. The writer of the output uses this
    /// fuel later, so the host does not need to have it now.
    fn take(&mut self) -> Result<(), Failure> {
        let left = self.work.left().checked_sub(self.waiting);
        self.waiting = 0;
        self.work.cap(left.ok_or(Failure::Limit)?);
        Ok(())
    }

    fn check(&self) -> Result<(), Failure> {
        let fits = self.waiting <= self.work.left().saturating_add(self.above_budget);
        fits.then_some(()).ok_or(Failure::Limit)
    }

    /// Ends the count. When the waiting fuel is more than the budget has, the
    /// other steps of the run have `MAX_UNUSUAL` units or less.
    pub(super) fn end(mut self) -> Result<(), Failure> {
        if self.waiting <= self.work.left() {
            return self.take();
        }
        self.check()?;
        self.work.cap(MAX_UNUSUAL);
        Ok(())
    }
}
