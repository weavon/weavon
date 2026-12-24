#![forbid(unsafe_code)]

use std::any::Any;
use std::ffi::CString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use weavon_core::{
    CompatMode, Context, ConversionLimits, Error, Limits, ProgressEvent, ProgressSink, PureHost,
};

use crate::{
    CALL_STACK_BYTES, MAX_NESTING_DEPTH, WEAVON_ERR_CANCELLED, WEAVON_ERR_CONVERT,
    WEAVON_ERR_INVALID_ARG, WEAVON_ERR_PANIC, WEAVON_ERR_TIMEOUT, WEAVON_ERR_UTF8,
    WEAVON_MODE_COMPAT_PANDOC_3_14, WEAVON_MODE_NATIVE, WEAVON_OK, WeavonResult,
};

/// Why a call failed.
#[derive(Debug)]
pub(super) enum Failure {
    InvalidArg(String),
    Utf8(String),
    Convert(String),
    Cancelled(String),
    Timeout(String),
}

impl Failure {
    pub(super) fn status(&self) -> i32 {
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

/// Runs a call: `args` reads the arguments on the thread of the caller,
/// and `work` runs on a new thread with a stack of [`CALL_STACK_BYTES`].
/// Each panic becomes [`WEAVON_ERR_PANIC`].
pub(super) fn guarded<A: Send>(
    args: impl FnOnce() -> Result<A, Failure>,
    work: impl FnOnce(A) -> Result<Vec<u8>, Failure> + Send,
) -> WeavonResult {
    guarded_with_progress(args, None::<fn(&ProgressEvent)>, |args, _| work(args))
}

/// Runs a call as [`guarded`] does. `on_progress` gets each event of the
/// sink that `work` receives. It runs on the thread of the caller, and the
/// work waits until it returns.
pub(super) fn guarded_with_progress<A: Send>(
    args: impl FnOnce() -> Result<A, Failure>,
    on_progress: Option<impl FnMut(&ProgressEvent)>,
    work: impl FnOnce(A, Option<Arc<dyn ProgressSink>>) -> Result<Vec<u8>, Failure> + Send,
) -> WeavonResult {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let args = match args() {
            Ok(args) => args,
            Err(failure_value) => return Ok(Err(failure_value)),
        };
        let (steps, received) = channel();
        let sink = on_progress.is_some().then(|| progress_sink(steps));
        // The work owns the only sender, so the loop ends with the work.
        let deliver = move || {
            if let Some(mut on_progress) = on_progress {
                for step in received {
                    let Step { event, resume } = step;
                    on_progress(&event);
                    drop(resume);
                }
            }
        };
        on_call_stack(move || work(args, sink), deliver)
    }));
    finish(outcome.unwrap_or_else(Err))
}

/// One progress event on its way to the thread of the caller. The work goes
/// on when `resume` is dropped.
struct Step {
    event: ProgressEvent,
    resume: Sender<()>,
}

fn progress_sink(steps: Sender<Step>) -> Arc<dyn ProgressSink> {
    Arc::new(move |event: &ProgressEvent| {
        let (resume, resumed) = channel();
        let event = event.clone();
        if steps.send(Step { event, resume }).is_ok() {
            let _ = resumed.recv();
        }
    })
}

/// Runs `work` on a new scoped thread with a stack of [`CALL_STACK_BYTES`]
/// and catches each panic. `meanwhile` runs on the thread of the caller.
fn on_call_stack<T: Send>(
    work: impl FnOnce() -> Result<T, Failure> + Send,
    meanwhile: impl FnOnce(),
) -> std::thread::Result<Result<T, Failure>> {
    std::thread::scope(|scope| {
        let spawned = std::thread::Builder::new()
            .stack_size(CALL_STACK_BYTES)
            .spawn_scoped(scope, move || catch_unwind(AssertUnwindSafe(work)));
        meanwhile();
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
pub(super) fn finish(outcome: std::thread::Result<Result<Vec<u8>, Failure>>) -> WeavonResult {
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

pub(super) fn success(mut bytes: Vec<u8>) -> WeavonResult {
    let len = bytes.len();
    bytes.push(0);
    WeavonResult {
        status: WEAVON_OK,
        data: Box::into_raw(bytes.into_boxed_slice()).cast::<u8>(),
        len,
        error: ptr::null_mut(),
    }
}

pub(super) fn failure(status: i32, message: &str) -> WeavonResult {
    WeavonResult {
        status,
        data: ptr::null_mut(),
        len: 0,
        error: c_text(message).into_raw(),
    }
}

/// Returns `text` as a C string without its NUL characters.
pub(super) fn c_text(text: &str) -> CString {
    let bytes: Vec<u8> = text.bytes().filter(|byte| *byte != 0).collect();
    CString::new(bytes).unwrap_or_default()
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    let detail = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message");
    format!("Weavon stopped on an internal error: {detail}")
}

pub(super) fn compat_mode(mode: i32) -> Result<CompatMode, Failure> {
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
pub(super) fn sandboxed_context(mode: CompatMode) -> Context {
    let mut context = Context::new(PureHost::sandboxed().boxed());
    context.set_conversion_limits(ConversionLimits::restricted());
    context.limits.max_nesting_depth = MAX_NESTING_DEPTH;
    context.set_compat_mode(mode);
    context
}
