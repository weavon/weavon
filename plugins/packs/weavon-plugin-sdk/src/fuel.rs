//! The questions of a plugin about the fuel and the memory of its host.

use std::collections::TryReserveError;
#[cfg(any(target_arch = "wasm32", test))]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// The fuel limit of `PluginLimits::restricted` of `weavon-wasm-filter`, which
/// `weavon --sandbox` uses. A run has this fuel when the host does not tell the
/// fuel, and when [`run_on_bytes`](crate::run_on_bytes) runs the entry.
pub const RESTRICTED_FUEL: u64 = 25_000_000;

/// The fuel that a run keeps for the steps between two calls of [`proceed`].
#[cfg(any(target_arch = "wasm32", test))]
const KEPT_UNITS: u64 = 300_000;

/// The state of the one run of a module.
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, Default)]
pub(crate) struct Gauge {
    /// The fuel of the host at the start of the run.
    start: AtomicU64,
    /// The gauge asks for memory again when the run has used this fuel.
    ask_memory_at: AtomicU64,
    /// While the host has more fuel than this, most answers need only [`Gauge::is_enough`].
    quick_above: AtomicU64,
    /// The largest reserve of a step before the next question about memory.
    reserve: AtomicU64,
    is_stopped: AtomicBool,
}

#[cfg(any(target_arch = "wasm32", test))]
impl Gauge {
    const fn new() -> Self {
        Gauge {
            start: AtomicU64::new(0),
            ask_memory_at: AtomicU64::new(0),
            quick_above: AtomicU64::new(u64::MAX),
            reserve: AtomicU64::new(0),
            is_stopped: AtomicBool::new(false),
        }
    }

    /// Tells whether the host has so much fuel in `answer` that the run can do a step of
    /// `units`. Most questions end here.
    #[inline]
    fn is_enough(&self, answer: i64, units: u64) -> bool {
        let fuel = u64::try_from(answer).unwrap_or_default();
        fuel > self.quick_above.load(Relaxed)
            && fuel.saturating_sub(units) > self.reserve.load(Relaxed)
    }

    fn stop(&self) {
        self.is_stopped.store(true, Relaxed);
        self.quick_above.store(u64::MAX, Relaxed);
    }

    /// Tells whether a host with `fuel` has `units`, and the fuel to release the memory
    /// of the run after a failure. After some steps, this also asks `has_memory`.
    fn has(&self, fuel: Option<u64>, units: u64, has_memory: impl FnOnce() -> bool) -> bool {
        const UNITS_BETWEEN_MEMORY: u64 = 100_000;
        if self.is_stopped.load(Relaxed) {
            return false;
        }
        let start = self.start.load(Relaxed);
        let used = fuel.map_or(u64::MAX, |fuel| start.saturating_sub(fuel));
        if !fuel.is_none_or(|fuel| is_sufficient(start, fuel, units)) {
            return false;
        }
        if used < self.ask_memory_at.load(Relaxed) {
            return true;
        }
        let ask_at = used.saturating_add(UNITS_BETWEEN_MEMORY);
        let has_memory = has_memory();
        if has_memory {
            self.ask_memory_at.store(ask_at, Relaxed);
            let reserve = KEPT_UNITS.saturating_add(ask_at / PART_TO_RELEASE);
            self.reserve.store(reserve, Relaxed);
            let quick_above = start.saturating_sub(ask_at);
            self.quick_above.store(quick_above, Relaxed);
        }
        has_memory
    }

    fn proceed(&self, fuel: Option<u64>, units: u64, has_memory: impl FnOnce() -> bool) -> bool {
        let is_running = self.has(fuel, units.saturating_add(KEPT_UNITS), has_memory);
        if !is_running {
            self.stop();
        }
        is_running
    }
}

/// To release memory uses less than one part in 25 of the fuel of the run.
#[cfg(any(target_arch = "wasm32", test))]
const PART_TO_RELEASE: u64 = 25;

