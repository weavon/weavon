use weavon_layout::{Sink, Tape};

#[derive(Clone, Copy)]
enum Break {
    Space,
    Line,
    Cr,
    Blank,
}

pub(super) struct Page {
    sink: Sink,
    /// The breaks after the last text, which [`Page::chomp`] can remove.
    breaks: Vec<Break>,
    texts: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Mark {
    texts: usize,
    breaks: usize,
}

impl Page {
    pub(super) fn new(limit: usize) -> Page {
        Page::from(Sink::new(None, limit))
    }

    pub(super) fn recorder() -> Page {
        Page::from(Sink::recorder())
    }

    fn from(sink: Sink) -> Page {
        Page {
            sink,
            breaks: Vec::new(),
            texts: 0,
        }
    }

    fn sink(&mut self) -> &mut Sink {
        self.texts += 1;
        for kept in self.breaks.drain(..) {
            match kept {
                Break::Space => self.sink.space(),
                Break::Line => self.sink.newline(),
                Break::Cr => self.sink.cr(),
                Break::Blank => self.sink.blankline(),
            }
        }
        &mut self.sink
    }

    pub(super) fn text(&mut self, text: &str) {
        let body = text.trim_end_matches('\n');
        if self.has_width(&[body]) {
            self.sink().text_sized(body, 1);
        } else if !body.is_empty() {
            self.sink().text(body);
        }
        for _ in body.len()..text.len() {
            self.breaks.push(Break::Line);
        }
    }

    /// Tells whether `parts` is one line that takes some width. The page has no
    /// line width, so the layout uses only whether a line has some width.
    fn has_width(&self, parts: &[&str]) -> bool {
        !self.sink.is_recorder()
            && (parts.first())
                .is_some_and(|part| part.starts_with(|first: char| first.is_ascii_graphic()))
            && !parts.iter().any(|part| part.contains('\n'))
    }

    pub(super) fn ascii(&mut self, text: &str) {
        debug_assert!(text.bytes().all(|byte| matches!(byte, b' '..=b'~')));
        self.sink().text_sized(text, text.len());
    }

    pub(super) fn parts(&mut self, parts: &[&str]) {
        debug_assert!(!parts.concat().is_empty() && !parts.concat().ends_with('\n'));
        if self.has_width(parts) {
            let len = parts.iter().map(|part| part.len()).sum();
            self.sink().text_parts_sized(parts, len, 1);
        } else {
            self.sink().text_parts(parts);
        }
    }

    pub(super) fn space(&mut self) {
        self.breaks.push(Break::Space);
    }

    pub(super) fn cr(&mut self) {
        self.breaks.push(Break::Cr);
    }

    pub(super) fn blankline(&mut self) {
        self.breaks.push(Break::Blank);
    }

    pub(super) fn mark(&self) -> Mark {
        Mark {
            texts: self.texts,
            breaks: self.breaks.len(),
        }
    }

    /// Removes the breaks at the end of the content after `start`.
    pub(super) fn chomp(&mut self, start: Mark) {
        let kept = if self.texts == start.texts {
            start.breaks
        } else {
            0
        };
        self.breaks.truncate(kept);
    }

    pub(super) fn finish(mut self) -> Option<String> {
        self.sink();
        self.sink.finish()
    }

    pub(super) fn into_tape(mut self) -> Tape {
        self.sink();
        self.sink.into_tape()
    }
}
