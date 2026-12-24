use weavon_layout::sink::TapeEvent;
use weavon_layout::{Mark, Sink, Stop, Tape};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    Space,
    Cr,
    NewLine,
    Blank,
    MarkerSpace,
    Nest(usize),
    Quote,
    Close,
}

/// Pandoc drops the line breaks at the end of some blocks. So while a [`Scope`]
/// is open, the items after the last text wait in `held`.
pub(super) struct Out {
    sink: Sink,
    held: Vec<Held>,
    scopes: usize,
}

pub(super) struct Scope {
    lead_count: usize,
    first: usize,
    mark: Mark,
}

enum ChompStop {
    Container,
    Text,
    ScopeStart,
}

struct Chomped {
    kept: usize,
    closes: usize,
    stop: ChompStop,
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
            Held::MarkerSpace => self.sink.text(" "),
            Held::Nest(indent) => self.sink.open_nest(indent),
            Held::Quote => self.sink.open_prefix("> "),
            Held::Close => self.sink.close(),
        }
    }

    fn release(&mut self, count: usize) {
        for index in 0..count {
            if let Some(&item) = self.held.get(index) {
                self.send(item);
            }
        }
        self.held.drain(..count);
    }

    pub(super) fn open(&mut self, leads: &[Held]) -> Scope {
        self.scopes += 1;
        self.held.extend(leads);
        Scope {
            lead_count: leads.len(),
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
        let mut closes = 0usize;
        for (kept, item) in self.held.iter().enumerate().skip(first).rev() {
            match item {
                Held::Close => closes += 1,
                Held::Nest(_) | Held::Quote => {
                    return Chomped {
                        kept,
                        closes: closes.saturating_sub(1),
                        stop: ChompStop::Container,
                    };
                }
                _ => {}
            }
        }
        Chomped {
            kept: first,
            closes,
            stop: if wrote {
                ChompStop::Text
            } else {
                ChompStop::ScopeStart
            },
        }
    }

    pub(super) fn is_blank(&self, scope: &Scope) -> bool {
        matches!(self.chomped(scope).stop, ChompStop::ScopeStart)
    }

    pub(super) fn chomp(&mut self, scope: &Scope) {
        let end = self.chomped(scope);
        self.held.truncate(end.kept);
        if matches!(end.stop, ChompStop::Container) {
            self.release(end.kept);
        }
        self.held.extend((0..end.closes).map(|_| Held::Close));
    }

    pub(super) fn close(&mut self, scope: &Scope, keep: bool) {
        if !keep {
            self.held.truncate(scope.first - scope.lead_count);
        }
        self.scopes -= 1;
        if self.scopes == 0 {
            self.release(self.held.len());
        }
    }

    pub(super) fn begin_tape(&mut self) -> Recording {
        self.sink.begin();
        Recording(
            std::mem::take(&mut self.held),
            std::mem::take(&mut self.scopes),
        )
    }

    pub(super) fn end_tape(&mut self, recording: Recording) -> Tape {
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

pub(super) fn widest_line(tape: &Tape) -> usize {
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
