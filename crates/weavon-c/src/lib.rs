//! The C ABI of Weavon (ADR 29).
//!
//! The header `include/weavon.h` declares the same functions, types and
//! constants. Each call:
//!
//! - catches each panic and gives [`WEAVON_ERR_PANIC`], so no unwind crosses
//!   the C ABI;
//! - runs on [`PureHost::sandboxed`] with [`Limits::restricted`], so it does
//!   not read or write host files, use the network or start processes;
//! - rejects an input larger than `max_input_size` and an output larger
//!   than `max_output_size` of [`Limits::restricted`];
//! - runs the work on a new thread with a stack of [`CALL_STACK_BYTES`], so
//!   a small stack of the host thread cannot overflow;
//! - frees each document tree with [`drop_deep`], so a deep tree does not
//!   overflow the stack.
//!
//! Only the pointer boundary is `unsafe`. The work is in safe functions.

use std::any::Any;
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use weavon::WEAVON_VERSION;
use weavon::formats;
use weavon::lint::{LintOptions, lint_document};
use weavon::pipeline::{PipelineOptions, PipelineResult, ReadDocument, convert_bytes, read_bytes};
use weavon::rag::{
    ChunkOptions, chunk_document, chunks_to_jsonl, clean_ast_for_llm, resolve_relative_urls,
};
use weavon_ast::Pandoc;
use weavon_ast::diff::{DiffOptions, diff_documents, render_criticmarkup_diff};
use weavon_ast::drop_deep;
use weavon_core::{
    CancelToken, CompatMode, Context, DiagnosticFormat, Error, Extension, FORMAT_EXTENSIONS,
    HtmlMathMethod, Limits, Output, PANDOC_VERSION, PureHost, WriterOptions,
    compile_default_template, render_human, render_json, render_sarif, templates::Val,
};

/// The call succeeded.
pub const WEAVON_OK: i32 = 0;
/// An argument is not valid.
pub const WEAVON_ERR_INVALID_ARG: i32 = 1;
/// The conversion failed.
pub const WEAVON_ERR_CONVERT: i32 = 2;
/// Weavon stopped on an internal error.
pub const WEAVON_ERR_PANIC: i32 = 3;
/// A string argument or a text input is not valid UTF-8.
pub const WEAVON_ERR_UTF8: i32 = 4;
/// The call was stopped by a [`WeavonCancelToken`].
pub const WEAVON_ERR_CANCELLED: i32 = 5;
/// The call exceeded its `timeout_ms` deadline.
pub const WEAVON_ERR_TIMEOUT: i32 = 6;

/// The Weavon behaviour, with the native extensions and steps.
pub const WEAVON_MODE_NATIVE: i32 = 0;
/// Output compatible with <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
pub const WEAVON_MODE_COMPAT_PANDOC_3_14: i32 = 1;
/// Backward-compatible alias for [`WEAVON_MODE_COMPAT_PANDOC_3_14`].
pub const WEAVON_MODE_COMPAT_PANDOC_3_13: i32 = 1;

/// The stack size of the thread that runs the work of a call. The server
/// uses the same size.
pub const CALL_STACK_BYTES: usize = 8 << 20;

/// The maximum nesting depth accepted by C ABI calls. Raised above
/// `Limits::restricted().max_nesting_depth` (64) so real-world HTML pages
/// with deeply nested layout elements succeed while stack bombs still stop
/// safely on the 8 MiB call stack.
pub const MAX_NESTING_DEPTH: usize = 512;

/// The result of a call. Release it with [`weavon_result_free`].
///
/// On success, `data` holds `len` output bytes and one more 0 byte, and
/// `error` is null. On failure, `data` is null, `len` is 0 and `error` is a
/// C string.
#[repr(C)]
#[derive(Debug)]
pub struct WeavonResult {
    /// One of the `WEAVON_OK` and `WEAVON_ERR_` codes.
    pub status: i32,
    /// The output bytes, followed by a 0 byte. Null on failure.
    pub data: *mut u8,
    /// The number of output bytes, without the trailing 0 byte.
    pub len: usize,
    /// The error message. Null on success.
    pub error: *mut c_char,
}

impl WeavonResult {
    /// Returns a result with null buffers. [`weavon_result_free`] leaves
    /// this value in a released result.
    pub const fn empty() -> Self {
        WeavonResult {
            status: WEAVON_OK,
            data: ptr::null_mut(),
            len: 0,
            error: ptr::null_mut(),
        }
    }
}

/// Extended conversion options for [`weavon_convert_ex`].
///
/// Initialize via [`weavon_convert_options_default`] so `struct_size` is
/// populated and unset fields default safely to `0` / null.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct WeavonConvertOptions {
    /// Size of this struct in bytes (`std::mem::size_of::<WeavonConvertOptions>()`).
    pub struct_size: usize,
    /// [`WEAVON_MODE_NATIVE`] (`0`) or [`WEAVON_MODE_COMPAT_PANDOC_3_14`] (`1`).
    pub mode: i32,
    /// Non-zero: HTML input keeps only the main article (native mode).
    pub main_content: i32,
    /// Non-zero: cleans the document for a language model (native mode).
    pub clean: i32,
    /// Optional base URL for relative links and images, or null.
    pub base_url: *const c_char,
    /// Maximum conversion time in milliseconds, or `0` for no timeout.
    pub timeout_ms: u64,
    /// Optional cooperative cancellation token, or null.
    pub cancel_token: *const WeavonCancelToken,
    /// Non-zero: emit a standalone document using the format's default template.
    pub standalone: u8,
    /// Non-zero: include a table of contents where the output format supports it.
    pub table_of_contents: u8,
    /// Reserved for future flags; zero-initialized by [`weavon_convert_options_default`].
    pub _reserved: [u8; 6],
    /// Optional HTML math method (`"mathml"`, `"plain"`, `"svg"`, `"mathjax"`, `"katex"`), or null.
    pub math_method: *const c_char,
}

/// Maximum accepted `WeavonConvertOptions.struct_size` for forward
/// compatibility with newer callers whose headers append additional fields.
const MAX_OPTIONS_STRUCT_SIZE: usize = 4096;

