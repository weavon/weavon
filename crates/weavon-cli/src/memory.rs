//! The memory limit of the `weavon` program, with the counting allocator and
//! the watcher thread.

pub mod child;
pub(crate) mod rts;

use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, Thread};
use std::time::Duration;

use weavon::memory::{LimitOptions, MEMORY_EXIT_CODE, MemoryLimit, STOP_MARK};
use weavon_alloc::CountingAllocator;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

const PERIOD: Duration = Duration::from_millis(1);

const IDLE: u8 = 0;
const WATCHING: u8 = 1;
const WRITING: u8 = 2;
const STOPPED: u8 = 3;

/// Returns the live heap of the process in bytes since the allocator started
/// to count, or 0 before it starts.
pub fn live_bytes() -> usize {
    ALLOCATOR.live()
}

pub(crate) fn count_from_now() {
    ALLOCATOR.limit(NonZeroUsize::MAX);
}

/// What the watcher writes to standard error before it stops the process.
#[non_exhaustive]
pub enum OnStop {
    /// [`STOP_MARK`], for the parent process.
    Mark,
    /// These bytes, for the user.
    Report(Box<[u8]>),
}

struct State {
    phase: AtomicU8,
    limit: usize,
}

/// The thread that stops the process when the live heap of a conversion
/// passes the limit. It reads the heap only between [`Watcher::arm`] and
/// [`Watcher::finish`], and sleeps at other times.
pub struct Watcher {
    state: Arc<State>,
    thread: Thread,
}

impl Watcher {
    /// Sets the ceiling of the allocator to two times `limit` and starts the
    /// watcher thread. When the live heap is already above the ceiling, the
    /// allocator refuses the next allocation and the process aborts.
    ///
    /// # Errors
    ///
    /// The thread does not start.
    pub fn start(limit: MemoryLimit, on_stop: OnStop) -> io::Result<Self> {
        let limit_bytes = usize::try_from(limit.bytes()).unwrap_or(usize::MAX);
        let ceiling = usize::try_from(limit.ceiling()).unwrap_or(usize::MAX);
        ALLOCATOR.limit(NonZeroUsize::new(ceiling).unwrap_or(NonZeroUsize::MAX));
        let state = Arc::new(State {
            phase: AtomicU8::new(IDLE),
            limit: limit_bytes,
        });
        let watched = Arc::clone(&state);
        let work = move || watch(&watched, &on_stop);
        let handle = crate::start_thread("weavon-memory", 64 << 10, Box::new(work))?;
        Ok(Self {
            state,
            thread: handle.thread().clone(),
        })
    }

    /// Starts to watch a conversion.
    pub fn arm(&self) {
        ALLOCATOR.reset_peak();
        self.state.phase.store(WATCHING, Ordering::Release);
        self.thread.unpark();
    }

    /// Ends the watch before the conversion writes its result, so that the
    /// watcher cannot stop the process in the middle of the write. Returns
    /// the peak live heap, or `None` when the watcher already stops the
    /// process.
    pub fn finish(&self) -> Option<usize> {
        match self.state.phase.compare_exchange(
            WATCHING,
            WRITING,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) | Err(WRITING) => {}
            Err(_) => return None,
        }
        Some(ALLOCATOR.peak())
    }

    /// Lets the watcher sleep until the next [`Watcher::arm`].
    pub fn rest(&self) {
        self.state.phase.store(IDLE, Ordering::Release);
    }
}

fn watch(state: &State, on_stop: &OnStop) {
    loop {
        if state.phase.load(Ordering::Acquire) != WATCHING {
            thread::park();
            continue;
        }
        if ALLOCATOR.peak() > state.limit
            && state
                .phase
                .compare_exchange(WATCHING, STOPPED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            let bytes: &[u8] = match on_stop {
                OnStop::Mark => STOP_MARK,
                OnStop::Report(bytes) => bytes,
            };
            let _ = io::stderr().write_all(bytes);
            std::process::exit(MEMORY_EXIT_CODE);
        }
        thread::sleep(PERIOD);
    }
}

