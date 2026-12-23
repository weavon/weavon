//! The page that the layout engine writes at once.

use weavon_layout::{Doc, Sink, Stop, Tape, doc_to_tape, real_length, tape_to_doc};

use crate::CrateResult as Result;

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

/// A recorded part of a page.
#[derive(Default)]
pub(super) struct Part {
    pub(super) tape: Tape,
    /// The width of the widest line without a break at a space.
    pub(super) width: usize,
    /// The width of the widest line with a break at each space.
    pub(super) word: usize,
}

/// The widths of the content of a [`Part`].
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

/// A [`Sink`] with leads. A lead is content that the page has only when more
/// content follows it.
pub(super) struct Page {
    sink: Sink,
    leads: Vec<Lead>,
    events: usize,
    nestle: Option<Nestle>,
    measure: Option<Measure>,
    /// Each space is a normal space, so a line cannot end there.
    pub(super) nowrap: bool,
}

/// A position in a [`Page`].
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

    fn from(sink: Sink) -> Self {
        Page {
            sink,
            leads: Vec::new(),
            events: 0,
            nestle: None,
            measure: None,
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

    fn write(&mut self, item: Item<'_>) {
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

    /// Adds the joined parts, which are not all empty and do not start with a
    /// newline.
    pub(super) fn parts(&mut self, parts: &[&str]) {
        self.put(Item::Parts(parts));
    }

    /// Adds text of printable ASCII characters.
    pub(super) fn ascii(&mut self, text: &str) {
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

    /// Closes the container that opened at `start`.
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

    /// Ends the nestled body. The body is a line break when it has only line
    /// breaks and the last one is not a blank line.
    pub(super) fn close_nestle(&mut self, start: Position, outer: Option<Nestle>) {
        if let Some(nestle) = self.nestle.take() {
            self.events = start.events;
            self.nestle = outer;
            if nestle.dropped_line {
                self.cr();
            }
        }
    }

    /// Returns the content that `write` adds.
    pub(super) fn record(&mut self, write: impl FnOnce(&mut Self) -> Result<()>) -> Result<Part> {
        let leads = std::mem::take(&mut self.leads);
        let nestle = self.nestle.take();
        let measure = self.measure.replace(Measure::default());
        self.sink.begin();
        write(self)?;
        let tape = self.sink.end();
        self.leads = leads;
        self.nestle = nestle;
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

    /// Gives a tape back for reuse by a later [`Page::record`].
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

    pub(super) fn into_tape(self) -> Tape {
        self.sink.into_tape()
    }

    pub(super) fn into_doc(self) -> Doc {
        tape_to_doc(&self.into_tape())
    }
}