/// Reads caller-supplied [`WeavonConvertOptions`] with `struct_size` validation.
///
/// Accepts `struct_size == 0` (zero-initialized full struct) or an aligned
/// `struct_size >= size_of::<WeavonConvertOptions>()` up to
/// [`MAX_OPTIONS_STRUCT_SIZE`] for forward compatibility, and rejects any
/// smaller non-zero size so partial structs cannot be read past their bounds.
///
/// # Safety
///
/// If `options` is non-null, it points to at least the leading `struct_size`
/// field, and if `struct_size == 0` or `struct_size >= size_of::<WeavonConvertOptions>()`
/// it points to at least `size_of::<WeavonConvertOptions>()` readable bytes.
#[allow(
    unsafe_code,
    reason = "is an unsafe function over a raw pointer from the C caller"
)]
unsafe fn read_convert_options(
    options: *const WeavonConvertOptions,
) -> Result<WeavonConvertOptions, Failure> {
    if options.is_null() {
        return Ok(weavon_convert_options_default());
    }
    let full_size = std::mem::size_of::<WeavonConvertOptions>();
    let align = std::mem::align_of::<WeavonConvertOptions>();
    let base = options.cast::<u8>();
    // SAFETY: caller guarantees `options` points to at least `struct_size`.
    let struct_size = unsafe { ptr::read_unaligned(base.cast::<usize>()) };
    if struct_size != 0
        && (struct_size < full_size
            || struct_size > MAX_OPTIONS_STRUCT_SIZE
            || !struct_size.is_multiple_of(align))
    {
        return Err(Failure::InvalidArg(format!(
            "invalid WeavonConvertOptions.struct_size {struct_size} (expected 0 or >= {full_size})"
        )));
    }

    let mut opts = weavon_convert_options_default();
    macro_rules! read_field {
        ($field:ident, $ty:ty) => {
            let offset = std::mem::offset_of!(WeavonConvertOptions, $field);
            // SAFETY: `struct_size == 0` or `struct_size >= full_size`, so every
            // known field lies wholly within the caller buffer.
            opts.$field = unsafe { ptr::read_unaligned(base.add(offset).cast::<$ty>()) };
        };
    }
    read_field!(mode, i32);
    read_field!(main_content, i32);
    read_field!(clean, i32);
    read_field!(base_url, *const c_char);
    read_field!(timeout_ms, u64);
    read_field!(cancel_token, *const WeavonCancelToken);
    read_field!(standalone, u8);
    read_field!(table_of_contents, u8);
    read_field!(math_method, *const c_char);
    opts.struct_size = full_size;
    Ok(opts)
}

/// Maximum representable conversion timeout (100 years in milliseconds),
/// chosen so deadline checks behave consistently across macOS, Linux, and Windows.
const MAX_TIMEOUT_MS: u64 = 100 * 365 * 24 * 60 * 60 * 1_000;

fn parse_timeout_deadline(timeout_ms: u64) -> Result<Option<Instant>, Failure> {
    if timeout_ms == 0 {
        return Ok(None);
    }
    if timeout_ms > MAX_TIMEOUT_MS {
        return Err(Failure::InvalidArg(format!(
            "timeout_ms {timeout_ms} exceeds maximum ({MAX_TIMEOUT_MS})"
        )));
    }
    Instant::now()
        .checked_add(Duration::from_millis(timeout_ms))
        .map(Some)
        .ok_or_else(|| {
            Failure::InvalidArg(format!(
                "timeout_ms {timeout_ms} exceeds representable deadline"
            ))
        })
}

/// Returns a [`WeavonConvertOptions`] initialized with default values.
#[allow(unsafe_code, reason = "exports an unmangled C ABI symbol")]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_convert_options_default` in `weavon.h`.
#[unsafe(no_mangle)]
pub extern "C" fn weavon_convert_options_default() -> WeavonConvertOptions {
    WeavonConvertOptions {
        struct_size: std::mem::size_of::<WeavonConvertOptions>(),
        mode: WEAVON_MODE_NATIVE,
        main_content: 0,
        clean: 0,
        base_url: ptr::null(),
        timeout_ms: 0,
        cancel_token: ptr::null(),
        standalone: 0,
        table_of_contents: 0,
        _reserved: [0; 6],
        math_method: ptr::null(),
    }
}

/// Converts input with extended [`WeavonConvertOptions`] (including `standalone`
/// and `math_method`). Passing a null `options` pointer uses defaults.
///
/// # Safety
///
/// `input` is null or points to `input_len` readable bytes. `from` is null or a
/// NUL-terminated UTF-8 string. `to` is a NUL-terminated UTF-8 string. If
/// `options` is non-null, it must point to a valid [`WeavonConvertOptions`]
/// whose pointer fields (`base_url`, `cancel_token`, `math_method`) are null or
/// valid for the duration of the call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_convert_ex` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_convert_ex(
    input: *const u8,
    input_len: usize,
    from: *const c_char,
    to: *const c_char,
    options: *const WeavonConvertOptions,
) -> WeavonResult {
    guarded(
        || {
            // SAFETY: caller guarantees `options` is null or satisfies `read_convert_options`.
            let opts = unsafe { read_convert_options(options)? };
            let mode = compat_mode(opts.mode)?;
            // SAFETY: caller guarantees pointer contracts for all arguments and option fields.
            let (input, from, to, base_url, math_method, cancel_token) = unsafe {
                (
                    bytes_arg("input", input, input_len)?,
                    optional_str("from", from)?,
                    required_str("to", to)?,
                    optional_str("base_url", opts.base_url)?,
                    optional_str("math_method", opts.math_method)?,
                    optional_cancel_token(opts.cancel_token),
                )
            };
            check_input("input", input)?;
            let deadline = parse_timeout_deadline(opts.timeout_ms)?;
            let request = ConvertRequest {
                from,
                to,
                mode,
                main_content: opts.main_content != 0,
                clean: opts.clean != 0,
                base_url,
                deadline,
                cancel_token,
                standalone: opts.standalone != 0,
                math_method,
                table_of_contents: opts.table_of_contents != 0,
            };
            Ok((input, request))
        },
        |(input, request)| convert(input, &request),
    )
}

/// An opaque cooperative cancellation token for [`weavon_convert_ex`].
///
/// Create with [`weavon_cancel_token_new`], signal from any thread with
/// [`weavon_cancel_token_cancel`], query with
/// [`weavon_cancel_token_is_cancelled`], and release with
/// [`weavon_cancel_token_free`].
#[derive(Debug)]
pub struct WeavonCancelToken {
    inner: CancelToken,
}

/// Returns the Weavon version as a static C string. Do not free it.
#[allow(unsafe_code, reason = "exports an unmangled C ABI symbol")]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_version` in `weavon.h`.
#[unsafe(no_mangle)]
pub extern "C" fn weavon_version() -> *const c_char {
    static VERSION: OnceLock<CString> = OnceLock::new();
    VERSION
        .get_or_init(|| CString::new(WEAVON_VERSION).unwrap_or_default())
        .as_ptr()
}

/// Returns the supported input format names for `mode`, sorted alphabetically,
/// one per line (each ending with `\n`). Release the result with
/// [`weavon_result_free`].
#[allow(unsafe_code, reason = "exports an unmangled C ABI symbol")]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_list_input_formats` in `weavon.h`.
#[unsafe(no_mangle)]
pub extern "C" fn weavon_list_input_formats(mode: i32) -> WeavonResult {
    let outcome = catch_unwind(|| compat_mode(mode).map(list_input_formats));
    finish(outcome)
}

/// Returns the supported output format names for `mode`, sorted alphabetically,
/// one per line (each ending with `\n`). Release the result with
/// [`weavon_result_free`].
#[allow(unsafe_code, reason = "exports an unmangled C ABI symbol")]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_list_output_formats` in `weavon.h`.
#[unsafe(no_mangle)]
pub extern "C" fn weavon_list_output_formats(mode: i32) -> WeavonResult {
    let outcome = catch_unwind(|| compat_mode(mode).map(list_output_formats));
    finish(outcome)
}