/// Tells whether `fuel` is sufficient for `units` in a run that had `start` at its
/// start.
#[cfg(any(target_arch = "wasm32", test))]
fn is_sufficient(start: u64, fuel: u64, units: u64) -> bool {
    let used = start.saturating_sub(fuel);
    fuel >= units.saturating_add(used / PART_TO_RELEASE)
}

/// The fuel that the host gives in `answer`, or `None` for 0 or a negative number.
#[cfg(any(target_arch = "wasm32", test))]
fn known_fuel(answer: i64) -> Option<u64> {
    u64::try_from(answer).ok().filter(|&fuel| fuel > 0)
}

#[cfg(target_arch = "wasm32")]
mod host {
    use std::hint::black_box;

    use super::{Gauge, known_fuel};
    use crate::abi;

    pub(super) static GAUGE: Gauge = Gauge::new();

    #[inline]
    pub(super) fn has_fuel(units: u64) -> bool {
        let answer = abi::remaining_fuel();
        GAUGE.is_enough(answer, units) || compare(answer, units)
    }

    #[inline]
    pub(super) fn proceed(units: u64) -> bool {
        let answer = abi::remaining_fuel();
        GAUGE.is_enough(answer, units) || compare_or_stop(answer, units)
    }

    #[cold]
    #[inline(never)]
    fn compare(answer: i64, units: u64) -> bool {
        GAUGE.has(known_fuel(answer), units, has_memory)
    }

    #[cold]
    #[inline(never)]
    fn compare_or_stop(answer: i64, units: u64) -> bool {
        GAUGE.proceed(known_fuel(answer), units, has_memory)
    }

    /// Tells whether the run can get the memory for the steps between two questions.
    /// This releases the memory at once, so the next steps get it.
    fn has_memory() -> bool {
        const KEPT_BYTES: usize = 2 << 20;
        let mut memory = Vec::<u8>::new();
        black_box(&mut memory).try_reserve_exact(KEPT_BYTES).is_ok()
    }
}

/// Starts the gauge of the run, and gives the fuel of the host.
#[cfg(target_arch = "wasm32")]
pub(crate) fn start() -> u64 {
    let fuel = known_fuel(crate::abi::remaining_fuel()).unwrap_or(RESTRICTED_FUEL);
    host::GAUGE.start.store(fuel, Relaxed);
    fuel
}

/// Tells whether an answer of [`proceed`] stopped the run.
pub(crate) fn is_stopped() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        host::GAUGE.is_stopped.load(Relaxed)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// Tells whether the host still has `units` of fuel for the run, the fuel to release the
/// memory of the run after a failure, and memory for the next steps. The host ends a run
/// that has no fuel or no memory, and the user then gets no status of the plugin. So a
/// plugin asks before a large step. The answer is `true` when the host does not tell the
/// fuel, and outside WebAssembly.
#[inline]
pub fn has_fuel(units: u64) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        host::has_fuel(units)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = units;
        true
    }
}

/// Tells whether the run can do a step of `units`, as [`has_fuel`] does, and stops the
/// run at the first `false`. After it, each answer is `false`, and the status of the run
/// is [`Failure::Limit`](crate::Failure::Limit), whatever the entry returns. So a loop
/// with no `Result` can end early, and its caller does not have to know.
///
/// A step that uses much less than the fuel that is always left can give 0.
#[inline]
pub fn proceed(units: u64) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        host::proceed(units)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = units;
        true
    }
}

/// Tells whether a collection got more memory, which `memory` is the result of. Without
/// the memory, this stops the run as [`proceed`] does.
///
/// ```
/// let mut words = vec!["a"];
/// assert!(weavon_plugin_sdk::has_room(words.try_reserve(10)));
/// ```
pub fn has_room(memory: Result<(), TryReserveError>) -> bool {
    if memory.is_err() {
        stop();
    }
    memory.is_ok()
}

fn stop() {
    #[cfg(target_arch = "wasm32")]
    host::GAUGE.stop();
}

