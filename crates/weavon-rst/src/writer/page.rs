use weavon_layout::{Doc, Sink, Stop, Tape, doc_to_tape, real_length, tape_to_doc};

use crate::CrateResult as Result;

/// Content that the page has only when more content follows it.
#[derive(Clone, Copy)]
pub(super) enum Lead {
    Text(&'static str),
    Space,
    Line,
    Blank,
    Nest(usize),
    Prefix(&'static str),
}

enum Item<'a> {
    Lead(Lead),
    Text(&'a str),
    Parts(&'a [&'a str]),
    Ascii(&'a str),
    Tape(&'a Tape),
}

#[derive(Default)]
pub(super) struct Part {
    pub(super) tape: Tape,
    /// The width of the widest line without a break at a space.
    pub(super) width: usize,
    /// The width of the widest line with a break at each space.
    pub(super) word: usize,
}

#[derive(Default)]
struct Measure {
    whole: Widths,
    words: Widths,
    prefix: usize,
    outer: Vec<usize>,
    /// The content has a part with unknown widths.
    unknown: bool,
}

#[derive(Default)]
struct Widths {
    longest: usize,
    column: usize,
}

impl Widths {
    fn end_line(&mut self, prefix: usize) {
        self.longest = self.width();
        self.column = prefix;
    }

    fn width(&self) -> usize {
        self.longest.max(self.column)
    }
}

impl Measure {
    fn add(&mut self, item: &Item<'_>) {
        match *item {
            Item::Text(text) => self.text(text),
            Item::Parts(parts) => self.text(&parts.concat()),
            Item::Ascii(text) | Item::Lead(Lead::Text(text)) => self.wide(text.len()),
            Item::Tape(_) => self.unknown = true,
            Item::Lead(Lead::Space) => {
                self.whole.column += 1;
                if self.words.column > 0 {
                    self.words.end_line(self.prefix);
                } else {
                    self.words.column += 1;
                }
            }
            Item::Lead(Lead::Line | Lead::Blank) => self.end_line(),
            Item::Lead(Lead::Nest(indent)) => self.open(indent),
            Item::Lead(Lead::Prefix(prefix)) => self.open(prefix.len()),
        }
    }

    fn text(&mut self, text: &str) {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                self.end_line();
            }
            self.wide(real_length(line));
        }
    }

    fn wide(&mut self, width: usize) {
        self.whole.column += width;
        self.words.column += width;
    }

    fn end_line(&mut self) {
        self.whole.end_line(self.prefix);
        self.words.end_line(self.prefix);
    }

    fn open(&mut self, indent: usize) {
        self.outer.push(self.prefix);
        let prefix = self.prefix + indent;
        for widths in [&mut self.whole, &mut self.words] {
            if widths.column <= self.prefix {
                widths.column = prefix;
            }
        }
        self.prefix = prefix;
    }
}

pub(super) struct Page {
    sink: Sink,
    leads: Vec<Lead>,
    events: usize,
    nestle: Option<Nestle>,
    measure: Option<Measure>,
    /// The bytes of text that a page from [`Page::body`] still takes, or `None`
    /// after too much text. Another page has `usize::MAX` and counts nothing.
    room: Option<usize>,
    /// Each space is a normal space, so a line cannot end there.
    pub(super) nowrap: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Position {
    events: usize,
    leads: usize,
}

/// A body that drops the line breaks at its start.
#[derive(Clone, Copy)]
pub(super) struct Nestle {
    leads: usize,
    dropped_line: bool,
}

impl Page {
    pub(super) fn new(width: Option<usize>, limit: usize, stop: Option<Stop>) -> Self {
        Page::from(Sink::with_stop(width, limit, stop))
    }

    pub(super) fn recorder() -> Self {
        Page::from(Sink::recorder())
    }

    /// Makes a recorder for the body of a template. `limit` is the limit for
    /// its text, as [`Page::takes`] counts it.
    pub(super) fn body(limit: usize) -> Self {
        Page {
            room: Some(limit),
            ..Page::recorder()
        }
    }

