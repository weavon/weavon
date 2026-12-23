//! The page that the layout engine writes at once.

use weavon_layout::{Doc, Mark, Sink, Tape, tape_to_doc};

#[derive(Clone, Copy)]
pub(super) enum Lead {
    Text(&'static str),
    Line,
    Blank,
    Nest(usize),
}

/// A [`Sink`] with leads. A lead is content that the page has only when more
/// content follows it.
pub(super) struct Page {
    sink: Sink,
    leads: Vec<Lead>,
    /// Each space is a normal space, so a line cannot end there.
    pub(super) nowrap: bool,
}

/// A position in a [`Page`].
#[derive(Clone, Copy)]
pub(super) struct Position {
    content: Mark,
    leads: usize,
}

impl Page {
    pub(super) fn new(width: Option<usize>) -> Page {
        Page::from(Sink::new(width, usize::MAX))
    }

    pub(super) fn recorder() -> Page {
        Page::from(Sink::recorder())
    }

    fn from(sink: Sink) -> Page {
        Page {
            sink,
            leads: Vec::new(),
            nowrap: false,
        }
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

    /// Adds the joined parts, which are not all empty.
    pub(super) fn parts(&mut self, parts: &[&str]) {
        self.sink().text_parts(parts);
    }

    /// Adds text of printable ASCII characters.
    pub(super) fn ascii(&mut self, text: &str) {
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

    /// Writes the end of a body that starts at `start`.
    pub(super) fn end_body(&mut self, start: Position, close: &str, close_empty: &str) {
        let wrote = self.wrote_since(start);
        self.text(if wrote { close } else { close_empty });
    }

    pub(super) fn finish(self) -> String {
        self.sink.finish().unwrap_or_default()
    }

    pub(super) fn into_tape(self) -> Tape {
        self.sink.into_tape()
    }

    pub(super) fn into_doc(self) -> Doc {
        tape_to_doc(&self.into_tape())
    }
}