/// Creates a new uncancelled [`WeavonCancelToken`]. Release it with
/// [`weavon_cancel_token_free`].
#[allow(unsafe_code, reason = "exports an unmangled C ABI symbol")]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_cancel_token_new` in `weavon.h`.
#[unsafe(no_mangle)]
pub extern "C" fn weavon_cancel_token_new() -> *mut WeavonCancelToken {
    catch_unwind(|| {
        Box::into_raw(Box::new(WeavonCancelToken {
            inner: CancelToken::new(),
        }))
    })
    .unwrap_or(ptr::null_mut())
}

/// Signals cancellation on `token`. Safe to call from any thread and more than
/// once. A null `token` is a no-op.
///
/// # Safety
///
/// `token` is null or points to a live token returned by
/// [`weavon_cancel_token_new`] that has not been freed.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_cancel_token_cancel` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_cancel_token_cancel(token: *mut WeavonCancelToken) {
    if token.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `token` is not null, and the caller guarantees it points to
        // a live `WeavonCancelToken`. `CancelToken::cancel` is atomic.
        let token = unsafe { &*token };
        token.inner.cancel();
    }));
}

/// Returns `1` if `token` has been cancelled, or `0` if it is active or null.
///
/// # Safety
///
/// `token` is null or points to a live token returned by
/// [`weavon_cancel_token_new`] that has not been freed.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_cancel_token_is_cancelled` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_cancel_token_is_cancelled(token: *const WeavonCancelToken) -> i32 {
    if token.is_null() {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `token` is not null, and the caller guarantees it points to
        // a live `WeavonCancelToken`. `CancelToken::is_cancelled` is atomic.
        let token = unsafe { &*token };
        i32::from(token.inner.is_cancelled())
    }))
    .unwrap_or(0)
}

/// Releases a token returned by [`weavon_cancel_token_new`]. A null `token` is
/// a no-op.
///
/// # Safety
///
/// `token` is null or points to a token returned by [`weavon_cancel_token_new`]
/// that is no longer referenced by any thread or in-flight call. The caller
/// must not use `token` after this call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_cancel_token_free` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_cancel_token_free(token: *mut WeavonCancelToken) {
    if token.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `weavon_cancel_token_new` created `token` with `Box::into_raw`,
        // and the caller releases it once with no concurrent users.
        drop(unsafe { Box::from_raw(token) });
    }));
}

/// Converts input from one format to another.
///
/// # Safety
///
/// `input` is null or points to `input_len` readable bytes. `from` is null
/// or a NUL-terminated string. `to` is a NUL-terminated string. The data
/// does not change during the call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_convert` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_convert(
    input: *const u8,
    input_len: usize,
    from: *const c_char,
    to: *const c_char,
    mode: i32,
) -> WeavonResult {
    // SAFETY: the caller keeps the contract of this function, which is the
    // contract of `weavon_convert_with_options` with null `base_url`.
    unsafe { weavon_convert_with_options(input, input_len, from, to, mode, 0, 0, ptr::null()) }
}

/// Converts input with the native options of the pipeline.
///
/// # Safety
///
/// `input` is null or points to `input_len` readable bytes. `from` and
/// `base_url` are null or NUL-terminated strings. `to` is a NUL-terminated
/// string. The data does not change during the call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_convert_with_options` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_convert_with_options(
    input: *const u8,
    input_len: usize,
    from: *const c_char,
    to: *const c_char,
    mode: i32,
    main_content: i32,
    clean: i32,
    base_url: *const c_char,
) -> WeavonResult {
    let mut opts = weavon_convert_options_default();
    opts.mode = mode;
    opts.main_content = main_content;
    opts.clean = clean;
    opts.base_url = base_url;
    // SAFETY: the caller keeps the contract of this function, and `opts` is a
    // valid stack-allocated `WeavonConvertOptions` for the duration of the call.
    unsafe { weavon_convert_ex(input, input_len, from, to, &opts) }
}

/// Compares two documents in native mode.
///
/// # Safety
///
/// `old_input` and `new_input` are null or point to `old_len` and
/// `new_len` readable bytes. `old_from`, `new_from` and `author` are null
/// or NUL-terminated strings. `to` is a NUL-terminated string. The data
/// does not change during the call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_diff` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_diff(
    old_input: *const u8,
    old_len: usize,
    old_from: *const c_char,
    new_input: *const u8,
    new_len: usize,
    new_from: *const c_char,
    to: *const c_char,
    author: *const c_char,
) -> WeavonResult {
    guarded(
        || {
            // SAFETY: the caller guarantees the pointer contract of each argument.
            let (old_input, old_from, new_input, new_from, to, author) = unsafe {
                (
                    bytes_arg("old_input", old_input, old_len)?,
                    optional_str("old_from", old_from)?,
                    bytes_arg("new_input", new_input, new_len)?,
                    optional_str("new_from", new_from)?,
                    required_str("to", to)?,
                    optional_str("author", author)?,
                )
            };
            check_input("old_input", old_input)?;
            check_input("new_input", new_input)?;
            let old = Document {
                input: old_input,
                from: old_from,
            };
            let new = Document {
                input: new_input,
                from: new_from,
            };
            Ok((old, new, to, author))
        },
        |(old, new, to, author)| diff(old, new, to, author),
    )
}

/// Splits a document into JSON Lines chunks in native mode.
///
/// # Safety
///
/// `input` is null or points to `input_len` readable bytes. `from` is null
/// or a NUL-terminated string. The data does not change during the call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_chunk` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_chunk(
    input: *const u8,
    input_len: usize,
    from: *const c_char,
    max_tokens: usize,
    overlap_tokens: usize,
    main_content: i32,
    clean: i32,
) -> WeavonResult {
    guarded(
        || {
            // SAFETY: the caller guarantees the pointer contract of each argument.
            let (input, from) = unsafe {
                (
                    bytes_arg("input", input, input_len)?,
                    optional_str("from", from)?,
                )
            };
            check_input("input", input)?;
            Ok(Document { input, from })
        },
        |document| {
            let options = ChunkOptions {
                max_tokens,
                overlap_tokens,
                ..ChunkOptions::default()
            };
            chunk(document, &options, main_content != 0, clean != 0)
        },
    )
}

/// Checks a document in native mode.
///
/// # Safety
///
/// `input` is null or points to `input_len` readable bytes. `from` is null
/// or a NUL-terminated string. `format` is a NUL-terminated string. The
/// data does not change during the call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_lint` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_lint(
    input: *const u8,
    input_len: usize,
    from: *const c_char,
    format: *const c_char,
) -> WeavonResult {
    guarded(
        || {
            // SAFETY: the caller guarantees the pointer contract of each argument.
            let (input, from, format) = unsafe {
                (
                    bytes_arg("input", input, input_len)?,
                    optional_str("from", from)?,
                    required_str("format", format)?,
                )
            };
            check_input("input", input)?;
            let format = DiagnosticFormat::parse(format).ok_or_else(|| {
                Failure::InvalidArg(format!(
                    "unknown lint format '{format}'. The formats are human, json and sarif."
                ))
            })?;
            Ok((Document { input, from }, format))
        },
        |(document, format)| lint(document, format),
    )
}

