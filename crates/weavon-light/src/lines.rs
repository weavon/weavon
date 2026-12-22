//! The lines of a source, and the warnings for lines that a reader skips.

use weavon_core::shared::text_from;
use weavon_core::{Context, LogMessage, Result, SourcePos};

pub(crate) const MAX_REPORTS: u32 = 20;
const PREVIEW: usize = 60;

/// The most cue tags or calendar components that are open at one time. An end
/// tag searches the open tags, so a small number keeps the work linear.
const MAX_OPEN: usize = 64;

pub(crate) fn check_open(count: usize, limit: usize) -> Result<()> {
    crate::check_depth(count, limit.min(MAX_OPEN))
}

/// The lines of a text that end with LF, CRLF or CR.
pub(crate) struct Lines<'a> {
    rest: Option<&'a str>,
    pub(crate) number: u32,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        Lines {
            rest: Some(text),
            number: 0,
        }
    }

    pub(crate) fn peek(&self) -> Option<&'a str> {
        let rest = self.rest?;
        rest.split(['\n', '\r']).next()
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let rest = self.rest?;
        let (line, rest) = match rest.split_once(['\n', '\r']) {
            Some((line, after)) => {
                let is_crlf = rest.as_bytes().get(line.len()) == Some(&b'\r');
                let after = after.strip_prefix('\n').filter(|_| is_crlf);
                (line, after.or_else(|| rest.get(line.len() + 1..)))
            }
            None => (rest, None),
        };
        self.rest = rest;
        self.number = self.number.saturating_add(1);
        Some(line)
    }
}

pub(crate) struct Skipped<'a> {
    source: &'a str,
    count: u32,
}

impl<'a> Skipped<'a> {
    pub(crate) fn new(source: &'a str) -> Self {
        Skipped { source, count: 0 }
    }

    pub(crate) fn report(&mut self, line: &str, number: u32, context: &mut Context) {
        self.count = self.count.saturating_add(1);
        if self.count <= MAX_REPORTS {
            let preview: String = line.trim().chars().take(PREVIEW).collect();
            context.report(LogMessage::SkippedContent(
                text_from(&preview),
                SourcePos::new(text_from(self.source), number, 1),
            ));
        }
    }
}
