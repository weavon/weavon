//! The executable owns the signal handlers. A signal only sets a flag.
//! The main thread cancels the active work and waits for the conversion
//! thread, which owns the workers, filters and temporary files.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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

pub(crate) fn complete(caller: thread::Thread) {
    DONE.store(true, Ordering::Release);
    caller.unpark();
}

pub(crate) fn join(worker: thread::JoinHandle<i32>) -> i32 {
    let mut stopping = None;
    let mut forwarded = false;
    while !DONE.load(Ordering::Acquire) && !worker.is_finished() {
        if interrupted() {
            let since = stopping.get_or_insert_with(|| {
                if let Some(token) = TOKEN.get() {
                    token.cancel();
                }
                worker.thread().unpark();
                Instant::now()
            });
            forwarded = forwarded || crate::memory::child::interrupt();
            // A blocking read of standard input may never return.
            if since.elapsed() >= Duration::from_secs(3) {
                return finish(130);
            }
        }
        thread::park_timeout(Duration::from_millis(10));
    }
    finish(worker.join().unwrap_or(62))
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
