//! Reads a long document on more than one thread.
//!
//! A section of the document starts after a blank line. A thread reads it as
//! if it started a top-level block, and the lines of the thread end with
//! [`Ln::past`] soon after the section. A section counts only when its last
//! block ends where the next section starts. The parser must not read
//! [`Ln::past`] or meet text that depends on earlier text (`Parser::doubt`).
//! The parser of the document takes these sections and reads the other lines
//! itself. The inline phase then splits the top-level blocks between the
//! threads.
//!
//! The caller reads a small first section alone. When a block of it stays
//! open, the block can hold the whole text, so no thread starts.

use super::definitions::part_base;
use super::*;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use weavon_ast::SortCold as _;
use weavon_core::Context;
use weavon_core::parallel::ThreadSlot as Slot;

/// Makes a parser with the options and limits of the caller.
pub type Fork<'r> = dyn Fn() -> Parser + Sync + 'r;

/// The fewest bytes of a text that more than one thread reads.
const LEAST_TEXT: usize = 96 << 10;
const MOST_THREADS: usize = 8;
/// The fewest bytes for each thread.
const THREAD_TEXT: usize = 48 << 10;
/// The bounds of the usual number of bytes of a section.
const SECTION_SIZE: std::ops::RangeInclusive<usize> = 24 << 10..=256 << 10;
/// A thread also gets the text after its section, up to the size of a section
/// divided by this number.
const PART_AFTER: usize = 32;
/// The fewest bytes of the first section, which the caller reads alone.
const LEAD_SIZE: usize = 4 << 10;
/// A read uses threads only when more time than this is left to the deadline.
const START_TIME: Duration = Duration::from_millis(2);
/// A thread leaves text at this depth or deeper to the caller. This is the
/// default of `Limits::max_nesting_depth`.
pub(super) const THREAD_DEPTH: usize = 128;
const STACK: usize = if cfg!(debug_assertions) {
    8 << 20
} else {
    2 << 20
};
/// A thread counts its expansions for all threads in steps of this many bytes,
/// because a shared counter is slow. The texts of the tests are short.
const COUNT_STEP: u64 = if cfg!(any(test, feature = "test-hooks")) {
    64
} else {
    64 << 10
};

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// The number of threads and the least size of a section in a test.
    static FORCED: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    static COUNTS: Cell<[usize; 4]> = const { Cell::new([0; 4]) };
    static FORCED_DEPTH: Cell<usize> = const { Cell::new(THREAD_DEPTH) };
}

/// Lets `threads` threads read each later text of this thread, in sections
/// of `bytes` bytes or more.
#[cfg(any(test, feature = "test-hooks"))]
pub fn force_threads(threads: usize, bytes: usize) {
    FORCED.set(Some((threads, bytes)));
}

/// Lets the threads of each later text of this thread read `depth` levels.
#[cfg(any(test, feature = "test-hooks"))]
pub fn force_depth(depth: usize) {
    FORCED_DEPTH.set(depth);
}

/// Returns the numbers of [`Count`] for the texts of this thread.
#[cfg(any(test, feature = "test-hooks"))]
pub fn counts() -> [usize; 4] {
    COUNTS.get()
}

#[derive(Clone, Copy)]
enum Count {
    /// The texts that more than one thread read.
    Tried,
    /// The texts of them whose result counts.
    Read,
    Sections,
    /// The parts of the inline phase.
    Parts,
}

fn count(what: Count, n: usize) {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        let mut counts = COUNTS.get();
        counts[what as usize] += n;
        COUNTS.set(counts);
    }
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = (what, n);
}

fn forced() -> Option<(usize, usize)> {
    #[cfg(any(test, feature = "test-hooks"))]
    return FORCED.get();
    #[cfg(not(any(test, feature = "test-hooks")))]
    None
}

fn thread_depth() -> usize {
    #[cfg(any(test, feature = "test-hooks"))]
    return FORCED_DEPTH.get();
    #[cfg(not(any(test, feature = "test-hooks")))]
    THREAD_DEPTH
}