/// Releases the buffers of a result and sets each field of `*result` to 0
/// or null. A null `result` and a result with null buffers are a no-op, so
/// a second call on the same result does nothing.
///
/// # Safety
///
/// `result` is null or points to a valid result that came from a function
/// of this library, or to a result with null buffers. The caller does not
/// use the old buffers after the call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_result_free` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_result_free(result: *mut WeavonResult) {
    if result.is_null() {
        return;
    }
    // SAFETY: `result` is not null, and the caller guarantees that it points
    // to a valid result. The old value moves out, so no copy frees it again.
    let result = unsafe { ptr::replace(result, WeavonResult::empty()) };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // `success` allocates `len + 1` bytes, so `len + 1` does not overflow.
        if !result.data.is_null()
            && let Some(size) = result.len.checked_add(1)
        {
            let buffer = ptr::slice_from_raw_parts_mut(result.data, size);
            // SAFETY: `success` made `data` with `Box::into_raw` from a
            // `Box<[u8]>` of `len + 1` bytes, and the caller releases it one time.
            drop(unsafe { Box::from_raw(buffer) });
        }
        if !result.error.is_null() {
            // SAFETY: `failure` made `error` with `CString::into_raw`, and the
            // caller releases it one time.
            drop(unsafe { CString::from_raw(result.error) });
        }
    }));
}

/// Reads a pointer and length pair. A null pointer with length 0 is empty.
///
/// # Safety
///
/// A non-null `data` points to `len` readable bytes that do not change
/// during the call.
#[allow(
    unsafe_code,
    reason = "is an unsafe function over a raw pointer from the C caller"
)]
unsafe fn bytes_arg<'a>(name: &str, data: *const u8, len: usize) -> Result<&'a [u8], Failure> {
    if data.is_null() {
        return match len {
            0 => Ok(&[]),
            _ => Err(Failure::InvalidArg(format!(
                "{name} is NULL, but its length is {len}."
            ))),
        };
    }
    if isize::try_from(len).is_err() {
        return Err(Failure::InvalidArg(format!(
            "the length of {name} is too large."
        )));
    }
    // SAFETY: `data` is not null, the caller guarantees `len` readable bytes
    // that do not change, and `len` is at most `isize::MAX`.
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

/// Reads an optional C string argument.
///
/// # Safety
///
/// A non-null `text` points to a NUL-terminated string that does not
/// change during the call.
#[allow(
    unsafe_code,
    reason = "is an unsafe function over a raw pointer from the C caller"
)]
unsafe fn optional_str<'a>(name: &str, text: *const c_char) -> Result<Option<&'a str>, Failure> {
    if text.is_null() {
        return Ok(None);
    }
    // SAFETY: `text` is not null, and the caller guarantees a NUL-terminated
    // string that does not change during the call.
    let text = unsafe { CStr::from_ptr(text) };
    text.to_str()
        .map(Some)
        .map_err(|_| Failure::Utf8(format!("{name} is not valid UTF-8.")))
}

/// Reads a C string argument that must not be null.
///
/// # Safety
///
/// The contract of [`optional_str`].
#[allow(
    unsafe_code,
    reason = "is an unsafe function over a raw pointer from the C caller"
)]
unsafe fn required_str<'a>(name: &str, text: *const c_char) -> Result<&'a str, Failure> {
    // SAFETY: the caller keeps the contract of `optional_str`.
    unsafe { optional_str(name, text) }?
        .ok_or_else(|| Failure::InvalidArg(format!("{name} is NULL.")))
}

/// Clones an optional cancellation token pointer.
///
/// # Safety
///
/// A non-null `token` points to a live [`WeavonCancelToken`] returned by
/// [`weavon_cancel_token_new`] that remains valid for the duration of the call.
#[allow(
    unsafe_code,
    reason = "is an unsafe function over a raw pointer from the C caller"
)]
unsafe fn optional_cancel_token(token: *const WeavonCancelToken) -> Option<CancelToken> {
    if token.is_null() {
        return None;
    }
    // SAFETY: `token` is not null, and the caller guarantees it points to a
    // live `WeavonCancelToken`. Cloning increments the inner `Arc` refcount.
    Some(unsafe { &*token }.inner.clone())
}

/// Why a call failed.
#[derive(Debug)]
enum Failure {
    InvalidArg(String),
    Utf8(String),
    Convert(String),
    Cancelled(String),
    Timeout(String),
}

impl Failure {
    fn status(&self) -> i32 {
        match self {
            Failure::InvalidArg(_) => WEAVON_ERR_INVALID_ARG,
            Failure::Utf8(_) => WEAVON_ERR_UTF8,
            Failure::Convert(_) => WEAVON_ERR_CONVERT,
            Failure::Cancelled(_) => WEAVON_ERR_CANCELLED,
            Failure::Timeout(_) => WEAVON_ERR_TIMEOUT,
        }
    }

    fn message(&self) -> &str {
        match self {
            Failure::InvalidArg(message)
            | Failure::Utf8(message)
            | Failure::Convert(message)
            | Failure::Cancelled(message)
            | Failure::Timeout(message) => message,
        }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Utf8Decoding {
                source,
                offset,
                byte,
            } => Failure::Utf8(format_utf8_error(&source, offset, byte)),
            Error::Cancelled => Failure::Cancelled(error.to_string()),
            Error::Timeout => Failure::Timeout(error.to_string()),
            _ => Failure::Convert(error.to_string()),
        }
    }
}

fn format_utf8_error(source: &str, offset: u64, byte: u8) -> String {
    if source.is_empty() {
        format!(
            "UTF-8 decoding error at byte offset {offset} ({byte:02x}).\n\
             The input must be a UTF-8 encoded text."
        )
    } else {
        format!(
            "UTF-8 decoding error in {source} at byte offset {offset} ({byte:02x}).\n\
             The input must be a UTF-8 encoded text."
        )
    }
}

/// Rejects an input that is larger than the restricted input limit.
fn check_input(name: &str, input: &[u8]) -> Result<(), Failure> {
    let limit = Limits::restricted().max_input_size;
    if input.len() as u64 > limit {
        return Err(Failure::InvalidArg(format!(
            "{name} is larger than the limit of {limit} bytes."
        )));
    }
    Ok(())
}

/// Runs a call: `args` reads the arguments on the thread of the caller,
/// and `work` runs on a new thread with a stack of [`CALL_STACK_BYTES`].
/// Each panic becomes [`WEAVON_ERR_PANIC`].
fn guarded<A: Send>(
    args: impl FnOnce() -> Result<A, Failure>,
    work: impl FnOnce(A) -> Result<Vec<u8>, Failure> + Send,
) -> WeavonResult {
    let outcome = match catch_unwind(AssertUnwindSafe(args)) {
        Ok(Ok(args)) => on_call_stack(move || work(args)),
        Ok(Err(failure_value)) => Ok(Err(failure_value)),
        Err(payload) => Err(payload),
    };
    finish(outcome)
}

