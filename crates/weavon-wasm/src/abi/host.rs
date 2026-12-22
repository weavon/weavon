//! The calls from the module into its JavaScript host.
//!
//! The host gives the imports of the module `weavon_host`. `hooks` returns
//! the callbacks that the host has for the current call. `poll` returns 0,
//! [`CODE_CANCELLED`] or [`CODE_TIMEOUT`]. `call` runs a callback, and
//! `panicked` gets the message of a panic before the trap.
//!
//! WebAssembly has no signals and no second thread, so the module must ask
//! its host for a cancel. The global allocator counts the allocations and
//! asks after each [`POLL_INTERVAL`] of them, because each reader and writer
//! allocates memory while it works.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};

use weavon_core::CancelToken;

use super::owned_buffer;
use crate::api::{CODE_CANCELLED, CODE_TIMEOUT, WasmOutput, panic_detail};
use crate::session::{CallHost, Callback, Reply, Session};

/// The bit of `poll` in the result of `hooks`, after the bits of [`Callback`].
const POLL: u32 = 1 << 5;

/// The number of allocations between two calls of `poll`.
const POLL_INTERVAL: u32 = 1024;

/// The buffers of a reply. The host gets each one from `weavon_wasm_alloc`,
/// and the module frees it.
#[repr(C)]
struct RawReply {
    body: *mut u8,
    body_len: usize,
    info: *mut u8,
    info_len: usize,
}

#[allow(
    unsafe_code,
    reason = "declares the functions that the JavaScript host gives to the module"
)]
// SAFETY: `js/weavon.mjs` gives a function with this signature for each name.
// No function keeps a pointer after its return.
#[link(wasm_import_module = "weavon_host")]
unsafe extern "C" {
    safe fn hooks() -> u32;
    safe fn poll() -> i32;
    fn call(
        hook: u32,
        argument: u32,
        payload: *const u8,
        payload_len: usize,
        reply: *mut RawReply,
    ) -> i32;
    fn panicked(message: *const u8, message_len: usize);
}

struct PollingAllocator;

#[global_allocator]
static ALLOCATOR: PollingAllocator = PollingAllocator;

static ALLOCATIONS: AtomicU32 = AtomicU32::new(0);
/// The code that `poll` returned for the current operation, or 0.
static STOPPED: AtomicI32 = AtomicI32::new(0);
/// The token of the current operation. `None` turns the polls off.
static ACTIVE: Mutex<Option<CancelToken>> = Mutex::new(None);

#[allow(
    unsafe_code,
    reason = "a global allocator implements an unsafe trait and calls the allocator of the system"
)]
// SAFETY: each method gives its arguments to `System` without a change, and
// `System` keeps the contract of `GlobalAlloc`. `count` does not allocate.
unsafe impl GlobalAlloc for PollingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller keeps the contract of `GlobalAlloc::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller keeps the contract of `GlobalAlloc::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn count() {
    let count = ALLOCATIONS.load(Ordering::Relaxed).wrapping_add(1);
    ALLOCATIONS.store(count, Ordering::Relaxed);
    if count.is_multiple_of(POLL_INTERVAL) {
        ask_for_stop();
    }
}

#[cold]
fn ask_for_stop() {
    let Ok(active) = ACTIVE.try_lock() else {
        return;
    };
    let Some(token) = active.as_ref().filter(|token| !token.is_cancelled()) else {
        return;
    };
    let code = poll();
    if code != 0 {
        STOPPED.store(code, Ordering::Relaxed);
        token.cancel();
    }
}

/// Runs an operation with the callbacks of the host.
pub(super) fn with_session(operation: impl FnOnce(Session) -> WasmOutput) -> WasmOutput {
    static PANIC_HOOK: Once = Once::new();
    PANIC_HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| report_panic(panic_detail(info.payload()))));
    });
    let offered = hooks();
    let mut session = Session::wasm();
    let active = (offered & POLL != 0).then(CancelToken::new);
    session.cancel_token.clone_from(&active);
    session.set_host(offered, &(Arc::new(call_host) as CallHost));
    // A callback can start one more operation, so keep the state of this one.
    let outer = set_active(active);
    let outer_stop = STOPPED.swap(0, Ordering::Relaxed);
    let output = operation(session);
    let stop = STOPPED.swap(outer_stop, Ordering::Relaxed);
    set_active(outer);
    if output.code == CODE_CANCELLED && stop == CODE_TIMEOUT {
        return WasmOutput::timeout();
    }
    output
}

fn set_active(token: Option<CancelToken>) -> Option<CancelToken> {
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::replace(&mut *active, token)
}

#[allow(
    unsafe_code,
    reason = "calls the JavaScript host and takes the buffers of its reply"
)]
fn call_host(callback: Callback, argument: u32, payload: &str) -> Reply {
    let mut raw = RawReply {
        body: std::ptr::null_mut(),
        body_len: 0,
        info: std::ptr::null_mut(),
        info_len: 0,
    };
    // SAFETY: the pointers are valid for the call, and the host writes only
    // the four fields of `raw`.
    let status = unsafe {
        call(
            callback as u32,
            argument,
            payload.as_ptr(),
            payload.len(),
            &raw mut raw,
        )
    };
    // SAFETY: the host got each buffer from `weavon_wasm_alloc`, wrote each
    // byte, and does not use the buffer again.
    let (body, info) = unsafe {
        (
            owned_buffer(raw.body, raw.body_len),
            owned_buffer(raw.info, raw.info_len),
        )
    };
    Reply::new(status, body, &info)
}

#[allow(
    unsafe_code,
    reason = "gives the panic message in linear memory to the JavaScript host"
)]
fn report_panic(message: &str) {
    // SAFETY: the host copies `message.len()` bytes before it returns.
    unsafe { panicked(message.as_ptr(), message.len()) }
}