    fn from(sink: Sink) -> Self {
        Page {
            sink,
            leads: Vec::new(),
            events: 0,
            nestle: None,
            measure: None,
            room: Some(usize::MAX),
            nowrap: false,
        }
    }

    fn drops_breaks(&self) -> bool {
        self.nestle.is_some_and(|nestle| {
            let mut leads = self.leads.iter().skip(nestle.leads);
            leads.all(|lead| matches!(lead, Lead::Line | Lead::Blank))
        })
    }

    fn put(&mut self, item: Item<'_>) {
        self.events += 1;
        if let Some(nestle) = &mut self.nestle {
            while let Some(Lead::Line | Lead::Blank) = self.leads.get(nestle.leads) {
                self.leads.remove(nestle.leads);
            }
            if let Item::Lead(lead @ (Lead::Line | Lead::Blank)) = item
                && self.leads.len() == nestle.leads
            {
                nestle.dropped_line = matches!(lead, Lead::Line);
                return;
            }
            self.nestle = None;
        }
        if !self.leads.is_empty() {
            let mut leads = std::mem::take(&mut self.leads);
            for lead in leads.drain(..) {
                self.write(Item::Lead(lead));
            }
            self.leads = leads;
        }
        self.write(item);
    }

    /// Takes the bytes of an item from `room`, and tells whether the item fits.
    /// The layout can join the line breaks at the ends of a text, so they do
    /// not count. It leaves out an indent on the line of a marker, and the
    /// indent is not longer than the marker, so half of a tape counts.
    #[inline]
    fn takes(&mut self, item: &Item<'_>) -> bool {
        self.room == Some(usize::MAX) || self.count(item)
    }

    #[inline(never)]
    fn count(&mut self, item: &Item<'_>) -> bool {
        let size = |text: &str| text.trim_matches('\n').len();
        let bytes = match item {
            Item::Lead(_) => return true,
            Item::Text(text) | Item::Ascii(text) => size(text),
            Item::Parts(parts) => parts.iter().map(|part| size(part)).sum(),
            Item::Tape(tape) => tape.text_len() / 2,
        };
        self.room = self.room.and_then(|room| room.checked_sub(bytes));
        self.room.is_some()
    }

    fn write(&mut self, item: Item<'_>) {
        if !self.takes(&item) {
            return;
        }
        if let Some(measure) = &mut self.measure {
            measure.add(&item);
        }
        match item {
            Item::Text(text) | Item::Lead(Lead::Text(text)) => self.sink.text(text),
            Item::Parts(parts) => self.sink.text_parts(parts),
            Item::Ascii(text) => self.sink.text_sized(text, text.len()),
            Item::Tape(tape) => self.sink.append(tape),
            Item::Lead(Lead::Space) => self.sink.space(),
            Item::Lead(Lead::Line) => self.sink.cr(),
            Item::Lead(Lead::Blank) => self.sink.blankline(),
            Item::Lead(Lead::Nest(indent)) => self.sink.open_nest(indent),
            Item::Lead(Lead::Prefix(prefix)) => self.sink.open_prefix(prefix),
        }
    }

    pub(super) fn text(&mut self, text: &str) {
        let mut text = text;
        if text.starts_with('\n') && self.drops_breaks() {
            self.blankline();
            text = text.trim_start_matches('\n');
        }
        if !text.is_empty() {
            self.put(Item::Text(text));
        }
    }

    pub(super) fn parts(&mut self, parts: &[&str]) {
        debug_assert!(!parts.concat().is_empty() && !parts.concat().starts_with('\n'));
        self.put(Item::Parts(parts));
    }

    pub(super) fn ascii(&mut self, text: &str) {
        debug_assert!(text.bytes().all(|byte| matches!(byte, b' '..=b'~')));
        self.put(Item::Ascii(text));
    }

    pub(super) fn space(&mut self) {
        self.put(if self.nowrap {
            Item::Ascii(" ")
        } else {
            Item::Lead(Lead::Space)
        });
    }

