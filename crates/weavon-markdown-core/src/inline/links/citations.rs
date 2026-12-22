use super::*;
use weavon_core::shared::IntoText;

/// Returns the citation key without braces at the start of `s` (which starts
/// with `@`) and the byte length used.
fn bare_key(s: &str) -> Option<(Text, usize)> {
    let rest = s.strip_prefix('@')?;
    let bytes = rest.as_bytes();
    let &b0 = bytes.first()?;
    if b0 < 0x80 {
        if !(b0.is_ascii_alphanumeric() || b0 == b'_' || b0 == b'*') {
            return None;
        }
        let mut len = 1usize;
        let mut i = 1usize;
        while i < bytes.len() {
            let b = bytes[i];
            if b >= 0x80 {
                // Non-ASCII continuation; fall back to full char iterator.
                return cite_key_unicode(rest);
            }
            if b.is_ascii_alphanumeric() || b == b'_' {
                len = i + 1;
                i += 1;
            } else if matches!(
                b,
                b':' | b'.'
                    | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'-'
                    | b'+'
                    | b'?'
                    | b'<'
                    | b'>'
                    | b'~'
                    | b'/'
            ) {
                let Some(&nb) = bytes.get(i + 1) else {
                    break;
                };
                if nb >= 0x80 {
                    return cite_key_unicode(rest);
                }
                if nb.is_ascii_alphanumeric()
                    || nb == b'_'
                    || (nb == b'/' && matches!(b, b':' | b'/'))
                {
                    len = i + 1;
                    i += 1;
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        return Some((rest.get(..len)?.into_text(), len + 1));
    }
    cite_key_unicode(rest)
}

#[cold]
fn cite_key_unicode(rest: &str) -> Option<(Text, usize)> {
    let mut chars = rest.char_indices().peekable();
    let (_, first) = chars.next()?;
    // `*` starts a key too, for the `nocite: '@*'` of all references
    // (oracle: `@*x` is the key `*x`, `@**` the key `*` and a `*`).
    if !(first.is_alphanumeric() || first == '_' || first == '*') {
        return None;
    }
    let mut len = first.len_utf8();
    while let Some((offset, c)) = chars.next() {
        let inner_punct = matches!(
            c,
            ':' | '.' | '#' | '$' | '%' | '&' | '-' | '+' | '?' | '<' | '>' | '~' | '/'
        ) && chars.peek().is_some_and(|&(_, next)| {
            next.is_alphanumeric() || next == '_' || (next == '/' && matches!(c, ':' | '/'))
        });
        if c.is_alphanumeric() || c == '_' || inner_punct {
            len = offset + c.len_utf8();
        } else {
            break;
        }
    }
    Some((rest.get(..len)?.into_text(), len + 1))
}

/// The number of bytes that a key with braces inside its braces can use.
const NESTED_KEY_WINDOW: usize = 1024;

/// Returns the length of a braced key up to its closing brace, where `s` is
/// the text after the opening brace. The braces in a key come in pairs.
fn braced_key_len(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in s.bytes().enumerate() {
        match c {
            b'{' => depth += 1,
            b'}' if depth == 0 => return Some(at),
            b'}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The citations of one pair of brackets.
pub struct CiteGroup {
    /// The text before the first `;` when it has no key: the locator of the
    /// author-in-text citation before the brackets.
    pub locator: Option<Vec<Inline>>,
    pub cites: Vec<Citation>,
}

/// What ends one part of a citation group.
enum PartEnd {
    Key(CitationMode, Text),
    Separator,
    Close,
}

impl Inl<'_, '_> {
    pub fn cite_note_num(&mut self) -> i64 {
        if !self.p.in_note {
            self.p.note_number += 1;
        }
        self.p.note_number
    }

    /// Returns the citation key of the `@` at `at`, and the position after it.
    pub fn cite_key(&mut self, at: usize) -> Option<(Text, usize)> {
        if self.s.byte(at + 1) == Some(b'{') {
            let open = at + 2;
            let mut close = self.find(Find::Char('}'), open)?;
            if self
                .find(Find::Char('{'), open)
                .is_some_and(|nested| nested < close)
            {
                let end = self.s.ceil_char_boundary(open + NESTED_KEY_WINDOW);
                close = open + braced_key_len(self.slice(open, end))?;
            }
            let key = self.s.slice(open..close)?;
            return (!key.contains(char::is_whitespace))
                .then(|| (self.text(open, close), close + 1));
        }
        let mut end = at + 1;
        if self.s.byte(end) == Some(b'*') {
            end += 1;
        }
        while let Some(c) = self.s.char_at(end) {
            if !(c.is_alphanumeric() || c == '_' || ":.#$%&-+?<>~/".contains(c)) {
                break;
            }
            end += c.len_utf8();
        }
        let (key, len) = bare_key(self.slice(at, end))?;
        Some((key, at + len))
    }

    /// Parses the brackets `open..=close` as citations, or returns `None` and
    /// leaves no trace. With `after_key`, the brackets follow an
    /// author-in-text citation: they can start with its locator, and they
    /// belong to its note.
    pub fn cite_group(&mut self, open: usize, close: usize, after_key: bool) -> Option<CiteGroup> {
        let miss = (open, after_key);
        let len = close - open;
        if len > self.p.cite_budget || self.ix.tables.borrow().cite_misses.contains(&miss) {
            return None;
        }
        self.p.cite_budget -= len;
        let trace = self.p.trace();
        let spans = self.p.inline_sink.as_ref().map(|sink| sink.entries.len());
        let note = if after_key {
            self.p.note_number
        } else {
            self.cite_note_num()
        };
        // The window holds the closing bracket: an emphasis opener that
        // finds no closer takes the bracket, and the text is no citation.
        let window = self.window(open + 1..close + 1);
        let ix = self.shared_index();
        let mut inner = Inl::new(&mut *self.p, window, ix, self.in_link, self.depth);
        inner.window = Window::Content;
        let mut group = inner.read_cites(close, after_key, note);
        inner.recycle_buffers();
        if let (Some(len), Some(sink)) = (spans, self.p.inline_sink.as_mut()) {
            sink.entries.truncate(len);
        }
        // After a locator, a bracket that can continue is no citation.
        if self.p.trace().emphasis_failures != trace.emphasis_failures
            || group.as_ref().is_some_and(|group| group.locator.is_some())
                && (self.s.byte(open + 1) == Some(b'^')
                    || matches!(self.s.byte(close + 1), Some(b'(' | b'[' | b'{')))
        {
            group = None;
        }
        if group.is_none() {
            self.p.restore(trace);
            self.ix.tables.borrow_mut().cite_misses.insert(miss);
        } else {
            self.p.cite_budget += len;
        }
        group
    }

    fn read_cites(&mut self, close: usize, after_key: bool, note: i64) -> Option<CiteGroup> {
        let mut locator = None;
        let mut cites = Vec::new();
        loop {
            let spaced = self.skip_white_space();
            let (text, end) = self.cite_part(close, true)?;
            let (mode, id) = match end {
                PartEnd::Key(mode, id) => (mode, id),
                _ if !after_key || locator.is_some() || !cites.is_empty() => return None,
                PartEnd::Separator => {
                    locator = Some(self.suffix(spaced, text));
                    continue;
                }
                PartEnd::Close => {
                    locator = Some(self.suffix(spaced, text));
                    break;
                }
            };
            let prefix = self.p.finish_inlines(text, Window::Text, true, true);
            let spaced = self.skip_white_space();
            let (text, end) = self.cite_part(close, false)?;
            cites.push(Citation {
                id,
                prefix,
                suffix: self.suffix(spaced, text),
                mode,
                note_num: if self.p.in_note {
                    note
                } else {
                    self.p.note_number
                },
                hash: 0,
            });
            if matches!(end, PartEnd::Close) {
                break;
            }
        }
        Some(CiteGroup { locator, cites })
    }

    /// Reads inlines up to the next `;`, up to the bracket at `close` or, with
    /// `keys`, up to the next citation key.
    fn cite_part(&mut self, close: usize, keys: bool) -> Option<(Vec<Inline>, PartEnd)> {
        let mut out = Vec::new();
        loop {
            if self.i == close {
                return Some((out, PartEnd::Close));
            }
            let start = self.i;
            match self.cur_byte()? {
                b';' => {
                    self.i += 1;
                    return Some((out, PartEnd::Separator));
                }
                first @ (b'@' | b'-') if keys && !self.after_word() => {
                    let suppress = first == b'-';
                    let at = start + usize::from(suppress);
                    if self.s.byte(at) == Some(b'@')
                        && let Some((key, end)) = self.cite_key(at)
                    {
                        // Oracle: `[[x]@a]` is no citation, `[[x](u)@a]` and
                        // `[\]@a]` are.
                        if self.prev() == Some(']')
                            && !self.escaped(start - 1)
                            && matches!(out.last(), Some(Inline::Str(_)))
                        {
                            return None;
                        }
                        self.i = end;
                        self.word_end = (end, false);
                        let mode = if suppress {
                            CitationMode::SuppressAuthor
                        } else {
                            CitationMode::NormalCitation
                        };
                        return Some((out, PartEnd::Key(mode, key)));
                    }
                }
                _ => {}
            }
            if !self.p.can_read() {
                return None;
            }
            self.inline(InlineDestination::Result, &mut out);
            if self.i == start {
                self.i = self.s.next_pos(start);
            }
        }
    }

    /// Finishes the text after a key. White space before it gives one space.
    fn suffix(&mut self, spaced: bool, text: Vec<Inline>) -> Vec<Inline> {
        // A trailing abbreviation keeps its space as a no-break space.
        let mut out = trim_inlines(self.p.finish_inlines(text, Window::Content, true, true));
        if spaced && !out.is_empty() {
            out.insert_at(0, Inline::Space);
        }
        out
    }

    /// Moves over white space and tells whether there was any.
    fn skip_white_space(&mut self) -> bool {
        let start = self.i;
        while matches!(self.cur_byte(), Some(b' ' | b'\t' | b'\n')) {
            self.i += 1;
        }
        self.i > start
    }
}