/// Returns the number of threads for a text of `len` bytes on `cores` cores,
/// and the least size of a section.
fn thread_count(len: usize, cores: usize) -> (usize, usize) {
    if let Some(forced) = forced() {
        return forced;
    }
    // The step counters of a test count the work of one thread.
    if len < LEAST_TEXT || cfg!(any(test, feature = "test-hooks")) {
        return (1, 0);
    }
    let count = cores.min(MOST_THREADS).min(len / THREAD_TEXT);
    let size = (len / (count * 4)).clamp(*SECTION_SIZE.start(), *SECTION_SIZE.end());
    (count, size)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

mod shift;
mod spans;

use shift::shift_cites_block;
pub(super) use spans::Span;
use spans::Spans;

/// The bytes that all threads of the inline phase use for expansions. The
/// threads together use no more than one parser does. So when they exceed the
/// limit, one parser also reaches it.
struct Expansions {
    limit: u64,
    used: AtomicU64,
    spent: AtomicBool,
}

pub(super) struct ThreadExpansions {
    all: Arc<Expansions>,
    /// The bytes that `all` does not count yet.
    owed: u64,
    /// The index and the depth of each placeholder of the part, in the order
    /// of the text.
    placeholders: Vec<(usize, usize)>,
}

impl ThreadExpansions {
    /// Returns `false` when a count finds that the threads exceeded the limit.
    pub(super) fn take(&mut self, bytes: u64) -> bool {
        self.owed = self.owed.saturating_add(bytes);
        self.owed < COUNT_STEP || self.count()
    }

    fn count(&mut self) -> bool {
        let owed = std::mem::take(&mut self.owed);
        let used = self.all.used.fetch_add(owed, Relaxed).saturating_add(owed);
        if used > self.all.limit {
            self.all.spent.store(true, Relaxed);
        }
        !self.all.spent.load(Relaxed)
    }

    /// Returns `false` when the thread must not read the placeholder.
    pub(super) fn add_placeholder(&mut self, index: usize, depth: usize) -> bool {
        self.placeholders.push((index, depth));
        !self.all.spent.load(Relaxed)
    }
}

/// The budgets for splits, labels, citation groups and expansions.
pub(super) type Budgets = [u64; 4];

/// What one parser of a thread gives to the parser of the document.
struct Part {
    pending: Pending,
    later: Vec<(usize, Text, u32, Definition)>,
    log: Vec<LogMessage>,
    meta: Meta,
    top_headers: Vec<usize>,
    top_resolve: Vec<usize>,
    used_notes: Vec<Text>,
    note_number: i64,
    graphicspath_texts: Vec<(Text, bool)>,
    raw_tex: bool,
    ordered_tex: bool,
    kept_html: bool,
    has_escaped_period: bool,
    /// How much of each budget the thread used.
    used: Budgets,
    placeholders: Vec<(usize, usize)>,
    doubtful: bool,
}

pub(super) struct Section {
    span: Span,
    blocks: Vec<Block>,
    part: Part,
    /// The error that stops the read of the section.
    error: Option<Error>,
}

/// Why the lines of a section give no [`Section`].
enum Unread {
    /// The result can depend on other text.
    Unsure,
    /// A block goes on after the section, or it nests too deep for a thread.
    Open,
    /// The deadline or a cancel stopped the parser, or an error that can
    /// depend on other text.
    Failed,
}

struct ResolveChunk {
    blocks: Vec<Block>,
    cited: Vec<usize>,
    part: Option<Part>,
    shift: i64,
}

struct ResolveBatch {
    shared: Arc<Definitions>,
    expansions: Arc<Expansions>,
    budgets: Budgets,
    stop: AtomicBool,
    next: AtomicUsize,
    chunks: Vec<Mutex<ResolveChunk>>,
}

enum PoolTask {
    Idle,
    Resolve(Arc<ResolveBatch>),
    Shift(Arc<ResolveBatch>),
    Exit,
}

struct PoolState {
    generation: u64,
    task: PoolTask,
    alive: usize,
    busy: usize,
}

struct WorkerPool {
    state: Mutex<PoolState>,
    wake_workers: Condvar,
    wake_main: Condvar,
}

impl WorkerPool {
    fn new() -> Self {
        WorkerPool {
            state: Mutex::new(PoolState {
                generation: 0,
                task: PoolTask::Idle,
                alive: 0,
                busy: 0,
            }),
            wake_workers: Condvar::new(),
            wake_main: Condvar::new(),
        }
    }

    fn wait_busy_zero(&self) {
        let mut st = lock(&self.state);
        while st.busy > 0 {
            st = self
                .wake_main
                .wait(st)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn dispatch(&self, task: PoolTask) -> bool {
        let mut st = lock(&self.state);
        if st.alive == 0 {
            return false;
        }
        st.busy = st.alive;
        st.task = task;
        st.generation = st.generation.wrapping_add(1);
        self.wake_workers.notify_all();
        true
    }

    fn clear_task(&self) {
        lock(&self.state).task = PoolTask::Idle;
    }

    fn shutdown(&self) {
        let mut st = lock(&self.state);
        st.task = PoolTask::Exit;
        st.generation = st.generation.wrapping_add(1);
        self.wake_workers.notify_all();
    }
}

struct PoolShutdown<'a>(&'a WorkerPool);

impl Drop for PoolShutdown<'_> {
    fn drop(&mut self) {
        self.0.shutdown();
    }
}

struct AliveGuard<'a>(&'a WorkerPool);

