use weavon_layout::{Doc, Mark, Sink, Tape, tape_to_doc};

/// Content that the page has only when more content follows it.
#[derive(Clone, Copy)]
pub(super) enum Lead {
    Text(&'static str),
    Line,
    Blank,
    Nest(usize),
}

pub(super) struct Page {
    sink: Sink,
    leads: Vec<Lead>,
    /// The bytes of text that the body of a template still takes. Another page
    /// has `None`.
    room: Option<usize>,
    /// Each space is a normal space, so a line cannot end there.
    pub(super) nowrap: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Position {
    content: Mark,
    leads: usize,
}

impl Page {
    pub(super) fn new(width: Option<usize>, limit: usize) -> Page {
        Page::from(Sink::new(width, limit))
    }

    pub(super) fn body(limit: usize) -> Page {
        Page {
            room: Some(limit),
            ..Page::recorder()
        }
    }

    pub(super) fn recorder() -> Page {
        Page::from(Sink::recorder())
    }

    fn from(sink: Sink) -> Page {
        Page {
            sink,
            leads: Vec::new(),
            room: None,
            nowrap: false,
        }
    }

    /// Records the next block apart from the body. The blocks in it get `None`.
    pub(super) fn open_part(&mut self) -> Option<usize> {
        let room = self.room.take();
        if room.is_some() {
            self.sink.begin();
        }
        room
    }

    /// Adds the block to the body. Gives `false` when the body has no room for
    /// its text. The text of a tape includes its indents. The layout leaves out
    /// an indent on the line of a marker, so half of the text counts.
    pub(super) fn close_part(&mut self, room: Option<usize>) -> bool {
        let Some(room) = room else {
            return true;
        };
        let part = self.sink.end();
        self.room = room.checked_sub(part.text_len() / 2);
        self.sink.append(&part);
        self.sink.recycle(part);
        self.room.is_some()
    }

    fn sink(&mut self) -> &mut Sink {
        if !self.leads.is_empty() {
            for lead in self.leads.drain(..) {
                match lead {
                    Lead::Text(text) => self.sink.text(text),
                    Lead::Line => self.sink.cr(),
                    Lead::Blank => self.sink.blankline(),
                    Lead::Nest(indent) => self.sink.open_nest(indent),
                }
            }
        }
        &mut self.sink
    }

    pub(super) fn text(&mut self, text: &str) {
        if !text.is_empty() {
            self.sink().text(text);
        }
    }

    pub(super) fn parts(&mut self, parts: &[&str]) {
        debug_assert!(!parts.concat().is_empty());
        self.sink().text_parts(parts);
    }

    pub(super) fn ascii(&mut self, text: &str) {
        debug_assert!(text.bytes().all(|byte| matches!(byte, b' '..=b'~')));
        self.sink().text_sized(text, text.len());
    }

    pub(super) fn after_break(&mut self, text: &str) {
        self.sink().after_break(text);
    }

    pub(super) fn space(&mut self) {
        if self.nowrap {
            self.ascii(" ");
        } else {
            self.sink().space();
        }
    }

    pub(super) fn cr(&mut self) {
        self.sink().cr();
    }

    pub(super) fn blankline(&mut self) {
        self.sink().blankline();
    }

    /// Ends the last [`Lead::Nest`].
    pub(super) fn close(&mut self) {
        self.sink.close();
    }

    pub(super) fn lead(&mut self, lead: Lead) {
        self.leads.push(lead);
    }

    pub(super) fn position(&self) -> Position {
        Position {
            content: self.sink.mark(),
            leads: self.leads.len(),
        }
    }

    /// Tells whether content came after `start`. Without content, the leads
    /// after `start` go away.
    pub(super) fn wrote_since(&mut self, start: Position) -> bool {
        let wrote = self.sink.wrote_since(start.content);
        if !wrote {
            self.leads.truncate(start.leads);
        }
        wrote
    }

    pub(super) fn end_body(&mut self, start: Position, close: &str, close_empty: &str) {
        let wrote = self.wrote_since(start);
        self.text(if wrote { close } else { close_empty });
    }

    /// Gives `None` when the text exceeds the limit of the page.
    pub(super) fn finish(self) -> Option<String> {
        self.sink.finish()
    }

    pub(super) fn into_tape(self) -> Tape {
        self.sink.into_tape()
    }

    pub(super) fn into_doc(self) -> Doc {
        tape_to_doc(&self.into_tape())
    }
}
