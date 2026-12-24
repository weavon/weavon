//! The output of the writer: a layout sink that holds back the breaks whose
//! form the next text can still change.

use weavon_ast::Inline;
use weavon_layout::sink::TapeEvent;
use weavon_layout::{Doc, Sink, Tape, doc_to_tape};

use crate::escape::{Escapes, is_interrupting_marker};
use crate::inlines::would_make_image;

enum Held {
    /// A breakable space in the inline list at nesting level `level`. A
    /// `frozen` space cannot break.
    Space {
        level: usize,
        frozen: bool,
    },
    /// A text after a space that would start a list item or a quote at the
    /// start of a line.
    Marker(String),
    Cr,
    NewLine,
    Blank(usize),
    Nest(usize),
    Prefix(String),
    Close,
}

#[derive(Clone, Copy)]
pub(crate) struct Mark {
    count: usize,
    released: usize,
    held: usize,
}

pub(crate) struct Outer {
    held: Vec<Held>,
    count: usize,
    inline_level: usize,
    nowrap: bool,
}

pub(crate) struct Out {
    sink: Sink,
    held: Vec<Held>,
    /// Changes with each text and each break, but not with the break of
    /// [`Out::begin_gap`].
    count: usize,
    /// The number of times that the held events went to the sink.
    released: usize,
    /// The number of open inline lists.
    inline_level: usize,
    pub nowrap: bool,
    /// The number of enclosing list items.
    pub list_level: usize,
    /// The number of tape events that this output took in again.
    #[cfg(test)]
    pub replayed: usize,
}

impl Out {
    pub(crate) fn new(sink: Sink) -> Self {
        Out {
            sink,
            held: Vec::new(),
            count: 0,
            released: 0,
            inline_level: 0,
            nowrap: false,
            list_level: 0,
            #[cfg(test)]
            replayed: 0,
        }
    }

    pub(crate) fn finish(mut self) -> String {
        self.release();
        self.sink.finish().unwrap_or_default()
    }

    pub(crate) fn into_tape(mut self) -> Tape {
        self.release();
        self.sink.into_tape()
    }

    fn release(&mut self) {
        match self.held.as_slice() {
            [] => {}
            [Held::Space { frozen: false, .. }] => {
                self.released += 1;
                self.held.clear();
                self.sink.space();
            }
            _ => self.release_held(),
        }
    }

    fn release_held(&mut self) {
        self.released += 1;
        let mut held = std::mem::take(&mut self.held);
        freeze(&mut held);
        for event in held.drain(..) {
            match event {
                Held::Space { frozen: false, .. } => self.sink.space(),
                Held::Space { frozen: true, .. } => self.sink.text(" "),
                Held::Marker(text) => self.sink.text(&text),
                Held::Cr => self.sink.cr(),
                Held::NewLine => self.sink.newline(),
                Held::Blank(lines) => self.sink.blanklines(lines),
                Held::Nest(indent) => self.sink.open_nest(indent),
                Held::Prefix(prefix) => self.sink.open_prefix(&prefix),
                Held::Close => self.sink.close(),
            }
        }
        self.held = held;
    }

    fn hold(&mut self, event: Held) {
        self.count += 1;
        self.held.push(event);
    }

    /// Holds `text` when it is a marker after a space. Otherwise the held
    /// events go to the sink.
    fn hold_marker(&mut self, text: &str) -> bool {
        self.count += 1;
        if matches!(self.held.last(), Some(Held::Space { level: 1.., .. }))
            && is_interrupting_marker(text, self.list_level > 0)
            && !text.contains('\n')
        {
            self.held.push(Held::Marker(text.to_owned()));
            return true;
        }
        self.release();
        false
    }

    /// Adds literal text. Each newline in the text is a forced line break.
    pub(crate) fn text(&mut self, text: &str) {
        let body = text.trim_end_matches('\n');
        if !body.is_empty() && !self.hold_marker(body) {
            self.sink.text(body);
        }
        for _ in body.len()..text.len() {
            self.hold(Held::NewLine);
        }
    }

    /// Adds the joined parts, which end without a newline and are not a
    /// marker, as one text.
    pub(crate) fn parts(&mut self, parts: &[&str]) {
        self.count += 1;
        self.release();
        self.sink.text_parts(parts);
    }