impl Drop for AliveGuard<'_> {
    fn drop(&mut self) {
        let mut st = lock(&self.0.state);
        st.alive = st.alive.saturating_sub(1);
        if st.busy > st.alive {
            st.busy = st.alive;
        }
        if st.busy == 0 {
            self.0.wake_main.notify_one();
        }
    }
}

struct BusyGuard<'a>(&'a WorkerPool);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        let mut st = lock(&self.0.state);
        st.busy = st.busy.saturating_sub(1);
        if st.busy == 0 {
            self.0.wake_main.notify_one();
        }
    }
}

struct ReadJob<'a, I> {
    text: &'a str,
    after: usize,
    count: usize,
    spans: Mutex<I>,
    done: Mutex<Vec<Section>>,
    missed: AtomicUsize,
    stop: AtomicBool,
}

fn run_read_loop<I: Iterator<Item = Span>>(worker: &mut Parser, job: &ReadJob<'_, I>) {
    loop {
        let mut spans = lock(&job.spans);
        let span = if job.stop.load(Relaxed) {
            None
        } else {
            spans.next()
        };
        drop(spans);
        let Some(span) = span else { break };
        match worker.read_section(job.text, span, job.after) {
            Ok(section) => {
                job.stop.fetch_or(section.error.is_some(), Relaxed);
                lock(&job.done).push(section);
            }
            Err(Unread::Unsure | Unread::Open) => {
                let missed = job.missed.fetch_add(1, Relaxed);
                if missed >= lock(&job.done).len() + job.count / 2 {
                    job.stop.store(true, Relaxed);
                }
            }
            Err(Unread::Failed) => job.stop.store(true, Relaxed),
        }
    }
}

fn run_resolve_loop(thread: &mut Parser, batch: &ResolveBatch) {
    thread.shared = Some(Arc::clone(&batch.shared));
    thread.expansions = Some(ThreadExpansions {
        all: Arc::clone(&batch.expansions),
        owed: 0,
        placeholders: Vec::new(),
    });
    thread.depth = 1;
    while !batch.stop.load(Relaxed) && !batch.expansions.spent.load(Relaxed) {
        let idx = batch.next.fetch_add(1, Relaxed);
        let Some(slot) = batch.chunks.get(idx) else {
            break;
        };
        let mut chunk = lock(slot);
        let ResolveChunk {
            blocks,
            cited,
            part: chunk_part,
            ..
        } = &mut *chunk;
        thread.start_part(batch.budgets);
        cited.clear();
        for (local_idx, block) in blocks.iter_mut().enumerate() {
            if thread.can_read() {
                thread.numbers_cites = false;
                thread.resolve_block_in_place(block);
                if thread.numbers_cites {
                    cited.push(local_idx);
                }
            }
        }
        let part = thread.take_part(batch.budgets);
        if part.doubtful || part.ordered_tex {
            batch.stop.store(true, Relaxed);
        }
        *chunk_part = Some(part);
    }
    thread.shared = None;
    thread.expansions = None;
    thread.depth = 0;
}

fn run_shift_loop(batch: &ResolveBatch) {
    loop {
        let idx = batch.next.fetch_add(1, Relaxed);
        let Some(slot) = batch.chunks.get(idx) else {
            break;
        };
        let mut chunk = lock(slot);
        let shift = chunk.shift;
        if shift == 0 || chunk.cited.is_empty() {
            continue;
        }
        let cited = std::mem::take(&mut chunk.cited);
        for local_idx in cited {
            if let Some(block) = chunk.blocks.get_mut(local_idx) {
                shift_cites_block(block, shift);
            }
        }
    }
}

pub(in crate::block) struct ActiveThreads<'a, 'r> {
    threads: &'a Threads<'r>,
    pool: &'a WorkerPool,
    caller: Parser,
}

