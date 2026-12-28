use super::*;
use weavon_core::shared::is_haskell_alphanum;

impl<'a, 's> ColdInl<'_, 'a, 's> {
    pub(crate) fn caret(&mut self, out: &mut Vec<Inline>) -> bool {
        if self.s.byte(self.i + 1) == Some(b'[') && self.ext(Extension::InlineNotes) {
            let open = self.i + 1;
            let Some(close) = self.matching_bracket(open) else {
                return false;
            };
            let after = self.s.byte(close + 1);
            if after == Some(b'(') && self.paren_close(close + 1).is_some()
                || after == Some(b'{')
                    && self.ext(Extension::BracketedSpans)
                    && self.attrs_at(close + 1).is_some()
            {
                return self.long_script('^', Inline::Superscript, out);
            }
            let start = self.i + 2;
            self.i = close + 1;
            self.p.note_number += 1;
            let saved_in_note = std::mem::replace(&mut self.p.in_note, true);
            let inner = self.sub_window(start..close, false, Window::Content);
            self.p.in_note = saved_in_note;
            if !self.p.counting {
                out.push(Inline::Note(vec![Block::Para(inner)]));
            }
            return true;
        }
        if self.ext(Extension::Superscript) && self.long_script('^', Inline::Superscript, out) {
            return true;
        }
        self.short_script(Inline::Superscript, out)
    }

    pub(super) fn delimited(
        &mut self,
        n: usize,
        stop: Stop,
        make: fn(Vec<Inline>) -> Inline,
        out: &mut Vec<Inline>,
    ) -> bool {
        let start = self.i;
        let closer = match stop {
            Stop::Strikeout => Find::DoubleTilde,
            _ => Find::DoubleEquals,
        };
        if self.failed_before(start, Construct::Opener(stop))
            || self.find(closer, start + n).is_none()
        {
            return false;
        }
        self.i += n;
        if is_space(self.cur()) {
            self.i = start;
            return false;
        }
        let contents = self.seq_closing(stop);
        if let Some(mut contents) = contents
            && !contents.is_empty()
            && !matches!(contents.last(), Some(Inline::Space))
        {
            self.i += n;
            if stop == Stop::Strikeout {
                contents = trim_inlines(contents);
            }
            out.push(make(merge(contents)));
            return true;
        }
        self.i = start;
        self.remember_failure(start, Construct::Opener(stop));
        false
    }

    pub(crate) fn tilde(&mut self, out: &mut Vec<Inline>) -> bool {
        if self.starts_with("~~")
            && self.ext(Extension::Strikeout)
            && self.peek(2) != Some('~')
            && self.delimited(2, Stop::Strikeout, Inline::Strikeout, out)
        {
            return true;
        }
        if self.ext(Extension::Subscript) && self.long_script('~', Inline::Subscript, out) {
            return true;
        }
        self.short_script(Inline::Subscript, out)
    }

    fn script_end(&mut self, mut from: usize, delimiter: char) -> Option<usize> {
        loop {
            let end = self.find(Find::Unescaped(delimiter), from)?;
            let boundary = self
                .find(Find::ScriptSpace, from)
                .map_or(end, |space| space.min(end));
            if self.ext(Extension::BracketedSpans) {
                let mut next = from;
                while let Some(open) = self
                    .find(Find::Unescaped('['), next)
                    .filter(|&at| at < boundary)
                {
                    next = open + 1;
                    if open > 0 && self.s.byte(open - 1) == Some(b'!') && !self.escaped(open - 1) {
                        continue;
                    }
                    if let Some(close) = self.matching_bracket(open)
                        && close + 1 < boundary
                        && let Some((_, after)) = self.attrs_at(close + 1)
                        && boundary < after
                    {
                        from = after;
                        break;
                    }
                }
                if from > boundary {
                    continue;
                }
            }
            return (boundary == end).then_some(end);
        }
    }

    fn long_script(
        &mut self,
        delimiter: char,
        make: fn(Vec<Inline>) -> Inline,
        out: &mut Vec<Inline>,
    ) -> bool {
        if delimiter == '^' && !self.ext(Extension::Superscript) {
            return false;
        }
        let start = self.i + 1;
        let Some(end) = self.script_end(start, delimiter) else {
            return false;
        };
        // Pandoc reads the escapes and the character references of the
        // contents first and parses the result again (oracle: `^\*a*^`
        // gives an emphasis, and `^\._b_^` keeps the underscores after
        // the full stop).
        let contents = match self.script_text(start, end) {
            Some(text) => {
                let window = Slice::full(&text);
                self.script_contents(window, Index::default())
            }
            None => {
                let window = self.window(start..end);
                let ix = self.shared_index();
                self.script_contents(window, ix)
            }
        };
        self.i = end + 1;
        out.push(make(contents));
        true
    }

    /// Parses the contents of a long script.
    fn script_contents(&mut self, window: Slice<'_>, ix: Index) -> Vec<Inline> {
        let in_link = self.in_link;
        let depth = self.depth;
        let cur_window = self.window;
        let scripts = self.scripts + 1;
        let mut inner = Inl::new(&mut *self.p, window, ix, in_link, depth);
        inner.window = cur_window;
        inner.scripts = scripts;
        let contents = merge(inner.seq());
        inner.recycle_buffers();
        contents
    }

    /// Returns the contents `start..end` of a long script with each escape
    /// and each character reference read, or `None` when they have none.
    /// An escaped space stays: it is a non-breaking space in the result.
    fn script_text(&self, start: usize, end: usize) -> Option<Text> {
        let raw = self.slice(start, end);
        if !raw.contains(['\\', '&']) {
            return None;
        }
        let mut out = Text::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(c) = rest.chars().next() {
            let next = rest.get(c.len_utf8()..).and_then(|r| r.chars().next());
            if c == '\\'
                && let Some(e) = next
                && e != ' '
                && self.escapable(e)
            {
                out.push(e);
                rest = rest.get(1 + e.len_utf8()..).unwrap_or("");
            } else if c == '&'
                && let Some((text, len)) = entity_at(rest)
            {
                out.push_str(&text);
                rest = rest.get(len..).unwrap_or("");
            } else {
                out.push(c);
                rest = rest.get(c.len_utf8()..).unwrap_or("");
            }
        }
        Some(out)
    }

    fn short_script(&mut self, make: fn(Vec<Inline>) -> Inline, out: &mut Vec<Inline>) -> bool {
        if !self.ext(Extension::ShortSubsuperscripts) {
            return false;
        }
        let start = self.i + 1;
        let mut k = start;
        while let Some(c) = self.s.char_at(k) {
            if !is_haskell_alphanum(c) {
                break;
            }
            k += c.len_utf8();
        }
        if k == start {
            return false;
        }
        let text = self.text(start, k);
        self.i = k;
        self.word_end = (k, false);
        out.push(make(vec![Inline::Str(text)]));
        true
    }
}