static PROCESS_WATCHER: OnceLock<Watcher> = OnceLock::new();

pub(crate) fn limit_conversion(
    limit: Option<MemoryLimit>,
    json: crate::JsonMode,
) -> weavon::Result<Option<i32>> {
    let Some(limit) = limit else {
        return Ok(None);
    };
    let code = child::limit(limit, || {
        let mut report = limit.message(LimitOptions::Memory);
        if json.enabled() {
            report = weavon::error::ErrorRecord::new("E_LIMIT", &report, None).json();
        }
        report.push('\n');
        report
    })
    .map_err(|error| app_err!("--max-memory: {}", display: error))?;
    Ok(code)
}

pub(crate) fn start_watch(limit: MemoryLimit, on_stop: OnStop) -> io::Result<()> {
    let watcher = Watcher::start(limit, on_stop)?;
    watcher.arm();
    let _ = PROCESS_WATCHER.set(watcher);
    Ok(())
}

pub(crate) fn limited() -> bool {
    PROCESS_WATCHER.get().is_some()
}

/// Do not release buffered output when a transient allocation crossed the
/// limit between samples. The watcher owns the diagnostic and exit status.
pub(crate) fn check_peak() {
    if let Some(watcher) = PROCESS_WATCHER.get()
        && watcher.state.phase.load(Ordering::Acquire) == WATCHING
        && ALLOCATOR.peak() > watcher.state.limit
    {
        watcher.thread.unpark();
        wait_for_stop();
    }
}

fn wait_for_stop() -> ! {
    loop {
        thread::park();
    }
}

pub(crate) fn finish_staging() {
    if let Some(watcher) = PROCESS_WATCHER.get() {
        let Some(peak) = watcher.finish() else {
            wait_for_stop();
        };
        if peak > watcher.state.limit {
            watcher.state.phase.store(WATCHING, Ordering::Release);
            watcher.thread.unpark();
            wait_for_stop();
        }
    }
}

/// Returns the path that starts a new process of this program. On Linux it
/// is `/proc/self/exe`, which names the running program also after an
/// upgrade moves or replaces its file.
pub(crate) fn this_program() -> io::Result<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let running = std::path::Path::new("/proc/self/exe");
        if running.exists() {
            return Ok(running.to_path_buf());
        }
    }
    std::env::current_exe()
}

#[cfg(feature = "server")]
pub(crate) fn child_isolation() -> crate::Result<weavon_server::worker::Isolation> {
    this_program()
        .map(weavon_server::worker::Isolation::Children)
        .map_err(|error| app_err!("the path of this program is not known: {}", display: error))
}

#[cfg(feature = "server")]
pub(crate) fn serve_child(arguments: &[String]) -> i32 {
    let [kind, limit] = arguments else {
        let _ = crate::stderr::text(cold!("weavon: a worker needs a kind and a limit\n"));
        return 2;
    };
    let Ok(limit) = limit.parse::<u64>() else {
        let _ = crate::stderr::text(cold!("weavon: the limit of a worker is not a number\n"));
        return 2;
    };
    let served = Watcher::start(MemoryLimit::from_bytes(limit), OnStop::Mark).and_then(|watcher| {
        weavon_server::worker::serve_child_with_scan(
            kind,
            &watcher,
            crate::subcommands::check::Report::injection,
        )
    });
    match served {
        Ok(()) => 0,
        Err(error) => {
            let _ = crate::stderr::text(&say!("weavon: worker: {}\n", display: error));
            1
        }
    }
}

#[cfg(feature = "server")]
impl weavon_server::worker::Guard for Watcher {
    fn arm(&self) {
        Watcher::arm(self);
    }

    fn finish(&self) -> Option<u64> {
        Watcher::finish(self).map(|peak| peak as u64)
    }

    fn rest(&self) {
        Watcher::rest(self);
    }
}
