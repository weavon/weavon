#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod frame;
mod proof;
mod publication;
mod rival;
mod source;

use alloc::{sync::Arc, vec, vec::Vec};
use weavon_base::BudgetError;
use weavon_change_set as store;
use weavon_flow::{ChapterInput, FlowBlock, FlowError, PageModelConfig, WireError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid,
    NoHistory,
    Superseded,
    StaleRead,
    Budget(BudgetError),
    Flow(FlowError),
    Wire(WireError),
    Proof(weavon_proof_check::Error),
    Store(store::Error),
    Unpublished(store::Outcome),
}

impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<FlowError> for Error {
    fn from(e: FlowError) -> Self {
        Self::Flow(e)
    }
}
impl From<WireError> for Error {
    fn from(e: WireError) -> Self {
        Self::Wire(e)
    }
}
impl From<store::Error> for Error {
    fn from(e: store::Error) -> Self {
        Self::Store(e)
    }
}
impl From<weavon_proof_check::Error> for Error {
    fn from(e: weavon_proof_check::Error) -> Self {
        Self::Proof(e)
    }
}

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookInput {
    pub chapters: Vec<ChapterInput>,
    pub style: PageModelConfig,
    pub window_radius: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Edit {
    Block(usize, usize, FlowBlock),
    Style(PageModelConfig),
    Move(usize, usize),
    Section(core::ops::Range<usize>, usize),
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
struct History {
    ticket: u64,
    undo: Vec<Arc<[Edit]>>,
    redo: Vec<Arc<[Edit]>>,
}

impl Edit {
    fn heap_bytes(&self) -> usize {
        match self {
            Self::Block(_, _, block) => size_of_val(&block.cross_refs[..]),
            _ => 0,
        }
    }

    fn check(&self, book: &IncrementalBook) -> Result<()> {
        let valid = match self {
            Self::Block(c, b, _) => book.chapter_blocks(*c).is_some_and(|x| *b < x.len()),
            Self::Style(_) => true,
            Self::Move(a, b) => a != b && *a.max(b) < book.chapter_count(),
            Self::Section(section, to) => {
                let len = book.chapter_blocks(0).map_or(0, <[_]>::len);
                book.chapter_count() == 1
                    && !section.is_empty()
                    && section.end <= len
                    && section.start != *to
                    && *to <= len - section.len()
            }
        };
        if valid { Ok(()) } else { Err(Error::Invalid) }
    }
}

impl History {
    /// The history after a job. `inverse` undoes the job.
    fn advance(
        &self,
        direction: Direction,
        ticket: u64,
        inverse: &[Edit],
        f: &mut Fuel,
    ) -> Result<Self> {
        f.reserve(
            size_of_val(&self.undo[..])
                + size_of_val(&self.redo[..])
                + size_of_val(inverse)
                + inverse.iter().map(Edit::heap_bytes).sum::<usize>()
                + 4 * size_of::<usize>(),
        )?;
        let mut undo = BoundedVec::new();
        let mut redo = BoundedVec::new();
        undo.try_reserve_exact(self.undo.len() + 1, f)?;
        redo.try_reserve_exact(self.redo.len() + 1, f)?;
        let kept = |stack: &[Arc<[Edit]>], used: bool| stack.len() - usize::from(used);
        let undone = matches!(direction, Direction::Undo);
        let redone = matches!(direction, Direction::Redo);
        for batch in &self.undo[..kept(&self.undo, undone)] {
            undo.push(batch.clone(), f)?;
        }
        if undone || redone {
            for batch in &self.redo[..kept(&self.redo, redone)] {
                redo.push(batch.clone(), f)?;
            }
        }
        if undone { &mut redo } else { &mut undo }.push(inverse.into(), f)?;
        Ok(Self {
            ticket,
            undo: undo.into_vec(),
            redo: redo.into_vec(),
        })
    }

    fn next(&self, direction: Direction) -> Option<Arc<[Edit]>> {
        match direction {
            Direction::Forward => None,
            Direction::Undo => self.undo.last(),
            Direction::Redo => self.redo.last(),
        }
        .cloned()
    }
}

pub use proof::{CERTIFICATE, FRAME, HISTORY, LAYOUT, SOURCE, verify_revision};
#[cfg(all(feature = "std", unix))]
pub use weavon_change_set::{FsDisk, FsStore};
pub use weavon_change_set::{MemDisk, MemStore};

use alloc::{format, string::String};
use publication::{ABSENT, Model, Published};
use store::{Disk, Managed, Snapshot, Store};
use weavon_base::{BoundedVec, Fuel, hash::Sha256};
use weavon_flow::{
    EditClass, Freshness, IncrementalBook, IncrementalCommitReport, PageStep, TimingTelemetry,
};

/// Host monotonic time in nanoseconds.
pub type Clock = fn() -> u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobId {
    pub generation: u64,
    pub ticket: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub id: JobId,
    pub freshness: Freshness,
    pub steps: usize,
    pub layout_ns: u64,
}

pub struct PendingView {
    pub id: JobId,
    pub stale_generation: u64,
    pub layout: String,
    pub source: Vec<u8>,
}

pub struct Spread<'a> {
    pub completed: Option<Progress>,
    pub generation: u64,
    pub pages: &'a [PageStep],
    pub bytes: &'a [u8],
}

#[derive(Clone, Copy)]
enum Direction {
    Forward,
    Undo,
    Redo,
}

struct Job {
    model: Model,
    /// What the solver has done, which can be ahead of `reported` after a failed call.
    progress: Progress,
    /// What the last successful call returned.
    reported: Progress,
    class: EditClass,
    inverse: BoundedVec<Edit>,
    started: u64,
}

fn timing(class: EditClass, ns: u64) -> TimingTelemetry {
    let deadline_ms = match class {
        EditClass::LocalEdit | EditClass::Jump => Some(16.0),
        EditClass::GlobalStyle | EditClass::ChapterMove => Some(250.0),
        EditClass::ColdFull => None,
    };
    TimingTelemetry {
        edit_class: class,
        elapsed_ms: ns as f64 / 1_000_000.0,
        deadline_ms,
    }
}

/// The class of the widest edit in an undo step, which sets the deadline of its reversal.
fn class_of(batch: &[Edit]) -> EditClass {
    let has = |wanted: fn(&Edit) -> bool| batch.iter().any(wanted);
    if has(|e| matches!(e, Edit::Style(_))) {
        EditClass::GlobalStyle
    } else if has(|e| matches!(e, Edit::Move(..) | Edit::Section(..))) {
        EditClass::ChapterMove
    } else {
        EditClass::LocalEdit
    }
}

impl Job {
    fn run(
        &mut self,
        clock: Clock,
        f: &mut Fuel,
        op: impl FnOnce(
            &mut IncrementalBook,
            &mut Fuel,
        ) -> core::result::Result<IncrementalCommitReport, FlowError>,
    ) -> Result<()> {
        let start = clock();
        let report = op(&mut self.model.book, f)?;
        let elapsed = clock().checked_sub(start).ok_or(Error::Invalid)?;
        self.progress.layout_ns = self
            .progress
            .layout_ns
            .checked_add(elapsed)
            .ok_or(BudgetError::Overflow)?;
        self.progress.steps = self
            .progress
            .steps
            .checked_add(report.steps_executed)
            .ok_or(BudgetError::Overflow)?;
        self.progress.freshness = report.freshness;
        self.model.book.clear_undo_history();
        Ok(())
    }

    /// Advance the solver. A failure leaves the edit in place, so the call can be repeated.
    fn resume(&mut self, budget: Option<usize>, clock: Clock, f: &mut Fuel) -> Result<()> {
        if self.model.book.freshness() == Freshness::Exact {
            self.progress.freshness = Freshness::Exact;
            return Ok(());
        }
        self.run(clock, f, |flow, f| flow.continue_recompute(budget, f))
    }

    /// Copy a resolved job, so that a second edit cannot damage the first one when it fails.
    fn fork(&self, f: &mut Fuel) -> Result<Self> {
        let mut inverse = BoundedVec::new();
        inverse.try_reserve_exact(self.inverse.len() + 1, f)?;
        for edit in &self.inverse[..] {
            f.reserve(edit.heap_bytes())?;
            inverse.push(edit.clone(), f)?;
        }
        Ok(Self {
            model: self.model.fork(f)?,
            inverse,
            ..*self
        })
    }

    fn timing(&self, clock: Clock) -> Result<TimingTelemetry> {
        let elapsed = clock().checked_sub(self.started).ok_or(Error::Invalid)?;
        Ok(timing(self.class, elapsed))
    }

    /// Publish a resolved job. The job is only read, so a failed publication loses nothing.
    fn publish<S: Store>(
        &self,
        store: &mut S,
        committed: &Published,
        direction: Direction,
        clock: Clock,
        f: &mut Fuel,
    ) -> Result<Published> {
        let ticket = self.progress.id.ticket;
        let history = committed
            .history
            .advance(direction, ticket, &self.inverse, f)?;
        let timing = self.timing(clock)?;
        publication::publish(store, &committed.reads, &self.model, history, timing, f)
    }

    fn apply(
        &mut self,
        edit: Edit,
        budget: Option<usize>,
        clock: Clock,
        f: &mut Fuel,
    ) -> Result<()> {
        edit.check(&self.model.book)?;
        let inverse = match edit {
            Edit::Block(c, b, block) => {
                let blocks = self.model.book.chapter_blocks(c).unwrap_or_default();
                let old = &blocks[b];
                f.reserve(size_of_val(&old.cross_refs[..]))?;
                let old = old.clone();
                self.run(clock, f, |flow, f| {
                    flow.apply_local_edit(c, b, block, budget, f)
                })?;
                Edit::Block(c, b, old)
            }
            Edit::Style(style) => {
                let old = *self.model.book.config();
                self.run(clock, f, |flow, f| {
                    flow.apply_global_style_change(style, budget, f)
                })?;
                Edit::Style(old)
            }
            Edit::Move(a, b) => {
                self.run(clock, f, |flow, f| flow.move_chapter(a, b, budget, f))?;
                Edit::Move(b, a)
            }
            Edit::Section(section, to) => self.section(section, to, clock, f)?,
        };
        self.inverse.push(inverse, f)?;
        Ok(())
    }

    fn section(
        &mut self,
        section: core::ops::Range<usize>,
        to: usize,
        clock: Clock,
        f: &mut Fuel,
    ) -> Result<Edit> {
        let book = &self.model.book;
        let [island] = book.island_snapshots() else {
            return Err(Error::Invalid);
        };
        let old = book.chapter_blocks(0).ok_or(Error::Invalid)?;
        let start = section.start.min(to);
        let end = section.end.max(to + section.len());
        let shift = if section.start < to {
            section.len()
        } else {
            section.start - to
        };
        f.reserve(
            size_of_val(old)
                + island.island_id.len()
                + island.chapter_ref.len()
                + size_of::<ChapterInput>(),
        )?;
        f.step(old.len())?;
        for b in old {
            f.reserve(size_of_val(&b.cross_refs[..]))?;
        }
        let mut blocks = old.to_vec();
        blocks[start..end].rotate_left(shift);
        let input = ChapterInput {
            island_id: island.island_id.clone(),
            chapter_ref: island.chapter_ref.clone(),
            blocks,
        };
        let (config, radius) = (*book.config(), self.model.radius);
        self.run(clock, f, |flow, f| {
            let (book, report) = IncrementalBook::new_with_report(vec![input], config, radius, f)?;
            *flow = book;
            Ok(report)
        })?;
        Ok(Edit::Section(to..to + section.len(), section.start))
    }
}

fn check_page(book: &IncrementalBook, page: u64) -> Result<()> {
    if page == 0 || page > book.committed_solution().pages.len() as u64 {
        return Err(Error::Invalid);
    }
    Ok(())
}

/// The chapter and the block at `offset` among the blocks that start on `page`.
fn locate(book: &IncrementalBook, page: u64, offset: usize) -> Result<(usize, usize)> {
    check_page(book, page)?;
    let islands = book.island_snapshots();
    let chapter = islands.partition_point(|ch| ch.exit_boundary.page <= page);
    let pages = &book.committed_solution().pages;
    let p = &pages[page as usize - 1];
    let first = islands[chapter].entry_boundary.page as usize - 1;
    let block = p
        .start_block
        .checked_add(offset)
        .filter(|&i| i < p.end_block)
        .and_then(|i| i.checked_sub(pages[first].start_block))
        .ok_or(Error::Invalid)?;
    Ok((chapter, block))
}

/// Whether the same call must fail again, because the edit has no legal layout.
const fn is_permanent(e: &Error) -> bool {
    matches!(
        e,
        Error::Invalid | Error::Flow(FlowError::InvalidInput(_) | FlowError::ArithmeticOverflow)
    )
}

pub struct BookSession<S: Store> {
    store: S,
    model: Model,
    committed: Published,
    pending: Option<Job>,
    ticket: u64,
    viewport: u64,
    clock: Clock,
}

impl<D: Disk> BookSession<Managed<D>> {
    pub fn create(
        disk: D,
        project: &str,
        input: BookInput,
        clock: Clock,
        f: &mut Fuel,
    ) -> Result<Self> {
        Self::new(
            publication::bootstrap(disk, project, f)?,
            project,
            input,
            clock,
            f,
        )
    }
}

impl<S: Store> BookSession<S> {
    /// Start from an empty generation containing the five managed files.
    pub fn new(
        mut store: S,
        project: &str,
        input: BookInput,
        clock: Clock,
        f: &mut Fuel,
    ) -> Result<Self> {
        let start = clock();
        let base = store.pin(project, ABSENT, f)?;
        if base.generation() != 0
            || proof::NAMES
                .iter()
                .any(|id| !base.bytes(id).is_ok_and(<[u8]>::is_empty))
        {
            return Err(Error::StaleRead);
        }
        let reads = publication::bind(&base, f)?;
        let model = Model::solve(input, f)?;
        let history = History {
            ticket: 1,
            ..History::default()
        };
        let elapsed = clock().checked_sub(start).ok_or(Error::Invalid)?;
        let committed = publication::publish(
            &mut store,
            &reads,
            &model,
            history,
            timing(EditClass::ColdFull, elapsed),
            f,
        )?;
        Ok(Self {
            store,
            model,
            committed,
            pending: None,
            ticket: 1,
            viewport: 1,
            clock,
        })
    }

    /// Reopen the last generation that a session published.
    ///
    /// The generation is solved cold and checked before it is returned. A generation that
    /// `Managed::admit` wrote has no certificate of its own, so it gives [`Error::Invalid`] and
    /// its files are left as they are. Read them through the store and start a new project from
    /// them.
    pub fn recover(mut store: S, project: &str, clock: Clock, f: &mut Fuel) -> Result<Self> {
        let (model, committed) = publication::recover(&mut store, project, f)?;
        let ticket = committed.history.ticket;
        Ok(Self {
            store,
            model,
            committed,
            pending: None,
            ticket,
            viewport: 1,
            clock,
        })
    }

    pub fn into_store(self) -> S {
        self.store
    }
    pub fn snapshot(&self) -> &Snapshot {
        self.committed.reads.snapshot()
    }
    pub fn generation(&self) -> u64 {
        self.snapshot().generation()
    }
    pub fn book(&self) -> &IncrementalBook {
        &self.model.book
    }
    /// The unpublished job, as the last successful call reported it.
    pub fn pending(&self) -> Option<Progress> {
        self.pending.as_ref().map(|j| j.reported)
    }

    pub fn spread(&self, page: u64) -> Result<Spread<'_>> {
        check_page(self.book(), page)?;
        let pages = &self.book().committed_solution().pages;
        let first = (page as usize & !1).saturating_sub(1);
        let end = if page == 1 {
            1
        } else {
            (first + 2).min(pages.len())
        };
        let offsets = &self.committed.offsets;
        Ok(Spread {
            completed: None,
            generation: self.generation(),
            pages: &pages[first..end],
            bytes: &self.snapshot().bytes(FRAME)?[offsets[first]..offsets[end]],
        })
    }

    pub fn viewport(&self) -> Result<Spread<'_>> {
        self.spread(self.viewport)
    }

    /// Expand the pinned layout to include the measured frame of every page.
    pub fn full_layout(&self, f: &mut Fuel) -> Result<weavon_flow::LayoutDocument> {
        let mut doc = proof::read_layout(self.snapshot().bytes(LAYOUT)?, f)?;
        proof::expand(&mut doc, &self.model, f)?;
        Ok(doc)
    }

    pub fn pending_view(&self, f: &mut Fuel) -> Result<PendingView> {
        let job = self.pending.as_ref().ok_or(Error::Superseded)?;
        let id = job.progress.id;
        let book = &job.model.book;
        let moved = match job.inverse.first() {
            Some(Edit::Move(to, from)) if book.freshness() == Freshness::Pending => {
                Some((*from, *to))
            }
            _ => None,
        };
        let encoding = proof::Encoding::V2;
        let source = source::source(book, job.model.radius, encoding, moved, f)?;
        let mut doc = proof::read_layout(self.snapshot().bytes(LAYOUT)?, f)?;
        doc.policy_id = Some(encoding.policy().into());
        doc.freshness = Freshness::Pending;
        doc.generation = id.generation;
        doc.revision_id = proof::identity(id.generation, id.ticket);
        doc.layout_id = format!("lay_{:016x}{:016x}", id.generation, id.ticket);
        doc.source_digest_sha256 = Sha256::digest(&source);
        doc.optimum_certificate_digest_sha256 = None;
        doc.timing = job.timing(self.clock)?;
        Ok(PendingView {
            id,
            stale_generation: self.generation(),
            layout: doc.to_json(f)?,
            source,
        })
    }

    fn start(&self, class: EditClass, f: &mut Fuel) -> Result<Job> {
        let started = (self.clock)();
        let next = |n: u64| n.checked_add(1).ok_or(BudgetError::Overflow);
        let progress = Progress {
            id: JobId {
                generation: next(self.generation())?,
                ticket: next(self.ticket)?,
            },
            freshness: Freshness::Pending,
            steps: 0,
            layout_ns: 0,
        };
        Ok(Job {
            model: self.model.fork(f)?,
            progress,
            reported: progress,
            class,
            inverse: BoundedVec::new(),
            started,
        })
    }

    fn adopt(&mut self, job: Job, published: Published) -> Progress {
        let pages = job.model.book.committed_solution().pages.len() as u64;
        self.viewport = self.viewport.min(pages);
        self.ticket = job.progress.id.ticket;
        self.model = job.model;
        self.committed = published;
        self.pending = None;
        job.progress
    }

    /// Take over a new job. The job it replaces is kept until this one succeeds.
    fn finish(&mut self, mut job: Job, direction: Direction, f: &mut Fuel) -> Result<Progress> {
        if job.progress.freshness == Freshness::Pending {
            job.reported = job.progress;
            self.ticket = job.progress.id.ticket;
            return Ok(self.pending.insert(job).reported);
        }
        let published = job.publish(&mut self.store, &self.committed, direction, self.clock, f)?;
        Ok(self.adopt(job, published))
    }

    /// Run `step` on the pending job in place. Only an edit with no legal layout is dropped.
    fn on_pending<T>(
        &mut self,
        step: impl FnOnce(&mut S, &Published, &mut Job, Clock) -> Result<T>,
    ) -> Result<T> {
        let job = self.pending.as_mut().ok_or(Error::Superseded)?;
        let result = step(&mut self.store, &self.committed, job, self.clock);
        if result.as_ref().is_err_and(is_permanent) {
            self.pending = None;
        }
        result
    }

    fn resume(&mut self, budget: Option<usize>, f: &mut Fuel) -> Result<()> {
        self.on_pending(|_, _, job, clock| job.resume(budget, clock, f))
    }

    /// Publish the pending job when it is resolved, or report how far it is.
    fn settle(&mut self, f: &mut Fuel) -> Result<Progress> {
        let published = self.on_pending(|store, committed, job, clock| {
            if job.progress.freshness == Freshness::Pending {
                job.reported = job.progress;
                return Ok(None);
            }
            job.publish(store, committed, Direction::Forward, clock, f)
                .map(Some)
        })?;
        match (self.pending.take(), published) {
            (Some(job), Some(published)) => Ok(self.adopt(job, published)),
            (Some(job), None) => Ok(self.pending.insert(job).reported),
            (None, _) => Err(Error::Superseded),
        }
    }

    fn change(
        &mut self,
        class: EditClass,
        edit: Edit,
        budget: Option<usize>,
        f: &mut Fuel,
    ) -> Result<Progress> {
        edit.check(self.book())?;
        let mut job = self.start(class, f)?;
        job.apply(edit, budget, self.clock, f)?;
        self.finish(job, Direction::Forward, f)
    }

    pub fn edit_block(
        &mut self,
        chapter: usize,
        block: usize,
        value: FlowBlock,
        budget: Option<usize>,
        f: &mut Fuel,
    ) -> Result<Progress> {
        self.change(
            EditClass::LocalEdit,
            Edit::Block(chapter, block, value),
            budget,
            f,
        )
    }

    pub fn set_style(
        &mut self,
        value: PageModelConfig,
        budget: Option<usize>,
        f: &mut Fuel,
    ) -> Result<Progress> {
        self.change(EditClass::GlobalStyle, Edit::Style(value), budget, f)
    }

    pub fn move_chapter(
        &mut self,
        from: usize,
        to: usize,
        budget: Option<usize>,
        f: &mut Fuel,
    ) -> Result<Progress> {
        self.change(EditClass::ChapterMove, Edit::Move(from, to), budget, f)
    }

    /// Move a section of a continuous island to its final block index.
    pub fn move_section(
        &mut self,
        section: core::ops::Range<usize>,
        to: usize,
        f: &mut Fuel,
    ) -> Result<Progress> {
        self.change(EditClass::ChapterMove, Edit::Section(section, to), None, f)
    }

    pub fn continue_pending(&mut self, budget: usize, f: &mut Fuel) -> Result<Progress> {
        self.continue_job(self.pending().ok_or(Error::Superseded)?.id, budget, f)
    }

    /// Run at most `budget` solver steps of a pending job, and publish it once it is resolved.
    ///
    /// After an error the job is still pending and the call can be repeated. The exception is an
    /// edit that has no legal layout, which is dropped.
    pub fn continue_job(&mut self, id: JobId, budget: usize, f: &mut Fuel) -> Result<Progress> {
        if self.pending().map(|p| p.id) != Some(id) {
            return Err(Error::Superseded);
        }
        f.step(1)?;
        self.resume(Some(budget), f)?;
        self.settle(f)
    }

    /// Resolve outstanding work before locating the page in the new revision.
    ///
    /// A page outside the new revision gives [`Error::Invalid`] and keeps the work pending.
    pub fn jump_to_page(&mut self, page: u64, f: &mut Fuel) -> Result<Spread<'_>> {
        let completed = if self.pending.is_some() {
            self.resume(None, f)?;
            check_page(self.newest(), page)?;
            Some(self.settle(f)?)
        } else {
            check_page(self.book(), page)?;
            None
        };
        self.viewport = page;
        Ok(Spread {
            completed,
            ..self.viewport()?
        })
    }

    fn newest(&self) -> &IncrementalBook {
        self.pending
            .as_ref()
            .map_or(&self.model.book, |job| &job.model.book)
    }

    /// Resolve outstanding work, edit a block on `page`, and publish both as one undo step.
    ///
    /// The offset counts blocks starting on the requested page of the resolved job. When the
    /// place does not exist or the edit fails, the outstanding work stays pending without it.
    pub fn jump_and_edit(
        &mut self,
        page: u64,
        offset: usize,
        value: FlowBlock,
        f: &mut Fuel,
    ) -> Result<Progress> {
        if self.pending.is_some() {
            self.resume(None, f)?;
        }
        let (chapter, block) = locate(self.newest(), page, offset)?;
        let mut job = match &self.pending {
            Some(job) => job.fork(f)?,
            None => self.start(EditClass::Jump, f)?,
        };
        job.class = EditClass::Jump;
        job.apply(Edit::Block(chapter, block, value), None, self.clock, f)?;
        let progress = self.finish(job, Direction::Forward, f)?;
        self.viewport = page.min(self.book().committed_solution().pages.len() as u64);
        Ok(progress)
    }

    fn restore(&mut self, direction: Direction, f: &mut Fuel) -> Result<Progress> {
        let batch = self
            .committed
            .history
            .next(direction)
            .ok_or(Error::NoHistory)?;
        let mut job = self.start(class_of(&batch), f)?;
        for (i, edit) in batch.iter().rev().enumerate() {
            f.reserve(edit.heap_bytes())?;
            let budget = (i + 1 != batch.len()).then_some(0);
            job.apply(edit.clone(), budget, self.clock, f)?;
        }
        self.finish(job, direction, f)
    }

    pub fn undo(&mut self, f: &mut Fuel) -> Result<Progress> {
        self.restore(Direction::Undo, f)
    }
    pub fn redo(&mut self, f: &mut Fuel) -> Result<Progress> {
        self.restore(Direction::Redo, f)
    }

    /// Check a revision of any generation from its own bytes. See [`verify_revision`].
    pub fn verify(
        &self,
        layout: &[u8],
        certificate: &[u8],
        source: &[u8],
        frame: &[u8],
        f: &mut Fuel,
    ) -> Result<()> {
        verify_revision(layout, certificate, source, frame, f)
    }
}