    /// Adds text without newlines with the given width. An empty text with
    /// a width still moves the column.
    pub(crate) fn text_sized(&mut self, text: &str, width: usize) {
        if !self.hold_marker(text) {
            self.sink.text_sized(text, width);
        }
    }

    /// Adds a space that is breakable unless `nowrap` is set.
    pub(crate) fn space(&mut self) {
        if self.nowrap {
            self.text(" ");
        } else {
            self.hold(Held::Space {
                level: self.inline_level,
                frozen: false,
            });
        }
    }

    /// Adds a line break that has no effect at the start of a line.
    pub(crate) fn cr(&mut self) {
        self.hold(Held::Cr);
    }

    pub(crate) fn newline(&mut self) {
        self.hold(Held::NewLine);
    }

    pub(crate) fn blankline(&mut self) {
        self.blanklines(1);
    }

    pub(crate) fn blanklines(&mut self, lines: usize) {
        self.hold(Held::Blank(lines));
    }

    pub(crate) fn open_nest(&mut self, indent: usize) {
        if self.held.is_empty() {
            self.sink.open_nest(indent);
        } else {
            self.held.push(Held::Nest(indent));
        }
    }

    pub(crate) fn open_prefix(&mut self, prefix: &str) {
        if self.held.is_empty() {
            self.sink.open_prefix(prefix);
        } else {
            self.held.push(Held::Prefix(prefix.to_owned()));
        }
    }

    pub(crate) fn close(&mut self) {
        if self.held.is_empty() {
            self.sink.close();
        } else {
            self.held.push(Held::Close);
        }
    }

    pub(crate) fn open_inlines(&mut self) {
        self.inline_level += 1;
    }

    pub(crate) fn close_inlines(&mut self) {
        self.inline_level -= 1;
        if let [.., Held::Space { level, .. }] | [.., Held::Space { level, .. }, Held::Marker(_)] =
            self.held.as_mut_slice()
        {
            *level = self.inline_level.min(*level);
        }
    }

