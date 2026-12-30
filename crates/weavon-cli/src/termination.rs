//! The executable owns the signal handlers. A signal only sets a flag.
//! The main thread cancels the active work and waits for the conversion
//! thread, which owns the workers, filters and temporary files.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

static SIGNAL: AtomicUsize = AtomicUsize::new(0);
static TOKEN: OnceLock<weavon::CancelToken> = OnceLock::new();
static DONE: AtomicBool = AtomicBool::new(false);

pub(crate) fn token() -> Option<weavon::CancelToken> {
    TOKEN.get().cloned()
}

pub(crate) fn interrupted() -> bool {
    SIGNAL.load(Ordering::Acquire) != 0
}

pub(crate) fn was_interrupted(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::Interrupted && interrupted()
}

pub(crate) fn check() -> weavon::Result<()> {
    if interrupted() {
        Err(weavon::Error::Cancelled)
    } else {
        Ok(())
    }
}

pub(crate) fn install_or_report() -> bool {
    if let Err(error) = install() {
        let _ = crate::stderr::text(&format!(
            "weavon: cannot install the interrupt handler. {error}\n"
        ));
        return false;
    }
    true
}

fn install() -> std::io::Result<()> {
    let token = TOKEN.get_or_init(weavon::CancelToken::new);
    #[cfg(unix)]
    {
        use signal_hook::consts::signal::{SIGHUP, SIGINT, SIGTERM};
        for number in [SIGINT, SIGTERM, SIGHUP] {
            signal_hook::flag::register_usize(number, &SIGNAL, number as usize)?;
            signal_hook::flag::register(number, token.flag())?;
        }
    }
    #[cfg(windows)]
    {
        let flag = token.flag();
        ctrlc::set_handler(move || {
            SIGNAL.store(2, Ordering::Release);
            flag.store(true, Ordering::Release);
        })
        .map_err(std::io::Error::other)?;
    }
    Ok(())
}

pub(crate) fn finish_direct(code: i32) -> i32 {
    finish(code)
}

#[cfg(unix)]
static SHALLOW_DONE: AtomicBool = AtomicBool::new(false);

pub(crate) struct BlockingGuard(#[cfg(unix)] Option<thread::JoinHandle<()>>);

#[cfg(unix)]
impl Drop for BlockingGuard {
    fn drop(&mut self) {
        SHALLOW_DONE.store(true, Ordering::Release);
        if let Some(handle) = self.0.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

#[inline(never)]
fn signal_timed_out(stopping: &mut Option<Instant>, on_first: impl FnOnce()) -> bool {
    if !interrupted() {
        return false;
    }
    let since = stopping.get_or_insert_with(|| {
        on_first();
        Instant::now()
    });
    since.elapsed() >= Duration::from_secs(3)
}

#[cfg(unix)]
#[cold]
#[inline(never)]
fn watch_shallow_loop() {
    let mut stopping = None;
    while !SHALLOW_DONE.load(Ordering::Acquire) {
        if signal_timed_out(&mut stopping, || {}) && !SHALLOW_DONE.swap(true, Ordering::AcqRel) {
            std::process::exit(finish(130));
        }
        thread::park_timeout(Duration::from_millis(10));
    }
}

#[inline(never)]
pub(crate) fn watch_shallow_blocking() -> Option<BlockingGuard> {
    if !crate::shallow::in_shallow_main_thread() {
        return None;
    }
    #[cfg(unix)]
    {
        SHALLOW_DONE.store(false, Ordering::Release);
        let handle = crate::runtime_helpers::start_thread(
            "weavon-watch",
            128 << 10,
            Box::new(watch_shallow_loop),
        )
        .ok()?;
        Some(BlockingGuard(Some(handle)))
    }
    #[cfg(not(unix))]
    None
}

pub(crate) fn complete(caller: thread::Thread) {
    DONE.store(true, Ordering::Release);
    caller.unpark();
}

pub(crate) fn run_on_thread(process: bool, work: Box<dyn FnOnce() -> i32 + Send>) -> i32 {
    let caller = thread::current();
    let code = std::sync::Arc::new(AtomicI32::new(62));
    let slot = std::sync::Arc::clone(&code);
    let worker = crate::runtime_helpers::start_thread(
        "weavon-main",
        crate::CONVERSION_STACK_BYTES,
        Box::new(move || {
            slot.store(work(), Ordering::Release);
            if process {
                complete(caller);
            }
        }),
    );
    match worker {
        Ok(handle) if process => join(handle, &code),
        Ok(handle) => {
            if handle.join().is_ok() {
                code.load(Ordering::Acquire)
            } else {
                62
            }
        }
        Err(error) => {
            let _ = crate::stderr::text(&format!(
                "weavon: cannot start the conversion thread. {error}\n"
            ));
            62
        }
    }
}

pub(crate) fn join(worker: thread::JoinHandle<()>, code: &AtomicI32) -> i32 {
    let mut stopping = None;
    let mut forwarded = false;
    while !DONE.load(Ordering::Acquire) && !worker.is_finished() {
        let timed_out = signal_timed_out(&mut stopping, || {
            if let Some(token) = TOKEN.get() {
                token.cancel();
            }
            worker.thread().unpark();
        });
        if stopping.is_some() {
            forwarded = forwarded || crate::memory::child::interrupt();
            // A blocking read of standard input may never return.
            if timed_out {
                return finish(130);
            }
        }
        thread::park_timeout(Duration::from_millis(10));
    }
    let exit = if worker.join().is_ok() {
        code.load(Ordering::Acquire)
    } else {
        62
    };
    finish(exit)
}

pub(crate) fn cleanup() {
    crate::staged::cleanup();
    crate::terminal::reset_modes();
}

fn finish(code: i32) -> i32 {
    cleanup();
    let signal = SIGNAL.load(Ordering::Acquire) as i32;
    if signal == 0 {
        return code;
    }
    #[cfg(unix)]
    let _ = signal_hook::low_level::emulate_default_handler(signal);
    128 + signal
}