impl ActiveThreads<'_, '_> {
    /// Does the work of `Parser::resolve_document` for the blocks `top` of
    /// `blocks` using the worker pool kept alive from `Threads::read`.
    pub(in crate::block) fn resolve(
        &mut self,
        parser: &mut Parser,
        blocks: &mut [Block],
        top: &[usize],
    ) -> bool {
        if parser.deep || !parser.inlines_have_no_order() {
            return false;
        }
        if top.is_empty() || (forced().is_none() && top.len() < 16) {
            return false;
        }
        let size = top.len().div_ceil(self.threads.count * 8).max(1);
        let mut chunks = Vec::with_capacity(top.len().div_ceil(size));
        for chunk_indices in top.chunks(size) {
            let mut chunk_blocks = Vec::with_capacity(chunk_indices.len());
            for &idx in chunk_indices {
                if let Some(slot) = blocks.get_mut(idx) {
                    chunk_blocks.push(std::mem::replace(slot, Block::HorizontalRule));
                }
            }
            chunks.push(Mutex::new(ResolveChunk {
                blocks: chunk_blocks,
                cited: Vec::new(),
                part: None,
                shift: 0,
            }));
        }
        let share = chunks.len().max(1) as u64;
        let mut budgets = parser.budgets().map(|left| left / share);
        budgets[3] = parser.expansion_left;
        let shared = Arc::new(std::mem::take(&mut parser.defs));
        let expansions = Arc::new(Expansions {
            limit: parser.expansion_left,
            used: AtomicU64::new(0),
            spent: AtomicBool::new(false),
        });
        let batch = Arc::new(ResolveBatch {
            shared: Arc::clone(&shared),
            expansions: Arc::clone(&expansions),
            budgets,
            stop: AtomicBool::new(false),
            next: AtomicUsize::new(0),
            chunks,
        });
        let dispatched = self.pool.dispatch(PoolTask::Resolve(Arc::clone(&batch)));
        run_resolve_loop(&mut self.caller, &batch);
        if dispatched {
            self.pool.wait_busy_zero();
            self.pool.clear_task();
        }
        if batch.stop.load(Relaxed) {
            parser.doubtful = true;
            return true;
        }
        if expansions.spent.load(Relaxed) {
            parser.shared = Some(shared);
            let parts: Vec<Part> = batch
                .chunks
                .iter()
                .filter_map(|slot| lock(slot).part.take())
                .collect();
            parser.reach_limit(parts.into_iter());
            return true;
        }
        count(Count::Parts, batch.chunks.len());
        let mut cited_blocks = 0usize;
        let mut cited_chunks = 0usize;
        for slot in &batch.chunks {
            let mut chunk = lock(slot);
            if parser.note_number != 0 && !chunk.cited.is_empty() {
                chunk.shift = parser.note_number;
                cited_blocks += chunk.cited.len();
                cited_chunks += 1;
            }
            if let Some(part) = chunk.part.take() {
                parser.absorb(part, 0);
            }
        }
        if cited_blocks > 0 {
            if cited_blocks < 16_384 || cited_chunks <= 1 {
                for slot in &batch.chunks {
                    let mut chunk = lock(slot);
                    let shift = chunk.shift;
                    if shift == 0 || chunk.cited.is_empty() {
                        continue;
                    }
                    let cited = std::mem::take(&mut chunk.cited);
                    for local_idx in cited {
                        if let Some(block) = chunk.blocks.get_mut(local_idx) {
                            shift_cites_block(block, shift);
                        }
                    }
                }
            } else {
                batch.next.store(0, Relaxed);
                let dispatched = self.pool.dispatch(PoolTask::Shift(Arc::clone(&batch)));
                run_shift_loop(&batch);
                if dispatched {
                    self.pool.wait_busy_zero();
                    self.pool.clear_task();
                }
            }
        }
        for (chunk_indices, slot) in top.chunks(size).zip(&batch.chunks) {
            let mut chunk = lock(slot);
            for (&idx, block) in chunk_indices.iter().zip(chunk.blocks.drain(..)) {
                if let Some(dst) = blocks.get_mut(idx) {
                    *dst = block;
                }
            }
        }
        true
    }
}

pub(super) struct Threads<'r> {
    count: usize,
    section_size: usize,
    /// The most threads of the process, without the callers.
    most: usize,
    depth: usize,
    fork: &'r Fork<'r>,
}

impl<'r> Threads<'r> {
    /// Returns `None` when one thread must read the text of `len` bytes.
    pub(super) fn new(parser: &Parser, len: usize, fork: &'r Fork<'r>) -> Option<Self> {
        let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
        let (count, section_size) = thread_count(len, cores);
        let supported = part_base(1).is_some() && u32::try_from(len).is_ok();
        let start = parser.deadline.and_then(|end| end.checked_sub(START_TIME));
        let in_time = Context::check_deadline_at(start).is_ok();
        (count > 1 && supported && in_time && !parser.track_spans && parser.max_depth > 0).then(
            || Threads {
                count,
                section_size,
                most: cores - 1,
                depth: thread_depth(),
                fork,
            },
        )
    }

    fn parser(&self) -> Parser {
        let mut parser = (self.fork)();
        parser.thread_depth = self.depth;
        parser
    }

    /// Returns a slot for each thread that can help the caller with `jobs`
    /// jobs, or `None` when the caller must do the work alone.
    fn slots(&self, jobs: usize) -> Option<Vec<Slot>> {
        let slots: Vec<Slot> = (1..self.count.min(jobs))
            .map_while(|_| Slot::take(self.most))
            .collect();
        (!slots.is_empty() || (jobs > 1 && forced().is_some())).then_some(slots)
    }

