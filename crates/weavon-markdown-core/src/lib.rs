//! Hot Pandoc Markdown block, pipe-table, and inline parser core compiled at
//! `opt-level = "s"` in `dist` builds.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]
#![allow(
    missing_docs,
    reason = "this crate is an internal split of `weavon-markdown`; its items are not public API"
)]

pub mod block;
pub mod inline;
pub mod labels;
pub mod tables;
pub mod tokens;

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// The work counter of the time tests.
    pub static STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// The number of cache answers that differ from the plain scan, or
    /// `None` when the cache test does not run.
    pub static CACHE_MISMATCHES: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Runs `plain` when the cache test runs, without counting its steps, and
/// counts a mismatch when it differs from `cached`.
#[cfg(any(test, feature = "test-hooks"))]
pub fn check_cache<T: PartialEq>(cached: &T, plain: impl FnOnce() -> T) {
    let Some(count) = CACHE_MISMATCHES.with(std::cell::Cell::get) else {
        return;
    };
    let steps = STEPS.with(std::cell::Cell::get);
    let differs = plain() != *cached;
    STEPS.with(|s| s.set(steps));
    CACHE_MISMATCHES.with(|m| m.set(Some(count + u64::from(differs))));
}

/// Counts `n` units of work. Only test builds count.
#[inline]
pub fn step(n: usize) {
    #[cfg(any(test, feature = "test-hooks"))]
    STEPS.with(|s| s.set(s.get().saturating_add(n as u64)));
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = n;
}
