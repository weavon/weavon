use weavon_layout::sink::TapeEvent;
use weavon_layout::{Mark, Sink, Stop, Tape};

/// An item that the output holds back until text follows it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    Space,
    Cr,
    NewLine,
    Blank,
    /// The space between a list marker and the text of its item.
    Gap,
    Nest(usize),
    Quote,
    Close,
}

/// The layout of the output. While a [`Scope`] is open, each item that is not
/// text waits in `held`, so that the scope can drop the items at its end.
pub(super) struct Out {
    sink: Sink,
    held: Vec<Held>,
    scopes: usize,
}

pub(super) struct Scope {
    /// The number of items that the scope started with.
    leads: usize,
    /// The place in `held` after these items.
    first: usize,
    mark: Mark,
}

/// The end of a scope without its trailing spaces, line breaks and blank
/// lines. A container that has nothing else in it also ends the search.
struct Chomped {
    kept: usize,
    closes: usize,
    /// The search went back to the start of the scope.
    empty: bool,
    stopped: bool,
}

pub(super) struct Recording(Vec<Held>, usize);

impl Out {
    pub(super) fn new(width: Option<usize>, max_bytes: usize, stop: Option<Stop>) -> Self {
        Self::from_sink(Sink::with_stop(width, max_bytes, stop))
    }

    pub(super) fn recorder() -> Self {
        Self::from_sink(Sink::recorder())
    }

    fn from_sink(sink: Sink) -> Self {
        Self {
            sink,
            held: Vec::new(),
            scopes: 0,
        }
    }

    pub(super) fn finish(self) -> Option<String> {
        self.sink.finish()
    }

    pub(super) fn into_tape(self) -> Tape {
        self.sink.into_tape()
    }

    pub(super) fn text(&mut self, text: &str) {
        if self.scopes == 0 {
            self.sink.text(text);
            return;
        }
        let line = text.trim_end_matches('\n');
        if !line.is_empty() {
            self.release(self.held.len());
            self.sink.text(line);
        }
        for _ in line.len()..text.len() {
            self.held.push(Held::NewLine);
        }
    }

    pub(super) fn after_break(&mut self, text: &str) {
        self.release(self.held.len());
        self.sink.after_break(text);
    }

    pub(super) fn put(&mut self, item: Held) {
        if self.scopes == 0 {
            self.send(item);
        } else {
            self.held.push(item);
        }
    }

    fn send(&mut self, item: Held) {
        match item {
            Held::Space => self.sink.space(),
            Held::Cr => self.sink.cr(),
            Held::NewLine => self.sink.newline(),
            Held::Blank => self.sink.blankline(),
            Held::Gap => self.sink.text(" "),
            Held::Nest(indent) => self.sink.open_nest(indent),
            Held::Quote => self.sink.open_prefix("> "),
            Held::Close => self.sink.close(),
        }
    }

    /// Sends the first `count` held items.
    fn release(&mut self, count: usize) {
        for index in 0..count {
            if let Some(&item) = self.held.get(index) {
                self.send(item);
            }
        }
        self.held.drain(..count);
    }

    /// Opens a scope that starts with `leads`.
    pub(super) fn open(&mut self, leads: &[Held]) -> Scope {
        self.scopes += 1;
        self.held.extend(leads);
        Scope {
            leads: leads.len(),
            first: self.held.len(),
            mark: self.sink.mark(),
        }
    }

    pub(super) fn has_items(&self, scope: &Scope) -> bool {
        self.sink.wrote_since(scope.mark) || self.held.len() > scope.first
    }

    fn chomped(&self, scope: &Scope) -> Chomped {
        let wrote = self.sink.wrote_since(scope.mark);
        let first = if wrote { 0 } else { scope.first };
        let mut closes = 0;
        for (kept, item) in self.held.iter().enumerate().skip(first).rev() {
            match item {
                Held::Close => closes += 1,
                Held::Nest(_) | Held::Quote => {
                    return Chomped {
                        kept,
                        closes: closes - 1,
                        empty: false,
                        stopped: true,
                    };
                }
                _ => {}
            }
        }
        Chomped {
            kept: first,
            closes,
            empty: !wrote,
            stopped: false,
        }
    }

    /// Tells whether the scope has only spaces, line breaks and blank lines.
    pub(super) fn is_blank(&self, scope: &Scope) -> bool {
        self.chomped(scope).empty
    }

    pub(super) fn chomp(&mut self, scope: &Scope) {
        let end = self.chomped(scope);
        self.held.truncate(end.kept);
        if end.stopped {
            self.release(end.kept);
        }
        self.held.extend((0..end.closes).map(|_| Held::Close));
    }

    /// Closes a scope. Without `keep`, its held items and its leads go away.
    pub(super) fn close(&mut self, scope: &Scope, keep: bool) {
        if !keep {
            self.held.truncate(scope.first - scope.leads);
        }
        self.scopes -= 1;
        if self.scopes == 0 {
            self.release(self.held.len());
        }
    }

    /// Sends the items up to [`Out::end`] to a tape.
    pub(super) fn record(&mut self) -> Recording {
        self.sink.begin();
        Recording(
            std::mem::take(&mut self.held),
            std::mem::take(&mut self.scopes),
        )
    }

    pub(super) fn end(&mut self, recording: Recording) -> Tape {
        self.release(self.held.len());
        Recording(self.held, self.scopes) = recording;
        self.sink.end()
    }

    pub(super) fn append(&mut self, tape: Tape) {
        if !tape.is_empty() {
            self.release(self.held.len());
            self.sink.append(&tape);
        }
        self.sink.recycle(tape);
    }

    pub(super) fn recycle(&mut self, tape: Tape) {
        self.sink.recycle(tape);
    }
}

/// The width of the widest line of `tape`, which has no containers.
pub(super) fn width(tape: &Tape) -> usize {
    let (mut widest, mut column) = (0, 0isize);
    tape.for_each_event(|event| match event {
        TapeEvent::Text(_, width) => column = column.wrapping_add(width),
        TapeEvent::Space => column = column.wrapping_add(1),
        TapeEvent::AfterBreak(text) if column == 0 => {
            column = isize::try_from(text.len()).unwrap_or_default();
        }
        TapeEvent::Cr | TapeEvent::NewLine | TapeEvent::Blank(_) => {
            widest = widest.max(column);
            column = 0;
        }
        _ => {}
    });
    usize::try_from(widest.max(column)).unwrap_or_default()
}