    /// Runs `job` on the caller and on one thread for each slot. The job must
    /// take its work from a shared queue, because the system can refuse to
    /// start a thread.
    #[cfg(test)]
    fn run(slots: &[Slot], job: &(dyn Fn() + Sync)) {
        std::thread::scope(|scope| {
            for _ in slots {
                let thread = std::thread::Builder::new().stack_size(STACK);
                if thread.spawn_scoped(scope, job).is_err() {
                    break;
                }
            }
            job();
        });
    }

    /// Returns `None` when one parser must read the whole text.
    pub(super) fn read(&self, text: &str) -> Option<(Parser, Result<Pandoc>)> {
        let mut spans = Spans {
            text,
            size: self.section_size.min(LEAD_SIZE),
            // No thread starts before the caller has read this section.
            most: (8 * LEAD_SIZE).max(text.len() / 8),
            next: Span {
                number: 1,
                start: 0,
                end: 0,
                line: 1,
                next_line: 1,
            },
        };
        let lead = spans.next().filter(|lead| lead.end < text.len())?;
        let mut lead_parser = self.parser();
        let ready = match lead_parser.read_section(text, lead, LEAD_SIZE / PART_AFTER) {
            Ok(section) if section.error.is_some() => {
                return self.join(lead_parser, text, vec![section], None);
            }
            Ok(section) => vec![section],
            Err(Unread::Unsure) => Vec::new(),
            Err(Unread::Open | Unread::Failed) => return None,
        };
        (spans.size, spans.most) = (self.section_size, usize::MAX);
        let next = spans.next().filter(|next| next.end < text.len())?;
        let rest = text.len() - next.end;
        let slots = self.slots(1 + rest.div_ceil(self.section_size))?;
        count(Count::Tried, 1);
        let job = ReadJob {
            text,
            after: self.section_size / PART_AFTER,
            count: self.count,
            spans: Mutex::new(std::iter::once(next).chain(spans)),
            done: Mutex::new(ready),
            missed: AtomicUsize::new(0),
            // The parser of the document stops at an error, so no section after it
            // counts. When most sections do not count, more threads waste work.
            stop: AtomicBool::new(false),
        };
        let pool = WorkerPool::new();
        let result = std::thread::scope(|scope| {
            for _ in &slots {
                {
                    let mut st = lock(&pool.state);
                    st.alive += 1;
                    st.busy += 1;
                }
                let thread = std::thread::Builder::new().stack_size(STACK);
                if thread
                    .spawn_scoped(scope, || {
                        let _alive = AliveGuard(&pool);
                        let mut worker = self.parser();
                        {
                            let _busy = BusyGuard(&pool);
                            run_read_loop(&mut worker, &job);
                        }
                        let mut seen = 0u64;
                        loop {
                            let task = {
                                let mut st = lock(&pool.state);
                                while st.generation == seen {
                                    st = pool
                                        .wake_workers
                                        .wait(st)
                                        .unwrap_or_else(PoisonError::into_inner);
                                }
                                seen = st.generation;
                                match &st.task {
                                    PoolTask::Idle => continue,
                                    PoolTask::Resolve(b) => PoolTask::Resolve(Arc::clone(b)),
                                    PoolTask::Shift(b) => PoolTask::Shift(Arc::clone(b)),
                                    PoolTask::Exit => break,
                                }
                            };
                            let _busy = BusyGuard(&pool);
                            match task {
                                PoolTask::Resolve(batch) => run_resolve_loop(&mut worker, &batch),
                                PoolTask::Shift(batch) => run_shift_loop(&batch),
                                PoolTask::Idle | PoolTask::Exit => {}
                            }
                        }
                    })
                    .is_err()
                {
                    let mut st = lock(&pool.state);
                    st.alive -= 1;
                    st.busy -= 1;
                    break;
                }
            }
            let _shutdown = PoolShutdown(&pool);
            let mut caller = self.parser();
            run_read_loop(&mut caller, &job);
            pool.wait_busy_zero();
            let ready = std::mem::take(&mut *lock(&job.done));
            let mut active = ActiveThreads {
                threads: self,
                pool: &pool,
                caller,
            };
            self.join(lead_parser, text, ready, Some(&mut active))
        })?;
        count(Count::Read, 1);
        Some(result)
    }

    fn join(
        &self,
        mut parser: Parser,
        text: &str,
        ready: Vec<Section>,
        active: Option<&mut ActiveThreads<'_, '_>>,
    ) -> Option<(Parser, Result<Pandoc>)> {
        parser.ready = ready;
        let doc = parser.join_sections(text, active);
        let stopped = matches!(doc, Err(Error::Cancelled | Error::Timeout));
        (stopped || !parser.doubtful).then_some((parser, doc))
    }
}

impl Parser {
    /// Stops a parser that reads one part, and leaves its text to the caller.
    /// Returns `false` in the parser of the document.
    pub(super) fn leave_open(&mut self) -> bool {
        if !self.is_part() {
            return false;
        }
        self.open = true;
        self.fail(Error::Cancelled);
        true
    }

