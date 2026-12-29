//! The rows that a drawing left on the terminal, so that the next frame
//! replaces them in place. One canvas holds the drawing of the program on
//! standard error.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use weavon_folio::{FrameDiff, SYNC_BEGIN, SYNC_END, TerminalGuard};

use super::line::visible_columns;

/// Shared command drawing on standard error.
#[derive(Debug, Default)]
pub(super) struct Canvas {
    frame: FrameDiff,
}

static SCREEN: Mutex<Canvas> = Mutex::new(Canvas {
    frame: FrameDiff::new(1),
});

/// Returns the canvas of standard error. A thread that also locks the board
/// of a job locks the board first.
pub(super) fn screen() -> MutexGuard<'static, Canvas> {
    SCREEN.lock().unwrap_or_else(PoisonError::into_inner)
}

static FRAME: AtomicBool = AtomicBool::new(false);
static PROGRESS: AtomicBool = AtomicBool::new(false);

enum Update<'a> {
    Frame(&'a str),
    Progress(Option<(usize, usize)>),
    Reset,
}

pub(super) fn progress(count: Option<(usize, usize)>) {
    let _ = write(Update::Progress(count));
}

pub(crate) fn reset_modes() {
    if FRAME.load(Ordering::Acquire) || PROGRESS.load(Ordering::Acquire) {
        let _ = write(Update::Reset);
    }
}

fn write(update: Update<'_>) -> io::Result<()> {
    let mut stream = io::stderr().lock();
    match update {
        Update::Progress(count) => {
            PROGRESS.store(true, Ordering::Release);
            if let Some((done, total)) = count
                && total > 0
            {
                let percent = done.min(total).saturating_mul(100) / total;
                write!(stream, "\x1b]9;4;1;{percent}\x07")
            } else {
                stream.write_all(b"\x1b]9;4;3;0\x07")
            }
        }
        Update::Reset => {
            if FRAME.swap(false, Ordering::AcqRel) {
                let _ = stream.write_all(SYNC_END.as_bytes());
            }
            if PROGRESS.swap(false, Ordering::AcqRel) {
                stream.write_all(b"\x1b[0m\x1b]9;4;0;0\x07")?;
            }
            Ok(())
        }
        Update::Frame(out) => {
            FRAME.store(true, Ordering::Release);
            let mut guard = TerminalGuard::inline(&mut stream);
            let result = guard
                .writer_mut()
                .write_all(SYNC_BEGIN.as_bytes())
                .and_then(|()| guard.writer_mut().write_all(out.as_bytes()));
            let reset = guard.teardown();
            drop(guard);
            let ended = stream.write_all(SYNC_END.as_bytes());
            if ended.is_ok() {
                FRAME.store(false, Ordering::Release);
            }
            result.and(reset).and(ended)
        }
    }
}

fn columns() -> usize {
    super::size().map_or(usize::MAX, |(columns, _)| columns)
}

impl Canvas {
    pub(super) fn is_empty(&self) -> bool {
        self.frame.is_empty()
    }

    /// Writes `rows` to standard error in place of the last frame.
    pub(super) fn show(&mut self, rows: Vec<String>, columns: usize) -> io::Result<()> {
        let mut out = String::new();
        self.draw(rows, columns, &mut out);
        write(Update::Frame(&out))
    }

    /// Removes the last frame from standard error.
    pub(super) fn clear(&mut self) -> io::Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        let mut out = String::new();
        self.erase(columns(), &mut out);
        write(Update::Frame(&out))
    }

    /// Leaves the last frame on the terminal as ordinary text.
    pub(super) fn keep(&mut self) {
        self.frame.invalidate();
    }

    fn draw(&mut self, rows: Vec<String>, columns: usize, out: &mut String) {
        self.frame.inline(rows, columns, visible_columns, out);
    }

    fn erase(&mut self, columns: usize, out: &mut String) {
        self.draw(Vec::new(), columns, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_returns_to_its_first_row() {
        let mut canvas = Canvas::default();
        let mut out = String::new();
        canvas.draw(vec!["ab".into(), "cd".into(), "ef".into()], 80, &mut out);
        assert_eq!(out, "ab\x1b[K\ncd\x1b[K\nef\x1b[K\x1b[J");
        out.clear();
        canvas.draw(vec!["x".into()], 80, &mut out);
        assert_eq!(out, "\r\x1b[2Ax\x1b[K\x1b[J");
        out.clear();
        canvas.erase(80, &mut out);
        assert_eq!(out, "\r\x1b[J");
        assert!(canvas.is_empty());
    }

    #[test]
    fn a_narrower_terminal_counts_the_wrapped_rows() {
        let mut canvas = Canvas::default();
        let mut out = String::new();
        canvas.draw(vec!["a".repeat(30), "b".repeat(30)], 80, &mut out);
        out.clear();
        canvas.erase(20, &mut out);
        assert_eq!(out, "\r\x1b[3A\x1b[J");
    }
}