/// Runs `work` on a new scoped thread with a stack of [`CALL_STACK_BYTES`]
/// and catches each panic.
fn on_call_stack<T: Send>(
    work: impl FnOnce() -> Result<T, Failure> + Send,
) -> std::thread::Result<Result<T, Failure>> {
    std::thread::scope(|scope| {
        let spawned = std::thread::Builder::new()
            .stack_size(CALL_STACK_BYTES)
            .spawn_scoped(scope, move || catch_unwind(AssertUnwindSafe(work)));
        match spawned {
            Ok(handle) => handle.join().unwrap_or_else(Err),
            Err(error) => {
                let message = format!("Weavon could not start a thread: {error}");
                Err(Box::new(message) as Box<dyn Any + Send>)
            }
        }
    })
}

/// Makes the result of a call. An output larger than the restricted
/// output limit is a conversion error.
fn finish(outcome: std::thread::Result<Result<Vec<u8>, Failure>>) -> WeavonResult {
    let limit = Limits::restricted().max_output_size;
    match outcome {
        Ok(Ok(bytes)) if bytes.len() as u64 > limit => failure(
            WEAVON_ERR_CONVERT,
            &format!("the output is larger than the limit of {limit} bytes."),
        ),
        Ok(Ok(bytes)) => success(bytes),
        Ok(Err(failure_value)) => failure(failure_value.status(), failure_value.message()),
        Err(payload) => failure(WEAVON_ERR_PANIC, &panic_message(payload.as_ref())),
    }
}

fn success(mut bytes: Vec<u8>) -> WeavonResult {
    let len = bytes.len();
    bytes.push(0);
    WeavonResult {
        status: WEAVON_OK,
        data: Box::into_raw(bytes.into_boxed_slice()).cast::<u8>(),
        len,
        error: ptr::null_mut(),
    }
}

fn failure(status: i32, message: &str) -> WeavonResult {
    let message: Vec<u8> = message.bytes().filter(|byte| *byte != 0).collect();
    WeavonResult {
        status,
        data: ptr::null_mut(),
        len: 0,
        error: CString::new(message).unwrap_or_default().into_raw(),
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    let detail = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message");
    format!("Weavon stopped on an internal error: {detail}")
}

fn compat_mode(mode: i32) -> Result<CompatMode, Failure> {
    match mode {
        WEAVON_MODE_NATIVE => Ok(CompatMode::Native),
        WEAVON_MODE_COMPAT_PANDOC_3_14 => Ok(CompatMode::Pandoc3_14),
        _ => Err(Failure::InvalidArg(format!(
            "unknown mode {mode}. The modes are 0 (native) and 1 (Pandoc 3.14)."
        ))),
    }
}

/// Returns a context with no system access and the restricted server limits
/// (with `max_nesting_depth` raised to [`MAX_NESTING_DEPTH`]).
fn sandboxed_context(mode: CompatMode) -> Context {
    let mut context = Context::new(Box::new(PureHost::sandboxed()));
    context.limits = Limits::restricted();
    context.limits.max_nesting_depth = MAX_NESTING_DEPTH;
    context.set_compat_mode(mode);
    context
}

/// Returns the supported input format names for `mode` as newline-terminated
/// UTF-8 lines, derived dynamically from the authoritative format registry.
fn list_input_formats(mode: CompatMode) -> Vec<u8> {
    let mut names: Vec<&'static str> = FORMAT_EXTENSIONS
        .iter()
        .map(|entry| entry.format)
        .filter(|name| formats::reader_with_mode(name, mode).is_some())
        .collect();
    if mode.is_native() {
        names.extend(
            formats::native_reader_names()
                .iter()
                .copied()
                .filter(|name| formats::reader_with_mode(name, mode).is_some()),
        );
    }
    names.sort_unstable();
    names.dedup();
    format_lines(&names)
}

/// Returns the supported output format names for `mode` as newline-terminated
/// UTF-8 lines, derived dynamically from the authoritative format registry.
fn list_output_formats(mode: CompatMode) -> Vec<u8> {
    let mut names: Vec<&'static str> = FORMAT_EXTENSIONS
        .iter()
        .map(|entry| entry.format)
        .filter(|name| formats::writer_with_mode(name, mode).is_some())
        .collect();
    if mode.is_native() {
        names.extend(
            formats::native_writer_names()
                .iter()
                .copied()
                .filter(|name| formats::writer_with_mode(name, mode).is_some()),
        );
        // Native mode writes PDF 1.7 with the built-in engine in `convert_pdf`.
        names.push("pdf");
    }
    names.sort_unstable();
    names.dedup();
    format_lines(&names)
}

fn format_lines(names: &[&str]) -> Vec<u8> {
    let capacity = names.iter().map(|name| name.len() + 1).sum();
    let mut bytes = Vec::with_capacity(capacity);
    for name in names {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(b'\n');
    }
    bytes
}

/// The settings of [`convert`].
struct ConvertRequest<'a> {
    from: Option<&'a str>,
    to: &'a str,
    mode: CompatMode,
    main_content: bool,
    clean: bool,
    base_url: Option<&'a str>,
    deadline: Option<Instant>,
    cancel_token: Option<CancelToken>,
    standalone: bool,
    math_method: Option<&'a str>,
    table_of_contents: bool,
}

fn attach_control(context: &mut Context, request: &ConvertRequest<'_>) {
    context.set_cancel_token(request.cancel_token.clone());
    context.set_deadline(request.deadline);
}

fn check_control(context: &Context) -> Result<(), Failure> {
    if context.is_cancelled() {
        return Err(Failure::Cancelled(Error::Cancelled.to_string()));
    }
    if context
        .deadline()
        .is_some_and(|deadline| Instant::now() >= deadline)
    {
        if context.is_cancelled() {
            return Err(Failure::Cancelled(Error::Cancelled.to_string()));
        }
        return Err(Failure::Timeout(Error::Timeout.to_string()));
    }
    Ok(())
}

fn map_convert_error(error: Error, context: &Context) -> Failure {
    if matches!(error, Error::Cancelled) || context.is_cancelled() {
        return Failure::Cancelled(Error::Cancelled.to_string());
    }
    if matches!(error, Error::Timeout)
        || context
            .deadline()
            .is_some_and(|deadline| Instant::now() >= deadline)
    {
        return Failure::Timeout(Error::Timeout.to_string());
    }
    Failure::from(error)
}

fn parse_math_method(name: &str, mode: CompatMode) -> Result<HtmlMathMethod, Failure> {
    let url = |default: &str| HtmlMathMethod::default_url(name).unwrap_or(default).into();
    match name {
        "mathml" => Ok(HtmlMathMethod::MathMl),
        "plain" => Ok(HtmlMathMethod::PlainMath),
        "svg" if mode.is_native() => Ok(HtmlMathMethod::MathSvg),
        "svg" => Err(Failure::InvalidArg(
            "math_method 'svg' is only supported in native mode.".to_owned(),
        )),
        "mathjax" => Ok(HtmlMathMethod::MathJax(url(""))),
        "katex" => Ok(HtmlMathMethod::KaTex(url(""))),
        other => Err(Failure::InvalidArg(format!(
            "unknown math_method '{other}'. Expected mathml, plain, svg, mathjax, or katex."
        ))),
    }
}