    /// Stops this parser and returns `true` when its thread has no stack for
    /// text at `depth`. The parser of the document continues.
    #[inline]
    pub fn stop_if_too_deep(&mut self, depth: usize) -> bool {
        if depth < self.thread_depth {
            return false;
        }
        self.deep = true;
        self.leave_open()
    }

    /// Records that the result of this thread can differ from the one of a
    /// parser that reads the whole document.
    pub fn doubt(&mut self) {
        self.doubtful |= self.later.is_some();
    }

    /// Tells whether this parser reads one part of the document.
    pub fn is_part(&self) -> bool {
        self.later.is_some()
    }

    pub fn most_depth(&self) -> usize {
        if self.is_part() {
            self.max_depth.min(self.thread_depth)
        } else {
            self.max_depth
        }
    }

    /// Stops at the placeholder where one parser reaches the limit on
    /// expansions, so that the messages are the same. The place is in `parts`,
    /// because the threads exceeded the limit in them.
    fn reach_limit(&mut self, parts: impl Iterator<Item = Part>) {
        for part in parts {
            // A part that used all of the limit can be incomplete.
            if part.used[3] < self.expansion_left {
                self.absorb(part, 0);
                continue;
            }
            for (index, depth) in part.placeholders {
                self.depth = depth;
                self.resolve_placeholder(index);
                if !self.can_read() {
                    return;
                }
            }
        }
        self.doubtful = true;
    }

    pub fn last_line(&mut self) -> u32 {
        if self.end_line == 0 {
            self.doubt();
        }
        self.end_line
    }

    pub fn defer_raw_tex(&mut self, raw: &str) {
        self.phase2_extra += 1;
        self.note_ordered_tex(raw);
    }

    /// Records whether one parser must read all raw TeX in order. This is
    /// necessary when `raw` can define a macro for the text after it, or has a
    /// command whose argument can nest too deep for the stack of a thread.
    pub fn note_ordered_tex(&mut self, raw: &str) {
        self.ordered_tex |= [
            "def",
            "let",
            "ommand",
            "nvironment",
            "Operator",
            "eval",
            "UseName",
            "ExpandArgs",
        ]
        .iter()
        .any(|part| raw.contains(part));
    }

    /// Returns what is left of the limits on repeated work.
    pub fn budgets(&self) -> [u64; 4] {
        [
            self.split_budget as u64,
            self.label_budget as u64,
            self.failed_cite_budget as u64,
            self.expansion_left,
        ]
    }

    fn set_budgets(&mut self, [split, label, cite, expansion]: Budgets) {
        self.split_budget = split as usize;
        self.label_budget = label as usize;
        self.failed_cite_budget = cite as usize;
        self.expansion_left = expansion;
    }

    fn start_part(&mut self, budgets: Budgets) {
        self.set_budgets(budgets);
        self.later = Some(Vec::new());
    }

    /// Returns the part that this parser read with `budgets`.
    fn take_part(&mut self, budgets: Budgets) -> Part {
        let left = self.budgets();
        let placeholders = self
            .expansions
            .as_mut()
            .map_or_else(Vec::new, |expansions| {
                expansions.count();
                std::mem::take(&mut expansions.placeholders)
            });
        Part {
            used: std::array::from_fn(|k| budgets[k].saturating_sub(left[k])),
            doubtful: self.doubtful || self.read_error.is_some(),
            raw_tex: self.phase2_extra > 0,
            pending: std::mem::take(&mut self.pending),
            placeholders,
            later: self.later.take().unwrap_or_default(),
            log: std::mem::take(&mut self.log),
            meta: std::mem::take(&mut self.meta),
            top_headers: std::mem::take(&mut self.top_header_blocks),
            top_resolve: std::mem::take(&mut self.top_resolve_blocks),
            used_notes: std::mem::take(&mut self.used_notes),
            note_number: std::mem::take(&mut self.note_number),
            graphicspath_texts: std::mem::take(&mut self.graphicspath_texts),
            ordered_tex: self.ordered_tex,
            kept_html: self.kept_html,
            has_escaped_period: self.has_escaped_period,
        }
    }

