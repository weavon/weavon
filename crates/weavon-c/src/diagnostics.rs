use std::ffi::{CString, c_char, c_void};
use std::mem::size_of;
use std::panic::AssertUnwindSafe;
use std::ptr;

use weavon_core::{Context, Diagnostic, ProgressEvent, Severity, SourceMap, SourceRange};

use crate::call::c_text;
use crate::catch_unwind;

/// The conversion cannot give a correct result.
pub const WEAVON_SEVERITY_ERROR: i32 = 1;
/// The result is possibly not what the author wants.
pub const WEAVON_SEVERITY_WARNING: i32 = 2;
/// A fact about the conversion.
pub const WEAVON_SEVERITY_INFO: i32 = 3;
/// A possible improvement.
pub const WEAVON_SEVERITY_HINT: i32 = 4;

/// The start of one stage of a conversion.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct WeavonProgressEvent {
    /// The size of this struct in the library.
    pub struct_size: usize,
    /// The number of earlier events of the call.
    pub sequence: u64,
    /// The name of the stage, for example `"read"` or `"write"`.
    pub stage: *const c_char,
    /// More detail, or null.
    pub message: *const c_char,
}

/// Receives each [`WeavonProgressEvent`] of a call, with the `user_data` of
/// that call.
pub type WeavonProgressCallback =
    Option<unsafe extern "C" fn(event: *const WeavonProgressEvent, user_data: *mut c_void)>;

/// A place in a text. The layout of this struct is final.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct WeavonSpan {
    /// The name of the text that holds the place. It is empty for the input
    /// buffer, or `input` for the input buffer of a conversion to PDF. With a
    /// different name, the numbers do not count in the input. It is null when
    /// the place is not known, and each number is 0 in that case.
    pub file: *const c_char,
    /// The text to show at a secondary place, or null.
    pub label: *const c_char,
    /// The byte offset of the first byte in the UTF-8 text that the reader got.
    pub start_byte: u32,
    /// The byte offset after the last byte.
    pub end_byte: u32,
    /// The line of the first character, from 1.
    pub start_line: u32,
    /// The column of the first character, from 1.
    pub start_column: u32,
    /// The line of the position after the last character.
    pub end_line: u32,
    /// The column of the position after the last character.
    pub end_column: u32,
}

/// One message about the input or the conversion.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct WeavonDiagnostic {
    /// The size of this struct in the library.
    pub struct_size: usize,
    /// One of the `WEAVON_SEVERITY_` codes.
    pub severity: i32,
    /// The stable code, for example `"W_CROSSREF_UNRESOLVED"`.
    pub code: *const c_char,
    /// The message.
    pub message: *const c_char,
    /// The place that caused the message, or null.
    pub span: *const WeavonSpan,
    /// The related places, or null when `secondary_len` is 0.
    pub secondary: *const WeavonSpan,
    /// The number of related places.
    pub secondary_len: usize,
    /// How to correct the problem, or null.
    pub help: *const c_char,
    /// The replacement text that corrects the problem, or null.
    pub suggestion: *const c_char,
}

/// The diagnostics of one call. The list does not change after the call.
/// Release it with [`weavon_diagnostics_free`].
#[derive(Debug, Default)]
pub struct WeavonDiagnostics {
    // The pointers in `items` and `spans` point into heap buffers that `texts`
    // and `spans` own. A push or a move of the list does not move a buffer.
    items: Vec<WeavonDiagnostic>,
    texts: Vec<CString>,
    spans: Vec<Box<[WeavonSpan]>>,
}

impl WeavonDiagnostics {
    fn new(report: &Report) -> Self {
        let mut list = WeavonDiagnostics::default();
        for diagnostic in &report.diagnostics {
            let primary = diagnostic
                .primary
                .and_then(|span| report.sources.lookup_range(span))
                .map(|range| list.span(Some(range), None));
            let secondary: Vec<WeavonSpan> = diagnostic
                .secondary
                .iter()
                .map(|place| {
                    let range = report.sources.lookup_range(place.span);
                    list.span(range, Some(&place.label))
                })
                .collect();
            let item = WeavonDiagnostic {
                struct_size: size_of::<WeavonDiagnostic>(),
                severity: severity_code(diagnostic.severity),
                code: list.text(&diagnostic.code),
                message: list.text(&diagnostic.message),
                span: list.keep_spans(primary.into_iter().collect()),
                secondary_len: secondary.len(),
                secondary: list.keep_spans(secondary),
                help: list.optional_text(diagnostic.help.as_deref()),
                suggestion: list.optional_text(diagnostic.suggestion.as_deref()),
            };
            list.items.push(item);
        }
        list
    }

    fn text(&mut self, text: &str) -> *const c_char {
        self.texts.push(c_text(text));
        self.texts.last().map_or(ptr::null(), |text| text.as_ptr())
    }

    fn optional_text(&mut self, text: Option<&str>) -> *const c_char {
        text.map_or(ptr::null(), |text| self.text(text))
    }

    fn keep_spans(&mut self, spans: Vec<WeavonSpan>) -> *const WeavonSpan {
        if spans.is_empty() {
            return ptr::null();
        }
        self.spans.push(spans.into_boxed_slice());
        self.spans
            .last()
            .map_or(ptr::null(), |spans| spans.as_ptr())
    }

