//! Work that several threads share.

use std::cell::Cell;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, Builder, Scope};

/// Calls `work` for each index below `count` and returns the results in their
/// order. The caller is one of the `threads`, and each thread has a state of
/// its own. A thread stops at its first `None`.
///
/// The result of an index is `None` when its thread stopped or panicked, so the
/// caller does that index.
pub fn share<S: Default, T: Send>(
    count: usize,
    threads: usize,
    work: impl Fn(&mut S, usize) -> Option<T> + Sync,
) -> Vec<Option<T>> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new((0..count).map(|_| None).collect::<Vec<_>>());
    let run = || {
        let mut state = S::default();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                break;
            }
            let Some(result) = work(&mut state, index) else {
                break;
            };
            if let Some(place) = lock(&results).get_mut(index) {
                *place = Some(result);
            }
        }
    };
    thread::scope(|scope| {
        start(scope, threads.min(count).saturating_sub(1), &run);
        run();
    });
    results.into_inner().unwrap_or_else(PoisonError::into_inner)
}

/// Starts `count` threads that call `work`. When a thread does not start or
/// panics, the other threads have its work.
fn start<'scope>(scope: &'scope Scope<'scope, '_>, count: usize, work: &'scope (dyn Fn() + Sync)) {
    for _ in 0..count {
        let run = move || {
            let _ = catch_unwind(AssertUnwindSafe(work));
        };
        let _ = Builder::new().spawn_scoped(scope, run);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Jobs<J, R> {
    waiting: VecDeque<J>,
    running: usize,
    results: Vec<Option<R>>,
    closed: bool,
}

struct Shared<J, R> {
    jobs: Mutex<Jobs<J, R>>,
    pushed: Condvar,
    finished: Condvar,
}

impl<J, R> Shared<J, R> {
    fn next(&self) -> Option<J> {
        let is_idle = |jobs: &mut Jobs<J, R>| jobs.waiting.is_empty() && !jobs.closed;
        let mut jobs = (self.pushed.wait_while(lock(&self.jobs), is_idle))
            .unwrap_or_else(PoisonError::into_inner);
        if jobs.closed {
            return None;
        }
        jobs.running += 1;
        jobs.waiting.pop_front()
    }

    fn finish(&self, result: Option<R>) {
        let mut jobs = lock(&self.jobs);
        jobs.running -= 1;
        jobs.results.push(result);
        self.finished.notify_one();
    }
}

pub(crate) enum Taken<J, R> {
    Job(J),
    Result(R),
}

pub(crate) struct Queue<'q, J, R> {
    threads: usize,
    start: &'q dyn Fn(),
    started: Cell<bool>,
    shared: &'q Shared<J, R>,
}

impl<J, R> Queue<'_, J, R> {
    pub(crate) fn threads(&self) -> usize {
        self.threads
    }

    pub(crate) fn push(&self, job: J) {
        if !self.started.replace(true) {
            (self.start)();
        }
        lock(&self.shared.jobs).waiting.push_back(job);
        self.shared.pushed.notify_one();
    }

    /// Returns a result, or a job that no thread has. When the threads have all
    /// jobs, this waits for a result. `None` is the result of a job that panics,
    /// and the end of all jobs.
    pub(crate) fn take(&self) -> Option<Taken<J, R>> {
        let is_early = |jobs: &mut Jobs<J, R>| {
            jobs.results.is_empty() && jobs.waiting.is_empty() && jobs.running > 0
        };
        let jobs = lock(&self.shared.jobs);
        let mut jobs = (self.shared.finished.wait_while(jobs, is_early))
            .unwrap_or_else(PoisonError::into_inner);
        match jobs.results.pop() {
            Some(result) => result.map(Taken::Result),
            None => jobs.waiting.pop_front().map(Taken::Job),
        }
    }
}

impl<J, R> Drop for Queue<'_, J, R> {
    fn drop(&mut self) {
        lock(&self.shared.jobs).closed = true;
        self.shared.pushed.notify_all();
    }
}