    /// Writes the plain words at the start of `inlines` and returns the number
    /// of inlines that it wrote.
    pub(crate) fn words(
        &mut self,
        inlines: &[Inline],
        escapes: &Escapes,
        soft_break_is_space: bool,
    ) -> usize {
        let in_list = self.list_level > 0;
        let word_at = |index: usize| match inlines.get(index) {
            Some(Inline::Str(text))
                if escapes.is_plain_word(text)
                    && !is_interrupting_marker(text, in_list)
                    && !would_make_image(text, inlines.get(index + 1)) =>
            {
                Some(text.as_str())
            }
            _ => None,
        };
        if self.nowrap {
            return 0;
        }
        let Some(mut word) = word_at(0) else {
            return 0;
        };
        self.release();
        let word_after_space = |index: usize| match inlines.get(index) {
            Some(Inline::Space) => word_at(index + 1),
            Some(Inline::SoftBreak) if soft_break_is_space => word_at(index + 1),
            _ => None,
        };
        let mut index = 0;
        'words: loop {
            let Some(mut line) = self.sink.try_fast_line() else {
                let Some(next) = word_after_space(index + 1) else {
                    self.sink.text_sized(word, word.len());
                    index += 1;
                    break;
                };
                self.sink.text_sized_space(word, word.len());
                index += 2;
                word = next;
                continue;
            };
            while let Some(next) = word_after_space(index + 1) {
                if !line.write_word_space(word) {
                    break 'words;
                }
                index += 2;
                word = next;
            }
            index += usize::from(line.write_word_no_space(word));
            break;
        }
        self.count += index;
        index
    }

    /// Starts a recording: the events up to the matching [`Out::end`] go to
    /// a tape.
    pub(crate) fn begin(&mut self) -> Outer {
        self.sink.begin();
        Outer {
            held: std::mem::take(&mut self.held),
            count: self.count,
            inline_level: std::mem::take(&mut self.inline_level),
            nowrap: std::mem::take(&mut self.nowrap),
        }
    }

    pub(crate) fn end(&mut self, outer: Outer) -> Tape {
        self.release();
        self.held = outer.held;
        self.count = outer.count;
        self.inline_level = outer.inline_level;
        self.nowrap = outer.nowrap;
        self.sink.end()
    }

    pub(crate) fn append(&mut self, tape: &Tape) {
        tape.for_each_event(|event| self.event(event));
    }

    /// Adds the events of `tape` without the breaks at its end.
    pub(crate) fn append_before_end_breaks(&mut self, tape: &Tape) {
        let (start, end) = text_range(tape);
        if start == end {
            return;
        }
        let mut index = 0;
        tape.for_each_event(|event| {
            if index < end {
                self.event(event);
            }
            index += 1;
        });
    }

    /// Adds the events of `tape` with `open` and `close` around the events
    /// between its outer breaks.
    pub(crate) fn append_enclosed(&mut self, tape: &Tape, open: &str, close: &str) {
        let (start, end) = text_range(tape);
        let mut index = 0;
        tape.for_each_event(|event| {
            if index == start {
                self.text(open);
            }
            if index == end {
                self.text(close);
            }
            self.event(event);
            index += 1;
        });
        if index == start {
            self.text(open);
        }
        if index == end {
            self.text(close);
        }
    }

    fn event(&mut self, event: TapeEvent<'_>) {
        #[cfg(test)]
        {
            self.replayed += 1;
        }
        match event {
            TapeEvent::Text(text, width) => {
                self.text_sized(text, usize::try_from(width).unwrap_or(0));
            }
            TapeEvent::Space => self.space(),
            TapeEvent::Cr => self.cr(),
            TapeEvent::NewLine => self.newline(),
            TapeEvent::Blank(lines) => self.blanklines(lines),
            TapeEvent::Prefix(prefix) => self.open_prefix(prefix),
            TapeEvent::Flush => {
                self.release();
                self.sink.open_flush();
            }
            TapeEvent::AfterBreak(text) => {
                self.count += 1;
                self.release();
                self.sink.after_break(text);
            }
            TapeEvent::Close => self.close(),
        }
    }

    /// Adds a document. A document with a layout block has its lines first.
    pub(crate) fn doc(&mut self, doc: &Doc) {
        match doc_to_tape(doc) {
            Some(tape) => self.append(&tape),
            None => self.text(&doc.render(None)),
        }
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            count: self.count,
            released: self.released,
            held: self.held.len(),
        }
    }

    pub(crate) fn wrote_since(&self, mark: Mark) -> bool {
        self.count != mark.count
    }

    /// Holds a break that [`Out::end_gap`] removes when nothing follows it.
    pub(crate) fn begin_gap(&mut self, blank: bool) -> Mark {
        let mark = self.mark();
        self.held
            .push(if blank { Held::Blank(1) } else { Held::Cr });
        mark
    }

    pub(crate) fn end_gap(&mut self, gap: Mark) {
        if !self.wrote_since(gap) {
            self.held.truncate(gap.held);
        }
    }

    /// Removes the spaces and the breaks at the end of the content after
    /// `mark`.
    pub(crate) fn chomp(&mut self, mark: Mark) {
        let start = if self.released == mark.released {
            mark.held
        } else {
            0
        };
        freeze(&mut self.held);
        let mut index = self.held.len();
        while index > start {
            index -= 1;
            match self.held.get(index) {
                Some(Held::Close) => {}
                Some(Held::Space { .. } | Held::Cr | Held::NewLine | Held::Blank(_)) => {
                    self.held.remove(index);
                }
                _ => break,
            }
        }
    }
}

/// Returns the number of breaks at the start of `tape` and the index of the
/// first event of the breaks at its end.
fn text_range(tape: &Tape) -> (usize, usize) {
    let (mut start, mut end, mut index) = (None, 0, 0);
    tape.for_each_event(|event| {
        index += 1;
        if !matches!(
            event,
            TapeEvent::Space | TapeEvent::Cr | TapeEvent::NewLine | TapeEvent::Blank(_)
        ) {
            start.get_or_insert(index - 1);
            end = index;
        }
    });
    let start = start.unwrap_or(index);
    (start, end.max(start))
}

/// Makes the space before a marker unbreakable when a space follows the
/// marker, as Pandoc does. A space that an inner list made unbreakable does
/// not count for an outer list.
fn freeze(held: &mut [Held]) {
    for index in (0..held.len().saturating_sub(2)).rev() {
        if let [
            Held::Space { level, frozen },
            Held::Marker(_),
            Held::Space {
                level: next_level,
                frozen: next_frozen,
            },
        ] = &mut held[index..index + 3]
        {
            *frozen = *level > 0 && !(*next_frozen && next_level > level);
        }
    }
}
