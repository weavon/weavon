use super::*;
use weavon_core::shared::text_from;

impl<'s> Inl<'_, 's> {
    #[inline(always)]
    pub fn trailing_attr(&mut self, extension: Extension) -> Option<Attr> {
        if !self.ext(extension) || self.cur_byte() != Some(b'{') {
            return None;
        }
        let (attr, end) = self.attrs_at(self.i)?;
        self.i = end;
        Some(attr)
    }

    /// Parses an attribute block `{#id .class key=value}` that starts at
    /// `from`, and returns it with the position after the `}`. The parser
    /// reads the text in place; a quoted value ends at the next unescaped
    /// quote, which the cached search finds.
    #[inline]
    pub fn attrs_at(&mut self, from: usize) -> Option<(Attr, usize)> {
        (self.p.cold.inline_attrs_at)(self, from)
    }

    pub fn matching_bracket(&mut self, open: usize) -> Option<usize> {
        if !self.ix.tables.borrow().brackets_ready {
            (self.p.cold.inline_fill_brackets)(self);
        }
        let close = *self.ix.tables.borrow().brackets.get(open)?;
        self.inside(close)
    }

    /// Fast bounded scan for a simple `[...]` starting at `open` (known to be
    /// outside code/math/HTML) before materializing the full bracket table.
    pub(super) fn fast_simple_bracket_close(&self, open: usize) -> Option<usize> {
        let bytes = self.s.bytes();
        let limit = (open + 1 + 96).min(self.s.hi);
        let mut k = open + 1;
        while k < limit {
            match bytes[k] {
                b']' => return Some(k),
                b'\\' | b'`' | b'<' | b'$' | b'[' => return None,
                _ => k += 1,
            }
        }
        None
    }

    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn bracket(&mut self, image: bool, out: &mut Vec<Inline>) -> bool {
        let open = if image { self.i + 1 } else { self.i };
        let close = if !self.ix.tables.borrow().brackets_ready
            && let Some(c) = self.fast_simple_bracket_close(open)
        {
            c
        } else if let Some(c) = self.matching_bracket(open) {
            c
        } else {
            let crosses = self
                .ix
                .tables
                .borrow()
                .brackets
                .get(open)
                .copied()
                .is_some_and(|k| k != u32::MAX);
            self.note_crossing(crosses);
            return false;
        };
        // Inside a link, a bracket can only be a note, a citation or a wiki
        // link. Without a copy of each label, nested brackets stay linear.
        if self.in_link
            && !image
            && self.s.byte(close + 1) != Some(b'{')
            && !matches!(self.s.byte(open + 1), Some(b'^' | b'['))
            && if close - open <= 128 {
                !self.slice(open + 1, close).as_bytes().contains(&b'@')
            } else {
                self.find(Find::Char('@'), open + 1)
                    .is_none_or(|at| at > close)
            }
        {
            return false;
        }
        if !image && self.ext(Extension::Footnotes) && self.s.byte(open + 1) == Some(b'^') {
            match self.note_bracket(open, close, out) {
                NoteBracket::Read => return true,
                NoteBracket::Rejected => return false,
                NoteBracket::NotNote => {}
            }
        }
        if image && self.ext(Extension::Footnotes) && self.s.byte(open + 1) == Some(b'^') {
            return false;
        }
        let after = self.s.byte(close + 1);
        if after == Some(b'(') && self.inline_link(image, open, close, out) {
            return true;
        }
        if !image
            && after == Some(b'{')
            && self.ext(Extension::BracketedSpans)
            && let Some((attr, end)) = self.attrs_at(close + 1)
        {
            let inline = (self.p.cold.inline_bracketed_span)(self, attr, open + 1..close);
            self.i = end;
            out.push(inline);
            return true;
        }
        if image
            && after == Some(b'{')
            && self.ext(Extension::LinkAttributes)
            && let Some((_, end)) = self.attrs_at(close + 1)
        {
            self.count_label_notes(open);
            out.push(Inline::Str("!".into()));
            self.bracket_text(open + 1..close, out);
            self.i = end;
            return true;
        }
        if (self.ext(Extension::WikilinksTitleAfterPipe)
            || self.ext(Extension::WikilinksTitleBeforePipe))
            && (!self.in_link || image)
            && close > open + 2
            && self.s.byte(open + 1) == Some(b'[')
            && self.s.byte(close - 1) == Some(b']')
        {
            self.wikilink_bracket(image, open, close, out);
            return true;
        }
        if self.reference_link(image, open, close, out) {
            return true;
        }
        if !image
            && self.ext(Extension::Citations)
            && if close - open <= 128 {
                self.slice(open + 1, close).as_bytes().contains(&b'@')
            } else {
                self.find(Find::Char('@'), open + 1)
                    .is_some_and(|at| at < close)
            }
            // Oracle: `[@a]` is a citation group in `![@a][b]`, but not in `[@a][b]`.
            && (after == Some(b'[') && self.prev() == Some('!') && !self.escaped(self.i - 1)
                || !self.bracket_continues(close))
            && let Some(group) = self.cite_group(open, close, false)
        {
            let fallback = raw_content(self.slice(open, close + 1));
            self.i = close + 1;
            self.word_end = (self.i, false);
            out.push(Inline::cite(group.cites, fallback));
            return true;
        }
        if self.drops_cite_group() {
            self.i = close + 1;
            return true;
        }
        if image || self.in_link {
            return false;
        }
        self.plain_bracket(open, close, out);
        true
    }

    #[inline]
    fn note_bracket(&mut self, open: usize, close: usize, out: &mut Vec<Inline>) -> NoteBracket {
        let key_str = self.slice(open + 2, close);
        if self.p.in_note {
            if self.p.known().notes.contains(key_str) {
                self.p.used_notes.push(text_from(key_str));
            }
            return NoteBracket::Rejected;
        }
        let found = self.p.known().notes.get(key_str).map(|(body, bytes)| {
            let plain = match body {
                crate::block::NoteBody::PlainLine(src, start, end) => {
                    Some((std::sync::Arc::clone(src), *start, *end))
                }
                crate::block::NoteBody::Blocks(_) => None,
            };
            (plain, *bytes)
        });
        if let Some((plain, bytes)) = found {
            self.i = close + 1;
            self.p.used_notes.push(Text::new(key_str));
            if self.p.counting {
                self.p.note_number += 1;
                return NoteBracket::Read;
            }
            if self.p.charge_expansion(bytes) {
                if let Some((src, start, end)) = plain {
                    self.p.note_number += 1;
                    let text = src.get(start..end).unwrap_or("");
                    let saved_depth = self.p.depth;
                    self.p.depth = self.depth;
                    let inlines = self.p.parse_inlines(text);
                    self.p.depth = saved_depth;
                    out.push(Inline::Note(vec![Block::Para(inlines)]));
                } else if let Some((crate::block::NoteBody::Blocks(blocks), _)) =
                    self.p.known().notes.get(key_str)
                {
                    let blocks = blocks.clone();
                    let note = self.note(blocks);
                    out.push(note);
                }
            }
            return NoteBracket::Read;
        }
        // A reference to a note with no definition is text, and it
        // takes a note number.
        let valid_missing = !key_str.is_empty()
            && !key_str.contains(|c: char| c.is_whitespace() || matches!(c, '^' | '[' | ']'));
        if valid_missing {
            let mut text = Text::with_capacity(key_str.len() + 3);
            text.push_str("[^");
            text.push_str(key_str);
            text.push(']');
            self.i = close + 1;
            self.word_end = (self.i, false);
            self.p.note_number += 1;
            out.push(Inline::Str(text));
            return NoteBracket::Read;
        }
        NoteBracket::NotNote
    }

    #[inline]
    fn wikilink_bracket(&mut self, image: bool, open: usize, close: usize, out: &mut Vec<Inline>) {
        let inner = self.slice(open + 2, close - 1);
        let (url, title) = match inner.split_once('|') {
            Some((a, b)) if self.ext(Extension::WikilinksTitleAfterPipe) => (a, b),
            Some((a, b)) => (b, a),
            None => (inner, inner),
        };
        self.i = close + 1;
        let text = self.sub(title.trim_matches(SPACE), true);
        let attr = Attr::new("", vec!["wikilink".into()], vec![]);
        let target = Target::new(url.trim_matches(SPACE), "");
        out.push(if image {
            Inline::image(attr, text, target)
        } else {
            Inline::link(attr, text, target)
        });
    }

    /// A bracket that is not a link keeps its brackets, and its content
    /// is parsed on its own, so that a delimiter inside cannot close an
    /// emphasis outside. The label of a reference link with no definition
    /// is text in the same way, so that `[a][b](u)` has no link.
    #[inline]
    fn plain_bracket(&mut self, open: usize, close: usize, out: &mut Vec<Inline>) {
        self.bracket_text(open + 1..close, out);
        let mut last = close;
        // An empty second label stays for the next parse when the empty
        // reference exists: `[a][]` is the text `[a]` and a link.
        let second = self
            .second_label(close)
            .filter(|&(start, end)| end > start + 1 || !self.p.known().refs.contains(""));
        if let Some((start, label_end)) = second {
            if start > close + 1
                && !self
                    .s
                    .slice(close + 1..start)
                    .is_some_and(|sl| sl.contains('\n'))
            {
                out.push(Inline::Space);
            }
            self.bracket_text(start + 1..label_end, out);
            last = label_end;
        }
        // With link attributes, a reference link with no definition keeps
        // its text and loses its attributes; a single bracket only when
        // bracketed spans are off.
        let end = if self.s.byte(last + 1) == Some(b'{')
            && self.ext(Extension::LinkAttributes)
            && (second.is_some() || !self.ext(Extension::BracketedSpans))
        {
            self.attrs_at(last + 1).map(|(_, end)| end)
        } else {
            None
        };
        self.i = end.unwrap_or(last + 1);
    }

    pub fn window(&self, range: Range<usize>) -> Slice<'s> {
        Slice {
            all: self.s.all,
            lo: range.start,
            hi: range.end,
        }
    }

    pub fn shared_index(&mut self) -> Index {
        let memo = self.p.memo_buffers.pop().unwrap_or_default();
        Index {
            tables: Rc::clone(&self.ix.tables),
            memo,
        }
    }

    /// Parses the window `range` of this buffer as a separate text.
    pub fn sub_window(&mut self, range: Range<usize>, in_link: bool, kind: Window) -> Vec<Inline> {
        crate::step(1);
        if matches!(kind, Window::Label | Window::Text)
            && self.depth < self.p.max_depth
            && !self.p.has_spans
            && let Some(text) = self.s.slice(range.clone())
            && let Some(fast) = self.p.try_parse_plain_inlines(text)
        {
            return fast;
        }
        let window = self.window(range);
        let ix = self.shared_index();
        self.p
            .parse_window(window, ix, in_link || self.in_link, kind, self.depth)
    }

    pub fn sub(&mut self, text: &str, in_link: bool) -> Vec<Inline> {
        self.p
            .parse_inlines_in(text, in_link || self.in_link, self.depth, true)
    }
}

enum NoteBracket {
    Read,
    Rejected,
    NotNote,
}