fn convert(input: &[u8], request: &ConvertRequest<'_>) -> Result<Vec<u8>, Failure> {
    // PDF is a native output. In compat mode, `pdf` is an unknown writer.
    if request.mode.is_native()
        && formats::format_spec_with_mode(request.to, CompatMode::Native).name == "pdf"
    {
        return convert_pdf(input, request);
    }
    let mut context = sandboxed_context(request.mode);
    attach_control(&mut context, request);
    check_control(&context)?;
    let mut options = PipelineOptions::new(request.mode, request.to);
    options.from = request.from.map(str::to_owned);
    options.main_content = request.main_content;
    options.clean = request.clean;
    options.base_url = request.base_url.map(str::to_owned);
    options.writer_options.table_of_contents = request.table_of_contents;
    if let Some(math_name) = request.math_method {
        options.writer_options.html_math_method = parse_math_method(math_name, request.mode)?;
    }
    let mut rewrite_native_html_generator = false;
    if request.standalone {
        let to_spec = formats::format_spec_with_mode(request.to, request.mode);
        options.reader_options.standalone = true;
        let renders = formats::writer_with_mode(&to_spec.name, request.mode)
            .is_some_and(|writer| writer.renders_template());
        if renders {
            let template_fmt = match to_spec.name.as_str() {
                "html" => "html5",
                "epub" => "epub3",
                "docbook" => "docbook4",
                "jats" => "jats_archiving",
                other => other,
            };
            options.writer_options.template =
                compile_default_template(template_fmt, context.limits.max_nesting_depth)
                    .map_err(|error| map_convert_error(error, &context))?;
            if options
                .writer_options
                .variables
                .get("pandoc-version")
                .is_none()
            {
                options
                    .writer_options
                    .variables
                    .insert("pandoc-version", Val::text(PANDOC_VERSION));
            }
            rewrite_native_html_generator = request.mode.is_native()
                && matches!(to_spec.name.as_str(), "html" | "html5" | "html4");
        }
    }
    let PipelineResult {
        output, document, ..
    } = convert_bytes(input, None, &options, &mut context)
        .map_err(|error| map_convert_error(error, &context))?;
    drop_deep(document);
    check_control(&context)?;
    Ok(match output {
        Output::Binary(bytes) => bytes,
        Output::Text(text) => {
            let mut text = text.into_string();
            if rewrite_native_html_generator {
                let pandoc_meta =
                    format!("  <meta name=\"generator\" content=\"pandoc {PANDOC_VERSION}\" />\n");
                let weavon_meta =
                    format!("  <meta name=\"generator\" content=\"weavon {WEAVON_VERSION}\" />\n");
                text = text.replacen(&pandoc_meta, &weavon_meta, 1);
            }
            if !request.standalone && !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.into_bytes()
        }
    })
}

/// Reads the input in native mode and writes PDF with the embedded engine.
fn convert_pdf(input: &[u8], request: &ConvertRequest<'_>) -> Result<Vec<u8>, Failure> {
    let mut context = sandboxed_context(CompatMode::Native);
    attach_control(&mut context, request);
    check_control(&context)?;
    let document = Document {
        input,
        from: request.from,
    };
    let mut document = read(&document, request.main_content, false, &mut context)
        .map_err(|error| map_convert_error(error, &context))?
        .document;
    let pdf: Result<Vec<u8>, Failure> = (|| {
        check_control(&context)?;
        if request.clean {
            clean_ast_for_llm(&mut document, request.base_url);
        } else if let Some(base) = request.base_url {
            resolve_relative_urls(&mut document, base);
        }
        check_control(&context)?;
        let bytes = write_pdf(&document, request.table_of_contents, &mut context)
            .map_err(|error| map_convert_error(error, &context))?;
        Ok(bytes)
    })();
    drop_deep(document);
    let bytes = pdf?;
    check_control(&context)?;
    Ok(bytes)
}

/// Writes PDF 1.7 with the embedded engine. It runs no program.
fn write_pdf(
    doc: &Pandoc,
    table_of_contents: bool,
    context: &mut Context,
) -> Result<Vec<u8>, Error> {
    let mut options = WriterOptions::default();
    options.native_features = true;
    options.table_of_contents = table_of_contents;
    weavon_pdf::write_embedded_pdf_from_writer_options(doc, &options, context)
}

/// One input document and its format. `None` sniffs the bytes.
struct Document<'a> {
    input: &'a [u8],
    from: Option<&'a str>,
}

/// The source name of an input in messages and lint output.
const SOURCE_NAME: &str = "input";

/// Reads a document in native mode, as the subcommands of the program do.
fn read(
    document: &Document<'_>,
    main_content: bool,
    clean: bool,
    context: &mut Context,
) -> Result<ReadDocument, Error> {
    read_bytes(
        document.input,
        SOURCE_NAME,
        document.from,
        main_content,
        clean,
        context,
    )
}

fn diff(
    old: Document<'_>,
    new: Document<'_>,
    to: &str,
    author: Option<&str>,
) -> Result<Vec<u8>, Failure> {
    let (writer, extra) = match to {
        "criticmarkup" => (None, None),
        "html" | "html5" => (Some("html"), None),
        "markdown" | "md" => (Some("markdown"), Some(Extension::XCriticmarkup)),
        "docx" => (Some("docx"), None),
        "json" => (Some("json"), None),
        "pdf" => (Some("pdf"), None),
        _ => {
            return Err(Failure::InvalidArg(format!(
                "unknown diff format '{to}'. The formats are criticmarkup, html, markdown, docx, json and pdf."
            )));
        }
    };
    let mut context = sandboxed_context(CompatMode::Native);
    let old = read(&old, false, false, &mut context)?.document;
    let new = read(&new, false, false, &mut context)?.document;
    let options = DiffOptions {
        author: author.map(Into::into),
        ..DiffOptions::default()
    };
    let document = diff_documents(&old, &new, &options).document;
    drop_deep(old);
    drop_deep(new);
    // The embedded engine draws the `insertion` and `deletion` marks as
    // colored, underlined and struck-through text.
    let output = match writer {
        None => Ok(Output::Text(render_criticmarkup_diff(&document).into())),
        Some("pdf") => write_pdf(&document, false, &mut context)
            .map(Output::Binary)
            .map_err(Failure::from),
        Some(name) => {
            formats::write_native(&document, name, extra, &mut context).map_err(Failure::from)
        }
    };
    drop_deep(document);
    Ok(match output? {
        Output::Binary(bytes) => bytes,
        Output::Text(mut text) => {
            if !text.ends_with('\n') {
                text.push('\n');
            }
            text.into_string().into_bytes()
        }
    })
}

fn chunk(
    document: Document<'_>,
    options: &ChunkOptions,
    main_content: bool,
    clean: bool,
) -> Result<Vec<u8>, Failure> {
    let mut context = sandboxed_context(CompatMode::Native);
    let loaded = read(&document, main_content, clean, &mut context)?;
    let chunks = chunk_document(&loaded.document, options, &mut context);
    drop_deep(loaded.document);
    Ok(chunks_to_jsonl(&chunks?).into_bytes())
}