/// Gives each of `items` while the run can [`proceed`].
///
/// ```
/// let lines = weavon_plugin_sdk::fueled("a\nb".lines());
/// assert_eq!(lines.collect::<Vec<_>>(), ["a", "b"]);
/// ```
pub fn fueled<T>(items: impl IntoIterator<Item = T>) -> impl Iterator<Item = T> {
    let mut items = Some(items.into_iter());
    std::iter::from_fn(move || {
        // The question comes before the item, because the release of a large item uses fuel.
        if proceed(0) {
            return items.as_mut()?.next();
        }
        // The run ends here, and it does not have the fuel to release the other items. A
        // native build always proceeds.
        std::mem::forget(items.take());
        None
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_step_leaves_a_part_of_the_used_fuel() {
        assert!(is_sufficient(1_000, 1_000, 1_000));
        assert!(!is_sufficient(1_000, 1_000, 1_001));
        assert!(is_sufficient(1_000, 500, 480));
        assert!(!is_sufficient(1_000, 500, 481));
        assert!(!is_sufficient(1_000, 500, u64::MAX));
    }

    #[test]
    fn a_host_that_tells_no_fuel_gives_no_known_fuel() {
        assert_eq!([0, -1, i64::MIN].map(known_fuel), [None; 3]);
        assert_eq!(known_fuel(1), Some(1));
        assert_eq!(known_fuel(i64::MAX), Some(i64::MAX as u64));
    }

    fn gauge(start: u64) -> Gauge {
        let gauge = Gauge::new();
        gauge.start.store(start, Relaxed);
        gauge
    }

    #[test]
    fn a_question_does_not_stop_the_run_and_a_refused_step_does() {
        let gauge = gauge(1_000_000);
        assert!(!gauge.has(Some(1_000_000), 1_000_001, || true));
        assert!(gauge.proceed(Some(1_000_000), 0, || true));
        assert!(!gauge.proceed(Some(1_000_000), 800_000, || true));
        assert!(!gauge.has(Some(1_000_000), 0, || true));
        assert!(!gauge.proceed(Some(1_000_000), 0, || true));
    }

    #[test]
    fn a_run_with_no_memory_stops_and_the_gauge_asks_again_after_some_steps() {
        let gauge = gauge(10_000_000);
        assert!(gauge.proceed(Some(10_000_000), 0, || true));
        assert!(gauge.proceed(Some(9_950_000), 0, || false));
        assert!(!gauge.has(Some(9_800_000), 0, || false));
        assert!(gauge.proceed(Some(9_800_000), 0, || true));
        assert!(!gauge.proceed(Some(9_600_000), 0, || false));
        assert!(!gauge.proceed(Some(9_600_000), 0, || true));
    }

    #[test]
    fn a_quick_answer_is_the_answer_of_all_the_numbers() {
        let gauge = gauge(RESTRICTED_FUEL);
        assert!(!gauge.is_enough(i64::MAX, 0));
        assert!(gauge.proceed(Some(24_000_000), 0, || true));
        assert!(gauge.is_enough(23_950_000, 0));
        assert!(gauge.is_enough(23_950_000, 1_000_000));
        assert!(!gauge.is_enough(23_850_000, 0));
        for fuel in (0..24_000_000).step_by(9_973) {
            for units in [0, 1_000, 50_000, 23_000_000] {
                if gauge.is_enough(fuel as i64, units) {
                    let answer = gauge.proceed(Some(fuel), units, || false);
                    assert!(answer, "{fuel} {units}");
                }
            }
        }
        for answer in [0, -1, i64::MIN] {
            assert!(!gauge.is_enough(answer, 0));
        }
        gauge.stop();
        assert!(!gauge.is_enough(i64::MAX, 0));
    }

    #[test]
    fn a_host_that_tells_no_fuel_still_tells_that_it_has_no_memory() {
        let gauge = gauge(RESTRICTED_FUEL);
        assert!(gauge.proceed(None, u64::MAX, || true));
        assert!(!gauge.proceed(None, 0, || false));
    }
}