    /// Adds what a thread read after the text of this parser. The blocks of
    /// the thread come after `blocks` other blocks.
    fn absorb(&mut self, mut part: Part, blocks: usize) {
        let mut log = part.log.into_iter();
        let mut done = 0;
        for (messages, label, line, definition) in part.later {
            self.log.extend(log.by_ref().take(messages - done));
            done = messages;
            self.define(label, line, definition);
        }
        self.log.extend(log);
        let left = self.budgets();
        self.set_budgets(std::array::from_fn(|k| {
            left[k].saturating_sub(part.used[k])
        }));
        for (key, value) in part.meta.0 {
            self.meta.insert(key, value);
        }
        for (own, more) in [
            (&mut self.top_header_blocks, &mut part.top_headers),
            (&mut self.top_resolve_blocks, &mut part.top_resolve),
        ] {
            more.iter_mut().for_each(|k| *k += blocks);
            own.append(more);
        }
        self.used_notes.append(&mut part.used_notes);
        self.note_number += part.note_number;
        self.graphicspath_texts.append(&mut part.graphicspath_texts);
        self.ordered_tex |= part.ordered_tex;
        self.kept_html |= part.kept_html;
        self.has_escaped_period |= part.has_escaped_period;
    }

    fn reset_for_section(&mut self, expansion_left: u64) {
        (self.cold.reset_cold_state)(self);
        self.has_spans = false;
        self.inline_sink = None;
        self.source_line = 1;
        self.inline_directory.clear();
        self.depth = 0;
        self.log.clear();
        self.defs = Definitions::default();
        self.shared = None;
        self.expansions = None;
        self.pending = Pending::default();
        self.expansion_left = expansion_left;
        self.read_error = None;
        self.deadline_steps = 0;
        self.note_pos.clear();
        self.used_notes.clear();
        self.end_blank = false;
        self.token_scopes.clear();
        self.rest = RestHandoff::Off;
        if !self.idset.is_empty() {
            self.idset = FastIdentifierSet::default();
        }
        self.example_count = 0;
        self.note_number = 0;
        self.in_note = false;
        self.split_budget = 0;
        self.label_budget = 0;
        self.failed_cite_budget = 0;
        self.open_cite_groups = 0;
        self.counting = false;
        self.inline_cells = false;
        self.kept_html = false;
        self.graphicspath_texts.clear();
        self.has_escaped_period = false;
        self.has_macros = false;
        self.markdown_inside = false;
        self.in_fenced_div = false;
        self.emphasis_failures = 0;
        self.block_tag_cuts = 0;
        self.crossing_closers = 0;
        self.in_list = false;
        self.gobble = 0;
        self.gobbled = (0, 0, 0, 0);
        self.end_line = 1;
        self.cut_line = None;
        self.meta = Meta::default();
        for buf in &mut self.inline_buffers {
            buf.clear();
        }
        for map in &mut self.memo_buffers {
            map.clear();
        }
        for buf in &mut self.emphasis_buffers {
            buf.clear();
        }
        self.scratch.clear();
        self.id_buf.clear();
        self.plain_spans.clear();
        if let Some(tables) = &self.spare_tables {
            tables.reset();
        }
        for buf in &mut self.ln_buffers {
            buf.clear();
        }
        self.no_final_newline = false;
        self.no_trailing_newline = false;
        self.trailing_space_break = false;
        self.phase2_extra = 0;
        self.top_header_blocks.clear();
        self.top_resolve_blocks.clear();
        self.tracking_top = false;
        self.pending_base = 0;
        self.later = None;
        self.doubtful = false;
        self.open = false;
        self.deep = false;
        self.ordered_tex = false;
        self.numbers_cites = false;
        self.finished_headers = 0;
        self.ready.clear();
        self.stop_line = u32::MAX;
        self.stopped_at = 0;
        self.top_blocks.clear();
    }

    fn read_section(
        &mut self,
        text: &str,
        span: Span,
        after: usize,
    ) -> std::result::Result<Section, Unread> {
        let expansion_left = self.expansion_left;
        let result = self.read_section_inner(text, span, after);
        self.reset_for_section(expansion_left);
        result
    }

    fn read_section_inner(
        &mut self,
        text: &str,
        span: Span,
        after: usize,
    ) -> std::result::Result<Section, Unread> {
        let len = (span.end - span.start) as u64;
        let budgets = [4 * len, len, 8 * len, self.expansion_left];
        self.start_part(budgets);
        let Some(base) = part_base(span.number) else {
            return Err(Unread::Unsure);
        };
        self.pending_base = base;
        let mut end = span.end;
        while end < text.len().min(span.end + after) {
            let rest = text.get(end..).unwrap_or_default();
            end += rest.find('\n').map_or(rest.len(), |k| k + 1);
        }
        let last = span.end == text.len();
        if !last {
            self.stop_line = span.next_line;
        }
        let lines = text.get(span.start..end).unwrap_or_default();
        let blocks = self.read_lines(lines, span.line, end == text.len());
        if self.open {
            return Err(Unread::Open);
        }
        let Ok(blocks) = blocks else {
            return Err(Unread::Failed);
        };
        if matches!(self.read_error, Some(Error::Cancelled | Error::Timeout)) {
            return Err(Unread::Failed);
        }
        let error = self.read_error.take();
        if error.is_none() && !last && self.stopped_at != span.next_line {
            return Err(Unread::Open);
        }
        let part = self.take_part(budgets);
        if part.doubtful {
            return Err(match error {
                Some(_) => Unread::Failed,
                None => Unread::Unsure,
            });
        }
        Ok(Section {
            span,
            blocks,
            part,
            error,
        })
    }

