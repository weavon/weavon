use crate::gather::Put as _;
use weavon_layout::{Sink, Tape, doc_to_tape, nowrap, real_length, tape_to_doc};

/// The layout has no event for a block in the middle of a line. These marks of
/// zero width show `place_rows` where the lines of a table row start.
const ROW_MARK: char = '\u{fdd0}';
const ROW_START: char = '\u{fdd1}';
const ROW_LINE: char = '\u{fdd2}';

/// An event that waits for the next text, because [`Out::chomp`] can drop it.
#[derive(Clone, Copy, PartialEq)]
enum Waiting {
    Space,
    Cr,
    NewLine,
    Blank,
    Open(usize),
    Close,
    MarkerSpace,
}

pub(super) struct Out {
    sink: Sink,
    waiting: Vec<Waiting>,
    items: usize,
    texts: usize,
    has_row_marks: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Start {
    waiting: usize,
    items: usize,
    texts: usize,
}

pub(super) struct Outer {
    items: usize,
    texts: usize,
    waiting: Vec<Waiting>,
}

pub(super) struct Part {
    pub(super) tape: Tape,
    waiting: Vec<Waiting>,
}

impl Out {
    pub(super) fn new(sink: Sink) -> Self {
        Self {
            sink,
            waiting: Vec::new(),
            items: 0,
            texts: 0,
            has_row_marks: false,
        }
    }

    #[inline(never)]
    pub(super) fn start(&self) -> Start {
        Start {
            waiting: self.waiting.len(),
            items: self.items,
            texts: self.texts,
        }
    }

    pub(super) fn wrote_since(&self, start: Start) -> bool {
        self.items != start.items
    }

    pub(super) fn chomp(&mut self, start: Start) {
        if self.texts == start.texts {
            self.waiting.truncate(start.waiting);
            self.items = start.items;
        } else {
            // An indent that opened after the last text has only breaks.
            let mut opened = 0usize;
            self.waiting.retain(|item| {
                match item {
                    Waiting::Open(_) => opened += 1,
                    Waiting::Close if opened == 0 => return true,
                    Waiting::Close => opened -= 1,
                    _ => {}
                }
                false
            });
        }
    }

    fn flush(&mut self) {
        for item in self.waiting.drain(..) {
            match item {
                Waiting::Space => self.sink.space(),
                Waiting::Cr => self.sink.cr(),
                Waiting::NewLine => self.sink.newline(),
                Waiting::Blank => self.sink.blankline(),
                Waiting::Open(indent) => self.sink.open_nest(indent),
                Waiting::Close => self.sink.close(),
                Waiting::MarkerSpace => self.sink.text(" "),
            }
        }
    }

    fn wait(&mut self, item: Waiting) {
        self.waiting.push(item);
        self.items += 1;
    }

    pub(super) fn text(&mut self, text: &str) {
        let body = text.trim_end_matches('\n');
        if !body.is_empty() {
            self.flush();
            self.sink.text(body);
            self.items += 1;
            self.texts += 1;
        }
        for _ in body.len()..text.len() {
            self.wait(Waiting::NewLine);
        }
    }

    pub(super) fn at_line_start(&mut self, text: &str) {
        self.flush();
        self.sink.after_break(text);
        self.items += 1;
        self.texts += 1;
    }

    pub(super) fn space(&mut self) {
        self.wait(Waiting::Space);
    }

    pub(super) fn cr(&mut self) {
        self.wait(Waiting::Cr);
    }

    pub(super) fn blankline(&mut self) {
        self.wait(Waiting::Blank);
    }

    pub(super) fn marker(&mut self, marker: &str) {
        self.text(marker.trim_end_matches(' '));
        self.waiting.push(Waiting::MarkerSpace);
    }

    pub(super) fn end_marker(&mut self) {
        if self.waiting.last() == Some(&Waiting::MarkerSpace) {
            self.waiting.pop();
        }
    }

    pub(super) fn open(&mut self, indent: usize) {
        self.waiting.push(Waiting::Open(indent));
    }

    pub(super) fn close(&mut self) {
        if matches!(self.waiting.last(), Some(Waiting::Open(_))) {
            self.waiting.pop();
        } else {
            self.waiting.push(Waiting::Close);
        }
    }

    pub(super) fn begin(&mut self) -> Outer {
        self.sink.begin();
        Outer {
            items: self.items,
            texts: self.texts,
            waiting: std::mem::take(&mut self.waiting),
        }
    }

    pub(super) fn end(&mut self, outer: Outer) -> Part {
        self.items = outer.items;
        self.texts = outer.texts;
        Part {
            tape: self.sink.end(),
            waiting: std::mem::replace(&mut self.waiting, outer.waiting),
        }
    }

    pub(super) fn end_tape(&mut self, outer: Outer) -> Tape {
        self.flush();
        self.end(outer).tape
    }

    pub(super) fn end_text(&mut self, outer: Outer) -> String {
        let tape = self.end_tape(outer);
        let text = self.render(&tape);
        self.sink.recycle(tape);
        text
    }

    pub(super) fn render(&self, tape: &Tape) -> String {
        self.placed(tape.render(None))
    }

    pub(super) fn append(&mut self, part: Part) {
        if !part.tape.is_empty() {
            self.flush();
            self.sink.append(&part.tape);
            self.texts += 1;
        }
        self.items += 1;
        self.waiting.put_all(part.waiting);
        self.sink.recycle(part.tape);
    }

    #[inline(never)]
    pub(super) fn row_lines(&mut self, lines: &str) {
        self.has_row_marks = true;
        self.flush();
        for (index, line) in lines.lines().enumerate() {
            if index > 0 {
                self.sink.newline();
            }
            let mark = if index == 0 { ROW_START } else { ROW_LINE };
            self.sink
                .text_sized(&String::from_iter([ROW_MARK, mark]), 0);
            self.sink.text(line);
        }
        self.items += 1;
        self.texts += 1;
    }

    pub(super) fn finish(mut self) -> String {
        self.flush();
        let text = self.sink.finish().unwrap_or_default();
        if self.has_row_marks {
            place_rows(&text)
        } else {
            text
        }
    }

    pub(super) fn take_tape(&mut self) -> Tape {
        self.flush();
        std::mem::replace(&mut self.sink, Sink::recorder()).into_tape()
    }

    pub(super) fn placed(&self, text: String) -> String {
        if self.has_row_marks {
            place_rows(&text)
        } else {
            text
        }
    }
}

impl Part {
    pub(super) fn unwrapped(self) -> Self {
        let mut out = Out::new(Sink::recorder());
        out.append(self);
        let tape = out.take_tape();
        Self {
            tape: doc_to_tape(&nowrap(tape_to_doc(&tape))).unwrap_or(tape),
            waiting: Vec::new(),
        }
    }
}

fn place_rows(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        let mut width = 0;
        while let Some((before, after)) = rest.split_once(ROW_MARK) {
            out.push_str(before);
            width += real_length(before);
            rest = after;
            if let Some(after) = rest.strip_prefix(ROW_START) {
                column = width;
                rest = after;
            } else if let Some(after) = rest.strip_prefix(ROW_LINE) {
                out.extend(std::iter::repeat_n(' ', column.saturating_sub(width)));
                rest = after;
            } else {
                out.push(ROW_MARK);
            }
        }
        out.push_str(rest);
    }
    out
}
