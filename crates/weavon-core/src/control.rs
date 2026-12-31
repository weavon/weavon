//! Controls for a program that embeds Weavon (ADR 34 item 13): cooperative
//! cancellation and progress events.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A flag that stops a conversion from another thread.
///
/// Each clone shares the flag. The conversion checks the flag at each
/// [`Context::check_deadline`](crate::Context::check_deadline) point and then
/// stops with [`Error::Cancelled`](crate::Error::Cancelled).
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// Makes a token that is not cancelled.
    pub fn new() -> Self {
        CancelToken::default()
    }

    /// Sets the flag. The flag stays set.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Returns `true` after a call to [`CancelToken::cancel`] on this token
    /// or on a clone of it.
    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    #[doc(hidden)]
    #[inline(always)]
    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0)
    }
}

/// A step of a conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// A reader parses the input.
    Read,
    /// Transclusion of included files.
    Include,
    /// A JSON, Lua or native filter runs.
    Filter,
    /// Cross-references get numbers.
    Crossref,
    /// Citation processing.
    Citeproc,
    /// The layout engine arranges the output.
    Layout,
    /// A writer makes the output.
    Write,
    /// `weavon lint` checks the document.
    Lint,
    /// `weavon chunk` splits the document.
    Chunk,
    /// `weavon diff` compares two documents.
    Diff,
}

impl Stage {
    /// Returns the lowercase name of the stage, for example `citeproc`.
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Read => "read",
            Stage::Include => "include",
            Stage::Filter => "filter",
            Stage::Crossref => "crossref",
            Stage::Citeproc => "citeproc",
            Stage::Layout => "layout",
            Stage::Write => "write",
            Stage::Lint => "lint",
            Stage::Chunk => "chunk",
            Stage::Diff => "diff",
        }
    }
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The start of a stage, for a [`ProgressSink`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressEvent {
    /// The stage that starts.
    pub stage: Stage,
    /// The index of the file in a batch, from 0.
    pub file_index: Option<usize>,
    /// The number of files in a batch.
    pub file_total: Option<usize>,
    /// More detail, for example a filter name.
    pub message: Option<String>,
}

impl ProgressEvent {
    /// Makes an event with no file and no message.
    pub fn new(stage: Stage) -> Self {
        ProgressEvent {
            stage,
            file_index: None,
            file_total: None,
            message: None,
        }
    }

    /// Sets the file index and the number of files of a batch.
    #[must_use]
    pub fn with_file(mut self, index: usize, total: usize) -> Self {
        self.file_index = Some(index);
        self.file_total = Some(total);
        self
    }

    /// Sets the message.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }
}

/// A receiver of progress events. A batch can call it from more than one
/// thread.
///
/// A closure `Fn(&ProgressEvent)` is a sink.
pub trait ProgressSink: Send + Sync {
    /// Receives one event.
    fn on_progress(&self, event: &ProgressEvent);
}

impl<F> ProgressSink for F
where
    F: Fn(&ProgressEvent) + Send + Sync,
{
    fn on_progress(&self, event: &ProgressEvent) {
        self(event);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn a_clone_shares_the_cancel_flag() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!token.is_cancelled());
        clone.cancel();
        assert!(token.is_cancelled());
        assert!(clone.is_cancelled());
        let other = std::thread::spawn(move || clone.is_cancelled());
        assert!(other.join().unwrap());
    }

    #[test]
    fn a_closure_receives_progress_events() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let sink: Arc<dyn ProgressSink> = Arc::new(move |event: &ProgressEvent| {
            record.lock().unwrap().push(event.clone());
        });
        let event = ProgressEvent::new(Stage::Citeproc)
            .with_file(1, 3)
            .with_message("refs.bib");
        sink.on_progress(&event);
        assert_eq!(*seen.lock().unwrap(), [event]);
        assert_eq!(Stage::Citeproc.to_string(), "citeproc");
    }
}