    /// Reads `text` with the sections of `ready`, which are in any order.
    fn join_sections(
        &mut self,
        text: &str,
        threads: Option<&mut ActiveThreads<'_, '_>>,
    ) -> Result<Pandoc> {
        self.check_now()?;
        self.start_document(text.len());
        self.ready
            .sort_cold_by_key(|section| std::cmp::Reverse(section.span.number));
        let sections = self.ready.first().map_or(0, |last| last.span.number);
        self.defs
            .pending
            .resize_with(sections + 1, Pending::default);
        let mut total_blocks = 0usize;
        let mut total_headers = 0usize;
        let mut total_resolve = 0usize;
        for section in &self.ready {
            total_blocks += section.blocks.len();
            total_headers += section.part.top_headers.len();
            total_resolve += section.part.top_resolve.len();
        }
        self.top_header_blocks.reserve(total_headers);
        self.top_resolve_blocks.reserve(total_resolve);
        let mut blocks = Vec::with_capacity(total_blocks);
        let (mut at, mut line) = (0, 1);
        while self.read_error.is_none()
            && let Some(span) = self.take_section(line, &mut blocks)
        {
            (at, line) = (span.end, span.next_line);
        }
        if at < text.len() {
            self.top_blocks = blocks;
            blocks = self.read_lines(text.get(at..).unwrap_or_default(), line, true)?;
        }
        self.finish_document(blocks, threads)
    }

    /// Takes the section that starts on line `line`, when a thread read it,
    /// and drops the sections before it.
    pub(super) fn take_section(&mut self, line: u32, out: &mut Vec<Block>) -> Option<Span> {
        let mut taken = None;
        while taken.is_none()
            && let Some(mut section) = self.ready.pop_if(|section| section.span.line <= line)
        {
            // A spent budget stops some searches. With `latex_macros`, the
            // parser keeps each raw block after a `\graphicspath`.
            if section.span.line == line
                && std::iter::zip(section.part.used, self.budgets()).all(|(used, left)| used < left)
                && (!section.part.raw_tex || self.graphicspath_texts.is_empty())
            {
                if let Some(pending) = self.defs.pending.get_mut(section.span.number) {
                    *pending = std::mem::take(&mut section.part.pending);
                }
                self.defs.has_sections = true;
                self.absorb(section.part, out.len());
                out.append(&mut section.blocks);
                self.read_error = section.error;
                taken = Some(section.span);
                count(Count::Sections, 1);
            }
        }
        self.stop_line = self
            .ready
            .last()
            .map_or(u32::MAX, |section| section.span.line);
        taken
    }

    /// Tells whether the inline phase reads each block with the same result
    /// in any order.
    pub(super) fn inlines_have_no_order(&self) -> bool {
        !self.strip_comments
            && !self.ordered_tex
            && !self.defs.ordered_lookups
            && self.finished_headers == self.defs.header_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only one test at a time can compare [`ACTIVE`] with a number.
    static ONE_TEST: Mutex<()> = Mutex::new(());

    fn threads(most: usize) -> Threads<'static> {
        Threads {
            count: 8,
            section_size: 1,
            most,
            depth: THREAD_DEPTH,
            fork: &|| unreachable!("the test reads no text"),
        }
    }

    #[test]
    fn all_readers_share_the_threads_of_the_process() {
        let _one_test = lock(&ONE_TEST);
        assert!(threads(0).slots(100).is_none());
        assert!(threads(7).slots(1).is_none());
        let first = threads(5).slots(4).expect("three threads are free");
        let second = threads(5).slots(100).expect("two threads are free");
        assert_eq!((first.len(), second.len()), (3, 2));
        assert!(threads(5).slots(100).is_none());
        drop(first);
        assert_eq!(threads(5).slots(100).map(|slots| slots.len()), Some(3));
        drop(second);
        assert_eq!(Slot::active(), 0);
    }

    #[test]
    fn each_thread_gives_its_slot_back() {
        let _one_test = lock(&ONE_TEST);
        let caller = std::thread::current().id();
        for panics in [false, true] {
            let slots = threads(5).slots(100).expect("five threads are free");
            let run = move || {
                Threads::run(&slots, &|| {
                    let on_caller = std::thread::current().id() == caller;
                    assert!(on_caller || !panics, "a planned panic");
                });
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
            assert_eq!(result.is_err(), panics);
            assert_eq!(Slot::active(), 0);
        }
    }
}
