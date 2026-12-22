//! WebAssembly has no signals and no second thread, so the module must ask
//! its host for a cancel. The global allocator counts the allocations and
//! asks after each [`ALLOCATIONS_PER_POLL`] of them, because each reader and writer
//! allocates memory while it works.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};

use weavon_core::CancelToken;

use super::owned_buffer;
use crate::api::{CODE_CANCELLED, CODE_TIMEOUT, WasmOutput, panic_detail};
use crate::session::{CallHost, Callback, Reply, Session};

const POLL_HOOK: u32 = 1 << 5;

const ALLOCATIONS_PER_POLL: u32 = 1024;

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
static ACTIVE: Mutex<Option<ActiveCall>> = Mutex::new(None);

struct ActiveCall {
    token: CancelToken,
    stop_code: i32,
}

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
    if count.is_multiple_of(ALLOCATIONS_PER_POLL) {
        ask_for_stop();
    }
}

#[cold]
fn ask_for_stop() {
    let Ok(mut active) = ACTIVE.try_lock() else {
        return;
    };
    let Some(call) = active.as_mut().filter(|call| !call.token.is_cancelled()) else {
        return;
    };
    call.stop_code = poll();
    if call.stop_code != 0 {
        call.token.cancel();
    }
}

pub(super) fn with_session(operation: impl FnOnce(Session) -> WasmOutput) -> WasmOutput {
    static PANIC_HOOK: Once = Once::new();
    PANIC_HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| report_panic(panic_detail(info.payload()))));
    });
    let offered = hooks();
    let mut session = Session::wasm();
    session.set_host(offered, &(Arc::new(call_host) as CallHost));
    let outer_call = replace_active((offered & POLL_HOOK != 0).then(|| ActiveCall {
        token: session.cancel_token(),
        stop_code: 0,
    }));
    let output = operation(session);
    let call = replace_active(outer_call);
    let timed_out = call.is_some_and(|call| call.stop_code == CODE_TIMEOUT);
    if output.code == CODE_CANCELLED && timed_out {
        return WasmOutput::timeout();
    }
    output
}

fn replace_active(call: Option<ActiveCall>) -> Option<ActiveCall> {
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::replace(&mut *active, call)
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
    // A callback can cancel the call, and a small document makes fewer than
    // `ALLOCATIONS_PER_POLL` allocations.
    ask_for_stop();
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
