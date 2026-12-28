//! Each entry point of the C ABI gives a status for a bad argument. No call
//! reads past a buffer, and no call stops on an internal error.

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    reason = "the tests call the unsafe C ABI, and a failed step stops the test with a panic"
)]

use std::ffi::{CStr, c_char};
use std::ptr;

use weavon_c::{
    WEAVON_ERR_INVALID_ARG, WEAVON_ERR_PANIC, WEAVON_ERR_UTF8, WEAVON_MODE_NATIVE, WEAVON_OK,
    WeavonResult, weavon_check, weavon_chunk, weavon_chunk_ex, weavon_convert, weavon_convert_ex,
    weavon_convert_options_default, weavon_convert_with_options, weavon_convert_with_reference_doc,
    weavon_diff, weavon_diff_ex, weavon_document_options_default, weavon_extract, weavon_inspect,
    weavon_lint, weavon_list_input_formats, weavon_list_output_formats, weavon_result_free,
};

const DOC: &[u8] = b"# Title\n\nOne *two* three.\n";
const NOT_UTF8: &CStr = c"\xFF\xFE";

fn take(mut result: WeavonResult) -> (i32, String) {
    assert_eq!(result.status == WEAVON_OK, result.error.is_null());
    assert_eq!(result.status == WEAVON_OK, !result.data.is_null());
    let message = if result.error.is_null() {
        String::new()
    } else {
        // SAFETY: an error is a NUL-terminated string until the release.
        unsafe { CStr::from_ptr(result.error) }
            .to_str()
            .unwrap()
            .to_owned()
    };
    let status = result.status;
    // SAFETY: the result came from this library, and the first call clears it.
    unsafe {
        weavon_result_free(&raw mut result);
        weavon_result_free(&raw mut result);
    }
    assert!(result.data.is_null() && result.len == 0 && result.error.is_null());
    (status, message)
}

/// Gives `(data, len)` to each buffer argument of each entry point.
fn with_each_buffer(data: *const u8, len: usize) -> Vec<(&'static str, (i32, String))> {
    let (md, html) = (c"markdown".as_ptr(), c"html".as_ptr());
    let (doc, doc_len) = (DOC.as_ptr(), DOC.len());
    let options = ptr::null();
    let document = ptr::null();
    let docx = c"docx".as_ptr();
    // SAFETY: `data` is null or points to one byte. `len` is 0, or the call
    // rejects it before it reads that buffer. The other pointers are live.
    let results = unsafe {
        [
            (
                "convert",
                weavon_convert(data, len, md, html, WEAVON_MODE_NATIVE),
            ),
            (
                "convert_with_options",
                weavon_convert_with_options(data, len, md, html, 0, 0, 0, ptr::null()),
            ),
            (
                "convert_ex",
                weavon_convert_ex(data, len, md, html, options),
            ),
            (
                "reference_doc",
                weavon_convert_with_reference_doc(doc, doc_len, md, docx, options, data, len),
            ),
            (
                "diff old",
                weavon_diff(data, len, md, doc, doc_len, md, html, ptr::null()),
            ),
            (
                "diff new",
                weavon_diff(doc, doc_len, md, data, len, md, html, ptr::null()),
            ),
            (
                "diff_ex old",
                weavon_diff_ex(
                    data,
                    len,
                    md,
                    doc,
                    doc_len,
                    md,
                    html,
                    ptr::null(),
                    0,
                    ptr::null(),
                ),
            ),
            (
                "diff_ex new",
                weavon_diff_ex(
                    doc,
                    doc_len,
                    md,
                    data,
                    len,
                    md,
                    html,
                    ptr::null(),
                    0,
                    ptr::null(),
                ),
            ),
            ("chunk", weavon_chunk(data, len, md, 100, 0, 0, 0)),
            ("chunk_ex", weavon_chunk_ex(data, len, 100, 0, document)),
            ("lint", weavon_lint(data, len, md, c"json".as_ptr())),
            ("inspect", weavon_inspect(data, len, document)),
            (
                "extract",
                weavon_extract(data, len, ptr::null(), 100, 0, document),
            ),
            ("check", weavon_check(data, len, document)),
        ]
    };
    results.map(|(name, result)| (name, take(result))).into()
}

#[test]
fn a_length_that_no_buffer_can_have_is_an_invalid_argument() {
    let byte = b'a';
    let limit = usize::try_from(weavon_core::Limits::restricted().max_input_size).unwrap();
    for len in [limit + 1, isize::MAX as usize, usize::MAX] {
        for (name, (status, message)) in with_each_buffer(&raw const byte, len) {
            assert_eq!(status, WEAVON_ERR_INVALID_ARG, "{name} {len}: {message}");
            assert!(message.contains("limit"), "{name} {len}: {message}");
        }
    }
}

#[test]
fn a_null_buffer_with_a_length_is_an_invalid_argument() {
    for len in [1, usize::MAX] {
        for (name, (status, message)) in with_each_buffer(ptr::null(), len) {
            assert_eq!(status, WEAVON_ERR_INVALID_ARG, "{name} {len}: {message}");
            assert!(message.contains("is NULL"), "{name} {len}: {message}");
        }
    }
}

#[test]
fn an_empty_buffer_stops_no_call_on_an_internal_error() {
    let byte = b'a';
    for data in [ptr::null(), &raw const byte] {
        for (name, (status, message)) in with_each_buffer(data, 0) {
            assert_ne!(status, WEAVON_ERR_PANIC, "{name}: {message}");
        }
    }
}

