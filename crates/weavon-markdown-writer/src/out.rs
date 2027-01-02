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

impl Held {
    fn is_break(&self) -> bool {
        matches!(
            self,
            Held::Space { frozen: false, .. } | Held::Cr | Held::NewLine | Held::Blank(_)
        )
    }
}

/// The work between two checks of the limits, in bytes of text.
const CHECK_WORK: usize = 1 << 16;
/// The work of a block, an inline or a list without its text.
const STEP_WORK: usize = 64;
/// The largest index of an inline that [`Out::words`] writes.
const MAX_WORD_INDEX: usize = 2_048;
/// The room of the sink over the output limit. The sink also counts the
/// prefixes of its open levels, and [`Out::finish`] compares the exact size.
const PREFIX_ROOM: usize = 1 << 20;

/// The opening delimiter of [`Out::begin_delimited`] while it waits for the
/// first event that is not a break.
#[derive(Clone, Copy)]
struct Open {
    /// The number of events that were held before the delimiter.
    index: usize,
    text: &'static str,
}

#[derive(Clone, Copy)]
pub(crate) struct Mark {
    count: usize,
    released: usize,
    held: usize,
}

pub(crate) struct Outer {
    held: Vec<Held>,
    opens: Vec<Open>,
    only_breaks: bool,
    room: usize,
    count: usize,
    inline_level: usize,
    nowrap: bool,
}

pub(crate) struct Out {
    sink: Sink,
    held: Vec<Held>,
    opens: Vec<Open>,
    /// `false` when `held` can have an event that is not a break.
    only_breaks: bool,
    limit: usize,
    /// One more than the bytes of text without breaks that the output, or the
    /// open recording, can still take.
    room: usize,
    /// The work up to the next check of the limits.
    work_left: usize,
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
    /// Makes an output with lines of `width` characters and at most `limit`
    /// bytes.
    pub(crate) fn new(width: Option<usize>, limit: usize) -> Self {
        Out {
            sink: Sink::new(width, limit.saturating_add(PREFIX_ROOM)),
            held: Vec::new(),
            opens: Vec::new(),
            only_breaks: true,
            limit,
            room: limit.saturating_add(1),
            work_left: 0,
            count: 0,
            released: 0,
            inline_level: 0,
            nowrap: false,
            list_level: 0,
            #[cfg(test)]
            replayed: 0,
        }
    }

    /// Returns the text, or `None` when it is larger than the limit.
    pub(crate) fn finish(mut self) -> Option<String> {
        self.release();
        self.sink.finish().filter(|text| text.len() <= self.limit)
    }

    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    /// The largest size in bytes of the text that the writer keeps outside
    /// the output. A template has the same limit for its work.
    pub(crate) fn work_limit(&self) -> usize {
        self.limit.saturating_mul(4)
    }

    pub(crate) fn exceeded(&self) -> bool {
        self.room == 0
    }

    /// Counts one step of the writer. Returns `true` when the writer must
    /// check the limits.
    #[inline(always)]
    pub(crate) fn step(&mut self) -> bool {
        self.work_left = self.work_left.saturating_sub(STEP_WORK);
        self.work_left == 0 || self.room == 0
    }

    pub(crate) fn restart_work(&mut self) {
        self.work_left = CHECK_WORK;
    }

    #[inline(always)]
    fn take_room(&mut self, bytes: usize) {
        self.work_left = self.work_left.saturating_sub(bytes);
        self.room = self.room.saturating_sub(bytes);
    }

    #[cfg_attr(weavon_dist, optimize(speed))]
    fn release(&mut self) {
        match self.held.as_slice() {
            [] if self.opens.is_empty() => {}
            [Held::Space { frozen: false, .. }] if self.opens.is_empty() => {
                self.released += 1;
                self.held.clear();
                self.sink.space();
            }
            _ => self.release_held(),
        }
    }