fn lint(document: Document<'_>, format: DiagnosticFormat) -> Result<Vec<u8>, Failure> {
    let mut context = sandboxed_context(CompatMode::Native);
    let loaded = read(&document, false, false, &mut context)?;
    // The sandbox has no files, so the check of linked files stays off.
    let options = LintOptions::default();
    let findings = lint_document(
        &loaded.document,
        loaded.text.as_deref(),
        &options,
        &mut context,
    );
    drop_deep(loaded.document);
    let sources = context.source_map();
    let text = match format {
        DiagnosticFormat::Human => render_human(&findings, sources, false),
        DiagnosticFormat::Json => render_json(&findings, sources),
        DiagnosticFormat::Sarif => render_sarif(&findings, sources, WEAVON_VERSION),
    };
    Ok(text.into_bytes())
}

#[cfg(test)]
mod tests {
    #![allow(
        unsafe_code,
        reason = "the tests call the unsafe C ABI functions and read and write raw memory"
    )]

    use super::*;

    #[test]
    fn a_panic_becomes_a_status_and_does_not_unwind() {
        let mut result = guarded(|| Ok(()), |()| panic!("boom"));
        assert_eq!(result.status, WEAVON_ERR_PANIC);
        assert!(result.data.is_null());
        // SAFETY: `failure` made the error from a `CString`.
        let message = unsafe { CStr::from_ptr(result.error) }.to_str().unwrap();
        assert_eq!(message, "Weavon stopped on an internal error: boom");
        // SAFETY: the result came from `guarded`.
        unsafe { weavon_result_free(&raw mut result) };
        // A panic in the reading of the arguments also becomes a status.
        let mut result = guarded(
            || -> Result<(), Failure> { panic!("args") },
            |()| Ok(Vec::new()),
        );
        assert_eq!(result.status, WEAVON_ERR_PANIC);
        // SAFETY: as above.
        unsafe { weavon_result_free(&raw mut result) };
    }

    #[test]
    fn an_output_above_the_limit_is_a_conversion_error() {
        let limit = Limits::restricted().max_output_size;
        let mut result = finish(Ok(Ok(vec![b'x'; limit as usize + 1])));
        assert_eq!(result.status, WEAVON_ERR_CONVERT);
        assert!(result.data.is_null());
        // SAFETY: the result came from `finish`.
        unsafe { weavon_result_free(&raw mut result) };
    }

    #[test]
    fn a_message_with_a_nul_byte_keeps_the_other_bytes() {
        let mut result = failure(WEAVON_ERR_CONVERT, "a\0b");
        assert_eq!(result.status, WEAVON_ERR_CONVERT);
        // SAFETY: as above.
        let message = unsafe { CStr::from_ptr(result.error) }.to_bytes().to_vec();
        assert_eq!(message, b"ab");
        // SAFETY: as above.
        unsafe { weavon_result_free(&raw mut result) };
    }

    #[test]
    fn control_checks_map_cancel_and_timeout_with_cancel_precedence() {
        let mut context = sandboxed_context(CompatMode::Native);
        assert!(check_control(&context).is_ok());

        context.set_deadline(Instant::now().checked_sub(Duration::from_secs(1)));
        let timeout_err = check_control(&context).unwrap_err();
        assert_eq!(timeout_err.status(), WEAVON_ERR_TIMEOUT);

        let mapped_deadline = map_convert_error(Error::Timeout, &context);
        assert_eq!(mapped_deadline.status(), WEAVON_ERR_TIMEOUT);

        let token = CancelToken::new();
        token.cancel();
        context.set_cancel_token(Some(token));
        let cancel_err = check_control(&context).unwrap_err();
        assert_eq!(cancel_err.status(), WEAVON_ERR_CANCELLED);

        let mapped_cancel = map_convert_error(Error::Timeout, &context);
        assert_eq!(mapped_cancel.status(), WEAVON_ERR_CANCELLED);
    }

    #[test]
    fn convert_ex_supports_standalone_math_method_and_pandoc_3_14_constant() {
        assert_eq!(WEAVON_MODE_COMPAT_PANDOC_3_14, 1);
        assert_eq!(
            WEAVON_MODE_COMPAT_PANDOC_3_13,
            WEAVON_MODE_COMPAT_PANDOC_3_14
        );
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<WeavonConvertOptions>(), 64);

        let src = b"# Hi\n\n$x^2$";
        let from = CString::new("markdown").unwrap();
        let to = CString::new("html").unwrap();
        let svg = CString::new("svg").unwrap();
        let plain = CString::new("plain").unwrap();
        let bad = CString::new("nope").unwrap();

        let mut opts = weavon_convert_options_default();
        assert_eq!(opts._reserved, [0; 6]);
        opts.standalone = 1;
        opts.math_method = svg.as_ptr();
        let mut res = unsafe {
            weavon_convert_ex(src.as_ptr(), src.len(), from.as_ptr(), to.as_ptr(), &opts)
        };
        assert_eq!(res.status, WEAVON_OK);
        let html = unsafe {
            let s = std::str::from_utf8(std::slice::from_raw_parts(res.data, res.len))
                .unwrap()
                .to_owned();
            weavon_result_free(&raw mut res);
            s
        };
        assert!(html.contains("<!DOCTYPE html>"), "{html}");
        assert!(
            html.contains(&format!(
                "<meta name=\"generator\" content=\"weavon {WEAVON_VERSION}\" />"
            )),
            "{html}"
        );
        assert!(html.contains("<svg"), "{html}");

        // Compat mode with <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> constant + plain math + standalone.
        let mut compat_opts = weavon_convert_options_default();
        compat_opts.mode = WEAVON_MODE_COMPAT_PANDOC_3_14;
        compat_opts.standalone = 1;
        compat_opts.math_method = plain.as_ptr();
        let mut res2 = unsafe {
            weavon_convert_ex(
                src.as_ptr(),
                src.len(),
                from.as_ptr(),
                to.as_ptr(),
                &compat_opts,
            )
        };
        assert_eq!(res2.status, WEAVON_OK);
        let compat_html = unsafe {
            let s = std::str::from_utf8(std::slice::from_raw_parts(res2.data, res2.len))
                .unwrap()
                .to_owned();
            weavon_result_free(&raw mut res2);
            s
        };
        assert!(compat_html.contains("<!DOCTYPE html>"), "{compat_html}");
        assert!(
            compat_html.contains(&format!(
                "<meta name=\"generator\" content=\"pandoc {PANDOC_VERSION}\" />"
            )),
            "{compat_html}"
        );
        assert!(
            compat_html.contains("<span class=\"math inline\">"),
            "{compat_html}"
        );

        // Unknown math method returns WEAVON_ERR_INVALID_ARG.
        let mut bad_opts = weavon_convert_options_default();
        bad_opts.math_method = bad.as_ptr();
        let mut res3 = unsafe {
            weavon_convert_ex(
                src.as_ptr(),
                src.len(),
                from.as_ptr(),
                to.as_ptr(),
                &bad_opts,
            )
        };
        assert_eq!(res3.status, WEAVON_ERR_INVALID_ARG);
        unsafe { weavon_result_free(&raw mut res3) };

        // Overflowing timeout_ms returns WEAVON_ERR_INVALID_ARG instead of no deadline.
        let mut huge_timeout = weavon_convert_options_default();
        huge_timeout.timeout_ms = u64::MAX;
        let mut res4 = unsafe {
            weavon_convert_ex(
                src.as_ptr(),
                src.len(),
                from.as_ptr(),
                to.as_ptr(),
                &huge_timeout,
            )
        };
        assert_eq!(res4.status, WEAVON_ERR_INVALID_ARG);
        unsafe { weavon_result_free(&raw mut res4) };

        // Short struct_size is rejected before dereferencing the full struct.
        let short_size: usize = std::mem::size_of::<usize>();
        let mut res5 = unsafe {
            weavon_convert_ex(
                src.as_ptr(),
                src.len(),
                from.as_ptr(),
                to.as_ptr(),
                (&raw const short_size).cast::<WeavonConvertOptions>(),
            )
        };
        assert_eq!(res5.status, WEAVON_ERR_INVALID_ARG);
        unsafe { weavon_result_free(&raw mut res5) };

        // Non-standalone text fragments end with a trailing newline like CLI/WASM/PyO3.
        let frag = b"*hi*";
        let mut res6 = unsafe {
            weavon_convert_ex(
                frag.as_ptr(),
                frag.len(),
                from.as_ptr(),
                to.as_ptr(),
                ptr::null(),
            )
        };
        assert_eq!(res6.status, WEAVON_OK);
        let frag_html = unsafe {
            let s = std::str::from_utf8(std::slice::from_raw_parts(res6.data, res6.len))
                .unwrap()
                .to_owned();
            weavon_result_free(&raw mut res6);
            s
        };
        assert_eq!(frag_html, "<p><em>hi</em></p>\n");

        // Table of contents emits a TOC nav block in standalone HTML.
        let toc_src = b"# One\n\n## Two\n\nBody.\n";
        let mut toc_opts = weavon_convert_options_default();
        toc_opts.standalone = 1;
        toc_opts.table_of_contents = 1;
        let mut res_toc = unsafe {
            weavon_convert_ex(
                toc_src.as_ptr(),
                toc_src.len(),
                from.as_ptr(),
                to.as_ptr(),
                &toc_opts,
            )
        };
        assert_eq!(res_toc.status, WEAVON_OK);
        let toc_html = unsafe {
            let s = std::str::from_utf8(std::slice::from_raw_parts(res_toc.data, res_toc.len))
                .unwrap()
                .to_owned();
            weavon_result_free(&raw mut res_toc);
            s
        };
        assert!(toc_html.contains("id=\"TOC\""), "{toc_html}");
    }

    #[test]
    fn convert_ex_struct_size_forward_and_backward_compatibility() {
        #[repr(C)]
        struct PrefixOptions {
            struct_size: usize,
            mode: i32,
            main_content: i32,
            clean: i32,
            base_url: *const c_char,
            timeout_ms: u64,
            cancel_token: *const WeavonCancelToken,
            standalone: u8,
            table_of_contents: u8,
        }

        #[repr(C)]
        struct FutureOptions {
            base: WeavonConvertOptions,
            extra_flag: u8,
            // Deliberately leaves trailing alignment padding in C/Rust layout.
            extra_ptr: usize,
        }

        let src = b"# Hi\n";
        let from = CString::new("markdown").unwrap();
        let to = CString::new("html").unwrap();

        // struct_size == 0 works for zero-initialized callers.
        let mut zero_sized = weavon_convert_options_default();
        zero_sized.struct_size = 0;
        zero_sized.standalone = 1;
        let mut res = unsafe {
            weavon_convert_ex(
                src.as_ptr(),
                src.len(),
                from.as_ptr(),
                to.as_ptr(),
                &zero_sized,
            )
        };
        assert_eq!(res.status, WEAVON_OK);
        unsafe {
            weavon_result_free(&raw mut res);
        }

        // Partial struct smaller than size_of::<WeavonConvertOptions>() is rejected.
        let prefix = PrefixOptions {
            struct_size: std::mem::size_of::<PrefixOptions>(),
            mode: WEAVON_MODE_COMPAT_PANDOC_3_14,
            main_content: 0,
            clean: 0,
            base_url: ptr::null(),
            timeout_ms: 0,
            cancel_token: ptr::null(),
            standalone: 1,
            table_of_contents: 0,
        };
        let mut res_prefix = unsafe {
            weavon_convert_ex(
                src.as_ptr(),
                src.len(),
                from.as_ptr(),
                to.as_ptr(),
                (&raw const prefix).cast::<WeavonConvertOptions>(),
            )
        };
        assert_eq!(res_prefix.status, WEAVON_ERR_INVALID_ARG);
        unsafe {
            weavon_result_free(&raw mut res_prefix);
        }

        // Larger forward-compatible struct with uninitialized trailing extension
        // and padding bytes succeeds because we never read past size_of::<WeavonConvertOptions>().
        let mut future_uninit = std::mem::MaybeUninit::<FutureOptions>::uninit();
        let base_ptr = future_uninit.as_mut_ptr().cast::<WeavonConvertOptions>();
        let mut base_opts = weavon_convert_options_default();
        base_opts.struct_size = std::mem::size_of::<FutureOptions>();
        base_opts.standalone = 1;
        unsafe {
            ptr::write(base_ptr, base_opts);
            let mut res_future_ok = weavon_convert_ex(
                src.as_ptr(),
                src.len(),
                from.as_ptr(),
                to.as_ptr(),
                future_uninit.as_ptr().cast::<WeavonConvertOptions>(),
            );
            assert_eq!(res_future_ok.status, WEAVON_OK);
            weavon_result_free(&raw mut res_future_ok);
        }

        // Unaligned options buffer works cleanly via ptr::read_unaligned.
        let full = std::mem::size_of::<WeavonConvertOptions>();
        let mut unaligned_buf = vec![0u8; full + 1];
        let mut aligned_opts = weavon_convert_options_default();
        aligned_opts.standalone = 1;
        unsafe {
            ptr::copy_nonoverlapping(
                (&raw const aligned_opts).cast::<u8>(),
                unaligned_buf.as_mut_ptr().add(1),
                full,
            );
            let mut res_unaligned = weavon_convert_ex(
                src.as_ptr(),
                src.len(),
                from.as_ptr(),
                to.as_ptr(),
                unaligned_buf.as_ptr().add(1).cast::<WeavonConvertOptions>(),
            );
            assert_eq!(res_unaligned.status, WEAVON_OK);
            weavon_result_free(&raw mut res_unaligned);
        }

        // Partial, truncated, misaligned, and oversized struct_size values are rejected.
        for bad_size in [
            1,
            std::mem::size_of::<usize>(),
            16,
            24,
            full - 1,
            full + 1,
            MAX_OPTIONS_STRUCT_SIZE + std::mem::align_of::<WeavonConvertOptions>(),
            usize::MAX,
        ] {
            let mut bad = weavon_convert_options_default();
            bad.struct_size = bad_size;
            let mut r = unsafe {
                weavon_convert_ex(src.as_ptr(), src.len(), from.as_ptr(), to.as_ptr(), &bad)
            };
            assert_eq!(r.status, WEAVON_ERR_INVALID_ARG, "bad_size={bad_size}");
            unsafe {
                weavon_result_free(&raw mut r);
            }
        }
    }
}