/// Gives `text` to each text argument of each entry point.
fn with_each_text(text: *const c_char) -> Vec<(&'static str, (i32, String))> {
    let (md, html) = (c"markdown".as_ptr(), c"html".as_ptr());
    let (doc, len) = (DOC.as_ptr(), DOC.len());
    let mut base_url = weavon_convert_options_default();
    base_url.base_url = text;
    let mut math_method = weavon_convert_options_default();
    math_method.math_method = text;
    let mut from = weavon_document_options_default();
    from.from = text;
    let mut source = weavon_document_options_default();
    source.source = text;
    // SAFETY: each pointer is live for the call, and `text` is null or
    // NUL-terminated.
    let results = unsafe {
        [
            ("from", weavon_convert(doc, len, text, html, 0)),
            ("to", weavon_convert(doc, len, md, text, 0)),
            ("base_url", weavon_convert_ex(doc, len, md, html, &base_url)),
            (
                "math_method",
                weavon_convert_ex(doc, len, md, html, &math_method),
            ),
            (
                "old_from",
                weavon_diff(doc, len, text, doc, len, md, html, ptr::null()),
            ),
            (
                "new_from",
                weavon_diff(doc, len, md, doc, len, text, html, ptr::null()),
            ),
            (
                "to",
                weavon_diff(doc, len, md, doc, len, md, text, ptr::null()),
            ),
            (
                "author",
                weavon_diff(doc, len, md, doc, len, md, html, text),
            ),
            (
                "old_from",
                weavon_diff_ex(
                    doc,
                    len,
                    text,
                    doc,
                    len,
                    md,
                    html,
                    ptr::null(),
                    0,
                    ptr::null(),
                ),
            ),
            (
                "new_from",
                weavon_diff_ex(
                    doc,
                    len,
                    md,
                    doc,
                    len,
                    text,
                    html,
                    ptr::null(),
                    0,
                    ptr::null(),
                ),
            ),
            (
                "to",
                weavon_diff_ex(
                    doc,
                    len,
                    md,
                    doc,
                    len,
                    md,
                    text,
                    ptr::null(),
                    0,
                    ptr::null(),
                ),
            ),
            (
                "author",
                weavon_diff_ex(doc, len, md, doc, len, md, html, text, 0, ptr::null()),
            ),
            ("from", weavon_chunk(doc, len, text, 100, 0, 0, 0)),
            ("from", weavon_lint(doc, len, text, c"json".as_ptr())),
            ("format", weavon_lint(doc, len, md, text)),
            ("from", weavon_inspect(doc, len, &from)),
            ("source", weavon_inspect(doc, len, &source)),
            (
                "address",
                weavon_extract(doc, len, text, 100, 0, ptr::null()),
            ),
            ("from", weavon_check(doc, len, &from)),
            ("source", weavon_chunk_ex(doc, len, 100, 0, &source)),
        ]
    };
    results.map(|(name, result)| (name, take(result))).into()
}

#[test]
fn a_text_that_is_not_utf8_is_a_utf8_error_that_names_the_argument() {
    for (name, (status, message)) in with_each_text(NOT_UTF8.as_ptr()) {
        assert_eq!(status, WEAVON_ERR_UTF8, "{name}: {message}");
        assert_eq!(message, format!("{name} is not valid UTF-8."));
    }
}

#[test]
fn a_null_text_is_an_error_only_for_a_required_argument() {
    for (name, (status, message)) in with_each_text(ptr::null()) {
        if matches!(name, "to" | "format") {
            assert_eq!(status, WEAVON_ERR_INVALID_ARG, "{name}: {message}");
            assert_eq!(message, format!("{name} is NULL."));
        } else {
            assert_eq!(status, WEAVON_OK, "{name}: {message}");
        }
    }
}

#[test]
fn an_empty_text_stops_no_call_on_an_internal_error() {
    for (name, (status, message)) in with_each_text(c"".as_ptr()) {
        assert_ne!(status, WEAVON_ERR_PANIC, "{name}: {message}");
    }
}

#[test]
fn extreme_numbers_stop_no_call_on_an_internal_error() {
    let (md, html) = (c"markdown".as_ptr(), c"html".as_ptr());
    let (doc, len) = (DOC.as_ptr(), DOC.len());
    for size in [0, 1, usize::MAX - 1, usize::MAX] {
        for other in [0, 1, usize::MAX] {
            // SAFETY: the pointers are live, and null options are the defaults.
            let results = unsafe {
                [
                    weavon_chunk(doc, len, md, size, other, i32::MIN, i32::MAX),
                    weavon_chunk_ex(doc, len, size, other, ptr::null()),
                    weavon_extract(doc, len, ptr::null(), size, i32::MIN, ptr::null()),
                ]
            };
            for (status, message) in results.map(take) {
                assert_ne!(status, WEAVON_ERR_PANIC, "{size} {other}: {message}");
            }
        }
    }
    for mode in [i32::MIN, -1, 2, i32::MAX] {
        // SAFETY: the pointers are live.
        let converted = unsafe { weavon_convert(doc, len, md, html, mode) };
        for result in [
            converted,
            weavon_list_input_formats(mode),
            weavon_list_output_formats(mode),
        ] {
            assert_eq!(take(result).0, WEAVON_ERR_INVALID_ARG, "{mode}");
        }
    }
}
