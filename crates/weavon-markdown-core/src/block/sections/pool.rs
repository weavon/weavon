use super::{
    Budgets, Expansions, Part, Section, Span, Spans, ThreadExpansions, Unread, lock,
    shift_cites_block,
};
use crate::block::Parser;
use crate::block::definitions::Definitions;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use weavon_ast::Block;

pub(super) struct ResolveChunk {
    pub(super) blocks: Vec<Block>,
    pub(super) cited: Vec<usize>,
    pub(super) part: Option<Part>,
    pub(super) shift: i64,
}

pub(super) struct ResolveBatch {
    pub(super) shared: Arc<Definitions>,
    pub(super) expansions: Arc<Expansions>,
    pub(super) budgets: Budgets,
    pub(super) stop: AtomicBool,
    pub(super) next: AtomicUsize,
    /// Set when each part is read and only its citation numbers move.
    pub(super) shifts: AtomicBool,
    pub(super) chunks: Vec<Mutex<ResolveChunk>>,
}

struct PoolState {
    /// The number of threads that started.
    threads: usize,
    generation: u64,
    /// The work of this generation. With `None`, the threads end.
    batch: Option<Arc<ResolveBatch>>,
    /// The threads that finished this generation.
    done: usize,
    /// The threads that ended, also after a panic.
    gone: usize,
}

/// Keeps the threads of the read for the inline phase.
pub(super) struct WorkerPool {
    state: Mutex<PoolState>,
    wake_workers: Condvar,
    wake_main: Condvar,
}

impl WorkerPool {
    pub(super) fn new() -> Self {
        WorkerPool {
            state: Mutex::new(PoolState {
                threads: 0,
                generation: 0,
                batch: None,
                done: 0,
                gone: 0,
            }),
            wake_workers: Condvar::new(),
            wake_main: Condvar::new(),
        }
    }

    /// Runs `read` and then the batches of [`Self::run`] on a new thread.
    pub(super) fn serve(&self, read: impl FnOnce() -> Parser) {
        let _gone = Gone(self);
        let mut worker = read();
        let mut seen = 0;
        loop {
            let mut state = lock(&self.state);
            state.done += 1;
            self.wake_main.notify_one();
            while state.generation == seen {
                state = self
                    .wake_workers
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            seen = state.generation;
            let batch = state.batch.clone();
            drop(state);
            let Some(batch) = batch else { return };
            batch.run(&mut worker);
        }
    }

    /// Waits until all `threads` threads finished the read.
    pub(super) fn join_read(&self, threads: usize) {
        lock(&self.state).threads = threads;
        self.wait();
    }

    #[inline(never)]
    fn wait(&self) {
        let mut state = lock(&self.state);
        while state.done + state.gone < state.threads {
            state = self
                .wake_main
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.batch = None;
    }

    #[inline(never)]
    fn start(&self, batch: Option<Arc<ResolveBatch>>) {
        let mut state = lock(&self.state);
        state.done = 0;
        state.batch = batch;
        state.generation += 1;
        self.wake_workers.notify_all();
    }

    /// Runs `batch` on the caller and on all threads.
    pub(super) fn run(&self, caller: &mut Parser, batch: &Arc<ResolveBatch>) {
        self.start(Some(Arc::clone(batch)));
        batch.run(caller);
        self.wait();
    }
}

/// Ends the threads of a pool.
pub(super) struct PoolShutdown<'a>(pub(super) &'a WorkerPool);

impl Drop for PoolShutdown<'_> {
    fn drop(&mut self) {
        self.0.start(None);
    }
}

struct Gone<'a>(&'a WorkerPool);

impl Drop for Gone<'_> {
    fn drop(&mut self) {
        lock(&self.0.state).gone += 1;
        self.0.wake_main.notify_one();
    }
}

pub(super) struct ReadJob<'a> {
    pub(super) text: &'a str,
    pub(super) after: usize,
    pub(super) count: usize,
    pub(super) spans: Mutex<(Option<Span>, Spans<'a>)>,
    pub(super) done: Mutex<Vec<Section>>,
    pub(super) missed: AtomicUsize,
    pub(super) stop: AtomicBool,
}

#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
pub(super) fn run_read_loop(worker: &mut Parser, job: &ReadJob<'_>) {
    loop {
        let mut spans = lock(&job.spans);
        let span = if job.stop.load(Relaxed) {
            None
        } else {
            spans.0.take().or_else(|| spans.1.next())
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

impl ResolveBatch {
    fn run(&self, thread: &mut Parser) {
        if self.shifts.load(Relaxed) {
            run_shift_loop(self);
        } else {
            run_resolve_loop(thread, self);
        }
    }
}

#[inline(never)]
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

#[inline(never)]
pub(super) fn run_shift_loop(batch: &ResolveBatch) {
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