    pub(super) fn cr(&mut self) {
        self.put(Item::Lead(Lead::Line));
    }

    pub(super) fn blankline(&mut self) {
        self.put(Item::Lead(Lead::Blank));
    }

    pub(super) fn lead(&mut self, lead: Lead) {
        self.leads.push(lead);
    }

    pub(super) fn position(&self) -> Position {
        Position {
            events: self.events,
            leads: self.leads.len(),
        }
    }

    /// Tells whether content came after `start`. Without content, the leads
    /// after `start` go away.
    #[inline(never)]
    pub(super) fn wrote_since(&mut self, start: Position) -> bool {
        let wrote = self.events != start.events;
        if !wrote {
            self.leads.truncate(start.leads);
        }
        wrote
    }

    /// Adds a [`Lead::Line`] when content came after `start`. Returns the
    /// position before it.
    pub(super) fn line_below(&mut self, start: Position) -> Position {
        let wrote = self.wrote_since(start);
        let above = self.position();
        if wrote {
            self.lead(Lead::Line);
        }
        above
    }

    pub(super) fn open_nest(&mut self, indent: usize) -> Position {
        let start = self.position();
        self.lead(Lead::Nest(indent));
        start
    }

    pub(super) fn close(&mut self, start: Position) {
        if self.wrote_since(start) {
            self.sink.close();
            if let Some(measure) = &mut self.measure {
                measure.prefix = measure.outer.pop().unwrap_or_default();
            }
        }
    }

    pub(super) fn open_nestle(&mut self) -> Option<Nestle> {
        let leads = self.leads.len();
        self.nestle.replace(Nestle {
            leads,
            dropped_line: false,
        })
    }

    /// A line break stays when it is the last item, as in
    /// [`weavon_layout::nestle`].
    pub(super) fn close_nestle(&mut self, start: Position, outer: Option<Nestle>) {
        if let Some(nestle) = self.nestle.take() {
            self.events = start.events;
            self.nestle = outer;
            if nestle.dropped_line {
                self.cr();
            }
        }
    }

    /// Writes a part that is not in the page yet. Its events and bytes count
    /// when the page gets the part. A part that does not fit in `room` still
    /// makes [`Page::into_tape`] give `None`.
    pub(super) fn record(
        &mut self,
        write: &mut dyn FnMut(&mut Self) -> Result<()>,
    ) -> Result<Part> {
        let leads = std::mem::take(&mut self.leads);
        let nestle = self.nestle.take();
        let measure = self.measure.replace(Measure::default());
        let (events, room) = (self.events, self.room);
        self.sink.begin();
        write(self)?;
        let tape = self.sink.end();
        self.leads = leads;
        self.nestle = nestle;
        self.events = events;
        self.room = self.room.and(room);
        let measure = std::mem::replace(&mut self.measure, measure).unwrap_or_default();
        let (width, word) = if measure.unknown {
            let doc = tape_to_doc(&tape);
            (doc.offset(), doc.min_offset())
        } else {
            (measure.whole.width(), measure.words.width())
        };
        Ok(Part { tape, width, word })
    }

    pub(super) fn append(&mut self, tape: &Tape) {
        if !tape.is_empty() {
            self.put(Item::Tape(tape));
        }
    }

    pub(super) fn recycle(&mut self, tape: Tape) {
        self.sink.recycle(tape);
    }

    pub(super) fn doc(&mut self, doc: &Doc) {
        if let Some(tape) = doc_to_tape(doc) {
            self.append(&tape);
        }
    }

    pub(super) fn finish(self) -> Option<String> {
        self.sink.finish()
    }

    /// Gives `None` when the text exceeds the limit of the page.
    pub(super) fn into_tape(self) -> Option<Tape> {
        self.room.map(|_| self.sink.into_tape())
    }

    pub(super) fn into_doc(self) -> Doc {
        tape_to_doc(&self.sink.into_tape())
    }
}