    fn release_held(&mut self) {
        self.released += 1;
        self.only_breaks = true;
        self.take_room(self.opens.iter().map(|open| open.text.len()).sum());
        let mut held = std::mem::take(&mut self.held);
        freeze(&mut held);
        let mut opens = self.opens.drain(..).peekable();
        for (index, event) in held.drain(..).enumerate() {
            if !event.is_break() {
                while let Some(open) = opens.next_if(|open| open.index <= index) {
                    self.sink.text(open.text);
                }
            }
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
        for open in opens {
            self.sink.text(open.text);
        }
        self.held = held;
    }

    fn hold(&mut self, event: Held) {
        self.count += 1;
        self.held.push(event);
    }

    /// Holds an event that is not a break.
    fn hold_content(&mut self, event: Held) {
        self.only_breaks = false;
        self.held.push(event);
    }

    fn is_released(&self) -> bool {
        self.held.is_empty() && self.opens.is_empty()
    }

    /// Holds `text` when it is a marker after a space. Otherwise the held
    /// events go to the sink.
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn hold_marker(&mut self, text: &str) -> bool {
        self.count += 1;
        self.take_room(text.len());
        let after_open = self
            .opens
            .last()
            .is_some_and(|open| open.index == self.held.len());
        if !after_open
            && matches!(self.held.last(), Some(Held::Space { level: 1.., .. }))
            && is_interrupting_marker(text, self.list_level > 0)
            && !text.contains('\n')
        {
            self.hold_content(Held::Marker(text.to_owned()));
            return true;
        }
        self.release();
        false
    }

    /// Adds literal text. Each newline in the text is a forced line break.
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub(crate) fn text(&mut self, mut text: &str) {
        if !self.opens.is_empty() {
            while let Some(rest) = text.strip_prefix('\n') {
                self.hold(Held::NewLine);
                text = rest;
            }
        }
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
        self.take_room(parts.iter().map(|part| part.len()).sum());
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
        if self.is_released() {
            self.sink.open_nest(indent);
        } else {
            self.hold_content(Held::Nest(indent));
        }
    }

    pub(crate) fn open_prefix(&mut self, prefix: &str) {
        if self.is_released() {
            self.sink.open_prefix(prefix);
        } else {
            self.hold_content(Held::Prefix(prefix.to_owned()));
        }
    }

    pub(crate) fn close(&mut self) {
        if self.is_released() {
            self.sink.close();
        } else {
            self.hold_content(Held::Close);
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
    #[cfg_attr(weavon_dist, optimize(speed))]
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
            _ if index > MAX_WORD_INDEX => None,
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
        self.take_room(index);
        index
    }

    /// Starts a recording: the events up to the matching [`Out::end`] go to
    /// a tape.
    pub(crate) fn begin(&mut self) -> Outer {
        let room = self.room;
        if !self.sink.is_recording() {
            self.room = self.work_limit().saturating_add(1);
        }
        self.sink.begin();
        Outer {
            held: std::mem::take(&mut self.held),
            opens: std::mem::take(&mut self.opens),
            only_breaks: std::mem::replace(&mut self.only_breaks, true),
            room,
            count: self.count,
            inline_level: std::mem::take(&mut self.inline_level),
            nowrap: std::mem::take(&mut self.nowrap),
        }
    }

    pub(crate) fn end(&mut self, outer: Outer) -> Tape {
        self.release();
        self.held = outer.held;
        self.opens = outer.opens;
        self.only_breaks = outer.only_breaks;
        self.room = outer.room;
        self.count = outer.count;
        self.inline_level = outer.inline_level;
        self.nowrap = outer.nowrap;
        self.sink.end()
    }

    pub(crate) fn append(&mut self, tape: &Tape) {
        tape.for_each_event(|event| self.event(event));
    }

    /// Adds the events of `tape` as they are.
    pub(crate) fn append_layout(&mut self, tape: &Tape) {
        self.release();
        self.take_room(tape.text_len());
        self.sink.append(tape);
    }

    /// Adds the events of `tape` without the breaks at its end.
    pub(crate) fn append_before_end_breaks(&mut self, tape: &Tape) {
        let (mut end, mut index) = (0, 0);
        tape.for_each_event(|event| {
            index += 1;
            if !matches!(
                event,
                TapeEvent::Space | TapeEvent::Cr | TapeEvent::NewLine | TapeEvent::Blank(_)
            ) {
                end = index;
            }
        });
        index = 0;
        tape.for_each_event(|event| {
            if index < end {
                self.event(event);
            }
            index += 1;
        });
    }

    /// Starts content in delimiters. The breaks at the start of the content
    /// go before `open`. Returns the argument for [`Out::end_delimited`].
    pub(crate) fn begin_delimited(&mut self, open: &'static str) -> usize {
        self.opens.push(Open {
            index: self.held.len(),
            text: open,
        });
        self.opens.len() - 1
    }

    /// Ends the content in delimiters. The breaks at the end of the content
    /// go after `close`. Content of breaks alone goes before both delimiters.
    pub(crate) fn end_delimited(&mut self, index: usize, close: &str) {
        let waiting = self.opens.get(index).copied();
        if waiting.is_none() && self.only_breaks {
            self.count += 1;
            self.take_room(close.len());
            self.sink.text(close);
            return;
        }
        freeze(&mut self.held);
        let content = self.held.iter().rposition(|event| !event.is_break());
        let end = content.map_or(0, |last| last + 1);
        if let Some(open) = waiting
            && end <= open.index
        {
            self.opens.truncate(index);
            self.text(open.text);
            self.text(close);
            return;
        }
        let breaks = self.held.split_off(end);
        self.text(close);
        self.held.extend(breaks);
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
                self.count += 1;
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

    /// Removes a line break at the end, outside each indent and prefix. An
    /// indent or a prefix without content does not count.
    pub(crate) fn remove_final_newline(&mut self) {
        let mut closed = 0usize;
        for index in (0..self.held.len()).rev() {
            match self.held.get(index) {
                Some(Held::Close) => closed += 1,
                Some(Held::Nest(_) | Held::Prefix(_)) if closed > 0 => closed -= 1,
                Some(Held::Cr | Held::NewLine) if closed == 0 => {
                    self.held.remove(index);
                    return;
                }
                _ => return,
            }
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

#[cfg(test)]
mod tests {
    use super::{Out, TapeEvent};

    #[test]
    fn a_flush_that_releases_a_gap_is_output() {
        let mut out = Out::new(None, usize::MAX);
        out.text("a");
        let gap = out.begin_gap(true);
        out.event(TapeEvent::Flush);
        assert!(out.wrote_since(gap));
    }
}