    fn span(&mut self, range: Option<SourceRange>, label: Option<&str>) -> WeavonSpan {
        let label = self.optional_text(label);
        let Some(range) = range else {
            return WeavonSpan { label, ..NO_PLACE };
        };
        WeavonSpan {
            file: self.text(&range.file_name),
            label,
            start_byte: range.byte_span.start,
            end_byte: range.byte_span.end,
            start_line: range.start.line,
            start_column: range.start.col,
            end_line: range.end.line,
            end_column: range.end.col,
        }
    }
}

const NO_PLACE: WeavonSpan = WeavonSpan {
    file: ptr::null(),
    label: ptr::null(),
    start_byte: 0,
    end_byte: 0,
    start_line: 0,
    start_column: 0,
    end_line: 0,
    end_column: 0,
};

fn severity_code(severity: Severity) -> i32 {
    match severity {
        Severity::Error => WEAVON_SEVERITY_ERROR,
        Severity::Warning => WEAVON_SEVERITY_WARNING,
        Severity::Info => WEAVON_SEVERITY_INFO,
        Severity::Hint => WEAVON_SEVERITY_HINT,
    }
}

/// The diagnostics of a finished conversion and the files that they name.
#[derive(Debug)]
pub(super) struct Report {
    diagnostics: Vec<Diagnostic>,
    sources: SourceMap,
}

impl Report {
    pub(super) fn take(context: &mut Context) -> Self {
        Report {
            diagnostics: context.diagnostics().to_vec(),
            sources: std::mem::take(context.source_map_mut()),
        }
    }

    /// Returns a list that the caller releases with [`weavon_diagnostics_free`].
    /// Null means an internal error.
    pub(super) fn into_raw(self) -> *mut WeavonDiagnostics {
        catch_unwind(AssertUnwindSafe(|| {
            Box::into_raw(Box::new(WeavonDiagnostics::new(&self)))
        }))
        .unwrap_or(ptr::null_mut())
    }
}

/// Returns the function that sends each event of one call to `callback`.
///
/// # Safety
///
/// `callback` is safe to call with a valid event and `user_data`, on the
/// thread that calls the returned function.
#[allow(
    unsafe_code,
    reason = "is an unsafe function over a function pointer from the C caller"
)]
pub(super) unsafe fn progress_calls(
    callback: WeavonProgressCallback,
    user_data: *mut c_void,
) -> Option<impl FnMut(&ProgressEvent)> {
    let callback = callback?;
    let mut sequence = 0;
    Some(move |event: &ProgressEvent| {
        let stage = c_text(event.stage.as_str());
        let message = event.message.as_deref().map(c_text);
        let event = WeavonProgressEvent {
            struct_size: size_of::<WeavonProgressEvent>(),
            sequence,
            stage: stage.as_ptr(),
            message: message.as_ref().map_or(ptr::null(), |text| text.as_ptr()),
        };
        sequence += 1;
        // SAFETY: the caller of `progress_calls` guarantees that `callback`
        // accepts `user_data` on this thread. `event`, `stage` and `message`
        // live until the callback returns.
        unsafe { callback(&raw const event, user_data) };
    })
}

/// Returns the number of diagnostics in `diagnostics`. A null list has none.
///
/// # Safety
///
/// `diagnostics` is null or a list from `weavon_convert_with_diagnostics`
/// that is not released.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_diagnostics_count` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_diagnostics_count(diagnostics: *const WeavonDiagnostics) -> usize {
    // SAFETY: the caller guarantees a null pointer or a live list, and no
    // function changes a list.
    unsafe { diagnostics.as_ref() }.map_or(0, |list| list.items.len())
}

/// Returns the diagnostic at `index`, in emit order. The pointer and the
/// pointers in the struct are valid until the release of the list. The
/// function returns null for a null list and for an index past the end.
///
/// # Safety
///
/// `diagnostics` is null or a list from `weavon_convert_with_diagnostics`
/// that is not released.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_diagnostics_get` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_diagnostics_get(
    diagnostics: *const WeavonDiagnostics,
    index: usize,
) -> *const WeavonDiagnostic {
    // SAFETY: the caller guarantees a null pointer or a live list, and no
    // function changes a list.
    unsafe { diagnostics.as_ref() }
        .and_then(|list| list.items.get(index))
        .map_or(ptr::null(), ptr::from_ref)
}

/// Releases a list and each pointer that came from it. A null list is a no-op.
///
/// # Safety
///
/// `diagnostics` is null or a list from `weavon_convert_with_diagnostics`
/// that is not released and that no other thread reads. The caller does not
/// use the list after the call.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C ABI symbol that takes raw pointers from the C caller"
)]
// SAFETY: the symbol name is unique in this library, and the signature
// matches `weavon_diagnostics_free` in `weavon.h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weavon_diagnostics_free(diagnostics: *mut WeavonDiagnostics) {
    if diagnostics.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `Report::into_raw` made the list with `Box::into_raw`, and
        // the caller releases it one time with no other users.
        drop(unsafe { Box::from_raw(diagnostics) });
    }));
}
