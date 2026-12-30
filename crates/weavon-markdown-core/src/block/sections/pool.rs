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
    pub(super) chunks: Vec<Mutex<ResolveChunk>>,
}

pub(super) enum PoolTask {
    Idle,
    Resolve(Arc<ResolveBatch>),
    Shift(Arc<ResolveBatch>),
    Exit,
}

pub(super) struct PoolState {
    pub(super) generation: u64,
    pub(super) task: PoolTask,
    pub(super) alive: usize,
    pub(super) busy: usize,
}

pub(super) struct WorkerPool {
    pub(super) state: Mutex<PoolState>,
    pub(super) wake_workers: Condvar,
    pub(super) wake_main: Condvar,
}

impl WorkerPool {
    pub(super) fn new() -> Self {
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

    #[inline(never)]
    pub(super) fn wait_busy_zero(&self) {
        let mut st = lock(&self.state);
        while st.busy > 0 {
            st = self
                .wake_main
                .wait(st)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    #[inline(never)]
    pub(super) fn dispatch(&self, task: PoolTask) -> bool {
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

    #[inline(never)]
    pub(super) fn clear_task(&self) {
        lock(&self.state).task = PoolTask::Idle;
    }

    #[inline(never)]
    pub(super) fn shutdown(&self) {
        let mut st = lock(&self.state);
        st.task = PoolTask::Exit;
        st.generation = st.generation.wrapping_add(1);
        self.wake_workers.notify_all();
    }
}

pub(super) struct PoolShutdown<'a>(pub(super) &'a WorkerPool);

impl Drop for PoolShutdown<'_> {
    #[inline(never)]
    fn drop(&mut self) {
        self.0.shutdown();
    }
}

pub(super) struct AliveGuard<'a>(pub(super) &'a WorkerPool);

impl Drop for AliveGuard<'_> {
    #[inline(never)]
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

pub(super) struct BusyGuard<'a>(pub(super) &'a WorkerPool);

impl Drop for BusyGuard<'_> {
    #[inline(never)]
    fn drop(&mut self) {
        let mut st = lock(&self.0.state);
        st.busy = st.busy.saturating_sub(1);
        if st.busy == 0 {
            self.0.wake_main.notify_one();
        }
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

#[inline(never)]
pub(super) fn run_resolve_loop(thread: &mut Parser, batch: &ResolveBatch) {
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