/// Calls `body` with a queue. The first job starts `threads` threads, and each
/// one calls `work` for its jobs with a state of its own.
pub(crate) fn serve<J: Send, S: Default, R: Send, T>(
    threads: usize,
    work: impl Fn(&mut S, J) -> R + Sync,
    body: impl FnOnce(&Queue<'_, J, R>) -> T,
) -> T {
    let shared = Shared {
        jobs: Mutex::new(Jobs {
            waiting: VecDeque::new(),
            running: 0,
            results: Vec::new(),
            closed: false,
        }),
        pushed: Condvar::new(),
        finished: Condvar::new(),
    };
    let run = || {
        let mut state = S::default();
        while let Some(job) = shared.next() {
            let result = catch_unwind(AssertUnwindSafe(|| work(&mut state, job))).ok();
            if result.is_none() {
                state = S::default();
            }
            shared.finish(result);
        }
    };
    thread::scope(|scope| {
        body(&Queue {
            threads,
            start: &|| start(scope, threads, &run),
            started: Cell::new(false),
            shared: &shared,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_index_gets_one_result_for_each_number_of_threads() {
        for threads in 0..=8 {
            let results = share(100, threads, |_: &mut (), index| Some(index * 2));
            assert!(results.into_iter().eq((0..100).map(|n| Some(n * 2))));
        }
        assert!(share(0, 4, |_: &mut (), index| Some(index)).is_empty());
    }

    #[test]
    fn a_thread_that_stops_or_panics_leaves_its_index_to_the_caller() {
        let stopped = share(4, 1, |_: &mut (), index| (index < 2).then_some(index));
        assert_eq!(stopped, [Some(0), Some(1), None, None]);

        let started = AtomicUsize::new(0);
        let caller = thread::current().id();
        let results = share(2, 2, |_: &mut (), index| {
            started.fetch_add(1, Ordering::SeqCst);
            while started.load(Ordering::SeqCst) < 2 {
                thread::yield_now();
            }
            assert_eq!(thread::current().id(), caller, "the other thread fails");
            Some(index)
        });
        assert_eq!(results.into_iter().flatten().count(), 1);
    }

    #[test]
    fn a_queue_does_each_job_one_time_for_each_number_of_threads() {
        for threads in 0..=4 {
            let double = |_: &mut (), number: usize| number * 2;
            let mut results = serve(threads, double, |queue| {
                (0..50).for_each(|number| queue.push(number));
                (0..50)
                    .map(|_| match queue.take().unwrap() {
                        Taken::Job(number) => number * 2,
                        Taken::Result(result) => result,
                    })
                    .collect::<Vec<_>>()
            });
            results.sort_unstable();
            assert!(results.into_iter().eq((0..50).map(|n| n * 2)), "{threads}");
        }
    }

    #[test]
    fn a_large_number_of_threads_starts_a_small_number() {
        static STARTED: AtomicUsize = AtomicUsize::new(0);
        struct Counted;
        impl Default for Counted {
            fn default() -> Self {
                STARTED.fetch_add(1, Ordering::SeqCst);
                Self
            }
        }

        let results = share(200, 100, |_: &mut Counted, index| Some(index));
        assert!(results.into_iter().eq((0..200).map(Some)));
        let started = STARTED.swap(0, Ordering::SeqCst);
        assert!(started <= 32, "{started} threads share the work");

        serve(100, |_: &mut Counted, ()| (), |queue| queue.push(()));
        let started = STARTED.swap(0, Ordering::SeqCst);
        assert!((1..32).contains(&started), "{started} threads serve");
    }

    #[test]
    fn a_job_that_panics_has_no_result_and_the_next_job_gets_a_new_state() {
        let begun = AtomicUsize::new(0);
        let count = |jobs: &mut usize, fails: bool| {
            *jobs += 1;
            begun.fetch_add(1, Ordering::SeqCst);
            assert!(!fails, "the job fails");
            *jobs
        };
        let results = serve(1, count, |queue| {
            [(1, false), (2, false), (3, true), (4, false)].map(|(number, fails)| {
                queue.push(fails);
                while begun.load(Ordering::SeqCst) < number {
                    thread::yield_now();
                }
                match queue.take()? {
                    Taken::Job(_) => unreachable!("a thread has the job"),
                    Taken::Result(jobs) => Some(jobs),
                }
            })
        });
        assert_eq!(results, [Some(1), Some(2), None, Some(1)]);
    }
}
