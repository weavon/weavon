//! Kani proofs of the C ABI boundary. `cargo kani -p weavon-c` runs them.

#![allow(
    unsafe_code,
    reason = "the proofs call the unsafe C ABI functions and read raw memory"
)]

use super::*;
use crate::call::{failure, success};

/// The Kani model of `format!`. The proofs do not read the message texts, and
/// Kani does not finish on the formatting code of the standard library.
macro_rules! format {
    ($($part:tt)*) => {{
        let _ = format_args!($($part)*);
        String::new()
    }};
}

/// The Kani model of `std::panic::catch_unwind`, which Kani 0.68.0 cannot
/// compile. A panic is a failed proof, so `work` always returns here.
pub(super) fn catch_unwind<T>(work: impl FnOnce() -> T) -> std::thread::Result<T> {
    Ok(work())
}

/// The Kani model of `CString::from_raw`, which calls the C function `strlen`.
pub(super) unsafe fn c_string_from_raw(text: *mut c_char) -> CString {
    let mut len = 0;
    while unsafe { text.add(len).read() } != 0 {
        len += 1;
    }
    let bytes = ptr::slice_from_raw_parts_mut(text.cast::<u8>(), len + 1);
    unsafe { CString::from_vec_with_nul_unchecked(Box::from_raw(bytes).into_vec()) }
}

fn assert_empty(result: &WeavonResult) {
    assert!(result.status == WEAVON_OK);
    assert!(result.data.is_null() && result.len == 0 && result.error.is_null());
}

/// Releases `result` two times. Kani fails on a double free and on a read of
/// released memory.
fn assert_release_is_idempotent(mut result: WeavonResult) {
    unsafe { weavon_result_free(&raw mut result) };
    assert_empty(&result);
    unsafe { weavon_result_free(&raw mut result) };
    assert_empty(&result);
}

#[kani::proof]
#[kani::unwind(6)]
fn a_success_result_owns_its_bytes_and_a_zero_until_one_release() {
    let bytes: [u8; 3] = kani::any();
    let len: usize = kani::any_where(|len| *len <= bytes.len());
    let result = success(bytes[..len].to_vec());
    assert!(result.status == WEAVON_OK && result.error.is_null() && result.len == len);
    let at: usize = kani::any_where(|at| *at <= len);
    let expected = if at == len { 0 } else { bytes[at] };
    assert!(unsafe { result.data.add(at).read() } == expected);
    assert_release_is_idempotent(result);
}

#[kani::proof]
#[kani::unwind(6)]
fn a_failure_result_owns_its_message_until_one_release() {
    let bytes: [u8; 2] = kani::any();
    kani::assume(bytes.is_ascii());
    let status = kani::any();
    let result = failure(status, std::str::from_utf8(&bytes).unwrap());
    assert!(result.status == status && result.data.is_null() && result.len == 0);
    let kept = bytes.iter().filter(|byte| **byte != 0).count();
    assert!(unsafe { result.error.add(kept).read() } == 0);
    assert_release_is_idempotent(result);
}

#[kani::proof]
#[kani::unwind(2)]
fn a_null_result_and_an_empty_result_release_nothing() {
    unsafe { weavon_result_free(ptr::null_mut()) };
    assert_release_is_idempotent(WeavonResult::empty());
}

#[kani::proof]
fn bytes_arg_accepts_exactly_a_null_empty_input_and_a_buffer_in_the_limit() {
    let buffer: [u8; 4] = kani::any();
    let len: usize = kani::any();
    let limit = Limits::restricted().max_input_size;
    let empty = unsafe { bytes_arg("input", ptr::null(), len) };
    assert!(matches!(empty, Ok([])) == (len == 0));
    kani::assume(len <= buffer.len() || len as u64 > limit);
    match unsafe { bytes_arg("input", buffer.as_ptr(), len) } {
        Ok(bytes) => {
            assert!(bytes.as_ptr() == buffer.as_ptr() && bytes.len() == len);
        }
        Err(failure) => {
            assert!(failure.status() == WEAVON_ERR_INVALID_ARG && len as u64 > limit);
        }
    }
}

/// A short `struct_size` comes with only the size field. Kani fails on a read
/// past it.
#[kani::proof]
fn read_options_reads_no_byte_past_the_size_that_the_caller_gives() {
    const FULL: usize = std::mem::size_of::<WeavonConvertOptions>();
    let struct_size: usize = kani::any();
    let mode: i32 = kani::any();
    let mut options = weavon_convert_options_default();
    options.struct_size = struct_size;
    options.mode = mode;
    let read = if struct_size != 0 && struct_size < FULL {
        let short = struct_size;
        unsafe {
            read_options(
                (&raw const short).cast::<WeavonConvertOptions>(),
                "options",
                weavon_convert_options_default(),
            )
        }
    } else {
        unsafe {
            read_options(
                &raw const options,
                "options",
                weavon_convert_options_default(),
            )
        }
    };
    let accepted = struct_size == 0
        || (FULL..=MAX_OPTIONS_STRUCT_SIZE).contains(&struct_size)
            && struct_size % std::mem::align_of::<WeavonConvertOptions>() == 0;
    match read {
        Ok(read) => {
            assert!(accepted && read.mode == mode && read.struct_size == struct_size);
        }
        Err(failure) => {
            assert!(!accepted && failure.status() == WEAVON_ERR_INVALID_ARG);
        }
    }
}

#[kani::proof]
fn null_text_and_null_tokens_are_absent_arguments() {
    assert!(matches!(
        unsafe { optional_str("from", ptr::null()) },
        Ok(None)
    ));
    assert!(
        unsafe { required_str("to", ptr::null()) }
            .is_err_and(|failure| failure.status() == WEAVON_ERR_INVALID_ARG)
    );
    assert!(unsafe { optional_cancel_token(ptr::null()) }.is_none());
    unsafe {
        weavon_cancel_token_cancel(ptr::null_mut());
        assert!(weavon_cancel_token_is_cancelled(ptr::null()) == 0);
        weavon_cancel_token_free(ptr::null_mut());
    }
}

#[kani::proof]
fn a_token_keeps_its_state_in_each_clone_until_its_release() {
    let token = weavon_cancel_token_new();
    let clone = unsafe { optional_cancel_token(token) };
    assert!(unsafe { weavon_cancel_token_is_cancelled(token) } == 0);
    let cancel: bool = kani::any();
    if cancel {
        unsafe { weavon_cancel_token_cancel(token) };
        unsafe { weavon_cancel_token_cancel(token) };
    }
    assert!(unsafe { weavon_cancel_token_is_cancelled(token) } == i32::from(cancel));
    unsafe { weavon_cancel_token_free(token) };
    assert!(clone.is_some_and(|clone| clone.is_cancelled() == cancel));
}

#[kani::proof]
fn compat_mode_accepts_exactly_the_two_modes() {
    let mode: i32 = kani::any();
    let known = mode == WEAVON_MODE_NATIVE || mode == WEAVON_MODE_COMPAT_PANDOC_3_14;
    match compat_mode(mode) {
        Ok(compat) => {
            assert!(known && compat.is_native() == (mode == WEAVON_MODE_NATIVE));
        }
        Err(failure) => {
            assert!(!known && failure.status() == WEAVON_ERR_INVALID_ARG);
        }
    }
}
