//! The threads of the asynchronous calls.
//!
//! The threads of libuv cannot run them, because a call waits for its
//! callbacks, and a callback can need a thread of libuv to read a file. A
//! call that waits gives its place to the next one, so a callback can also
//! start more calls.

use std::collections::VecDeque;
use std::io;
use std::num::NonZero;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;

/// The stack of a thread, which is as large as the stack of the main thread.
const STACK_BYTES: usize = 8 << 20;

pub(crate) type Job = Box<dyn FnOnce() + Send>;

struct Pool {
    waiting: VecDeque<Job>,
    running: usize,
}

static POOL: Mutex<Pool> = Mutex::new(Pool {
    waiting: VecDeque::new(),
    running: 0,
});

fn pool() -> MutexGuard<'static, Pool> {
    POOL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `job` in a thread, at once or when a thread is free.
pub(crate) fn spawn(job: Job) -> io::Result<()> {
    pool().waiting.push_back(job);
    start_thread()
}

/// Waits for `wait` in a thread of the pool while another call can run.
pub(crate) fn block<T>(wait: impl FnOnce() -> T) -> T {
    pool().running -= 1;
    // Without a new thread, the next call waits for a thread that ends.
    let _ = start_thread();
    let result = wait();
    pool().running += 1;
    result
}

/// Starts a thread when a job waits and the limit permits it.
fn start_thread() -> io::Result<()> {
    let limit = thread::available_parallelism().map_or(1, NonZero::get);
    let mut pool = pool();
    if pool.waiting.is_empty() || pool.running >= limit {
        return Ok(());
    }
    thread::Builder::new()
        .name("weavon".to_owned())
        .stack_size(STACK_BYTES)
        .spawn(run_jobs)?;
    pool.running += 1;
    Ok(())
}

fn run_jobs() {
    while let Some(job) = next_job() {
        job();
    }
}

fn next_job() -> Option<Job> {
    let mut pool = pool();
    let job = pool.waiting.pop_front();
    if job.is_none() {
        pool.running -= 1;
    }
    job
}
