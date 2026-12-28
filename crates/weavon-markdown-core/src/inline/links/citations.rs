use super::*;
use weavon_core::shared::{IntoText, is_citation_alphanum};

fn bare_key(s: &str, native: bool) -> Option<(Text, usize)> {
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
                return cite_key_unicode(rest, native);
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
                    return cite_key_unicode(rest, native);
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
    cite_key_unicode(rest, native)
}

#[cold]
fn cite_key_unicode(rest: &str, native: bool) -> Option<(Text, usize)> {
    let mut chars = rest.char_indices().peekable();
    let (_, first) = chars.next()?;
    // `*` starts a key too, for the `nocite: '@*'` of all references
    // (oracle: `@*x` is the key `*x`, `@**` the key `*` and a `*`).
    if !(is_citation_alphanum(first, native) || first == '_' || first == '*') {
        return None;
    }
    let mut len = first.len_utf8();
    while let Some((offset, c)) = chars.next() {
        let inner_punct = matches!(
            c,
            ':' | '.' | '#' | '$' | '%' | '&' | '-' | '+' | '?' | '<' | '>' | '~' | '/'
        ) && chars.peek().is_some_and(|&(_, next)| {
            is_citation_alphanum(next, native)
                || next == '_'
                || (next == '/' && matches!(c, ':' | '/'))
        });
        if is_citation_alphanum(c, native) || c == '_' || inner_punct {
            len = offset + c.len_utf8();
        } else {
            break;
        }
    }
    Some((rest.get(..len)?.into_text(), len + 1))
}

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

pub struct CiteGroup {
    /// The text before the first `;` when that text has no key. It is the
    /// locator of the author-in-text citation before the brackets.
    pub locator: Option<Vec<Inline>>,
    pub cites: Vec<Citation>,
}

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
        self.p.numbers_cites = true;
        self.p.note_number
    }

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
            if !(is_citation_alphanum(c, self.p.native_features)
                || c == '_'
                || ":.#$%&-+?<>~/".contains(c))
            {
                break;
            }
            end += c.len_utf8();
        }
        let (key, len) = bare_key(self.slice(at, end), self.p.native_features)?;
        Some((key, at + len))
    }

    /// With `after_key`, the brackets follow an author-in-text citation. They
    /// can start with its locator, and they belong to its note.
    pub fn cite_group(&mut self, open: usize, close: usize, after_key: bool) -> Option<CiteGroup> {
        if self.p.failed_cite_budget == 0 {
            return None;
        }
        if !after_key && self.p.open_cite_groups == 0 && close > open + 2 && self.p.can_read() {
            let body = self.slice(open + 1, close);
            let (mode, key_slice) = match body.strip_prefix('-') {
                Some(rest) => (CitationMode::SuppressAuthor, rest),
                None => (CitationMode::NormalCitation, body),
            };
            if key_slice.starts_with('@')
                && let Some((id, len)) = bare_key(key_slice, self.p.native_features)
                && len == key_slice.len()
            {
                let note = self.cite_note_num();
                return Some(CiteGroup {
                    locator: None,
                    cites: vec![Citation {
                        id,
                        prefix: Vec::new(),
                        suffix: Vec::new(),
                        mode,
                        note_num: note,
                        hash: 0,
                    }],
                });
            }
        }
        let miss = MemoKey {
            at: open,
            construct: Construct::CiteGroup(after_key),
            flags: 0,
        };
        if self.ix.tables.borrow().cite_misses.contains_key(&miss) {
            return None;
        }
        let checkpoint = self.p.checkpoint();
        let spans = self.p.inline_sink.as_ref().map(|sink| sink.entries.len());
        let note = if after_key {
            self.p.note_number
        } else {
            self.cite_note_num()
        };
        // The window holds the closing bracket. An emphasis opener that finds
        // no closer takes the bracket, and the text is no citation.
        let window = self.window(open + 1..close + 1);
        let ix = self.shared_index();
        let mut inner = Inl::new(&mut *self.p, window, ix, self.in_link, self.depth);
        inner.window = Window::Content;
        inner.p.open_cite_groups += 1;
        let mut group = inner.read_cites(close, after_key, note);
        inner.p.open_cite_groups -= 1;
        inner.recycle_buffers();
        if let (Some(len), Some(sink)) = (spans, self.p.inline_sink.as_mut()) {
            sink.entries.truncate(len);
        }
        // After a locator, a bracket that can continue is no citation.
        if self.p.checkpoint().emphasis_failures != checkpoint.emphasis_failures
            || group.as_ref().is_some_and(|group| group.locator.is_some())
                && (self.s.byte(open + 1) == Some(b'^')
                    || matches!(self.s.byte(close + 1), Some(b'(' | b'[' | b'{')))
        {
            group = None;
        }
        if group.is_none() {
            self.p.restore(checkpoint);
            self.ix.tables.borrow_mut().cite_misses.insert(miss, 0);
            self.p.failed_cite_budget = self.p.failed_cite_budget.saturating_sub(close - open);
            if self.p.failed_cite_budget == 0 {
                self.p.doubt();
            }
        } else if self.p.open_cite_groups > 0 && !self.p.charge_expansion((close - open) as u64) {
            // Each group around this group stores its source text again.
            return None;
        }
        group
    }

    /// Tells whether an open citation group fails because the failed groups
    /// used the budget. The rest of its text then needs no parse.
    pub fn drops_cite_group(&self) -> bool {
        self.p.open_cite_groups > 0 && self.p.failed_cite_budget == 0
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
            let prefix = if text.is_empty() {
                text
            } else {
                self.p.finish_inlines(text, Window::Text, true, true)
            };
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

    fn cite_part(&mut self, close: usize, keys: bool) -> Option<(Vec<Inline>, PartEnd)> {
        let mut out = Vec::new();
        loop {
            if self.drops_cite_group() || !self.p.can_read() {
                return None;
            }
            if self.i == close {
                return Some((out, PartEnd::Close));
            }
            let start = self.i;
            match self.cur_byte()? {
                b';' => {
                    self.i += 1;
                    return Some((out, PartEnd::Separator));
                }
                first @ (b'@' | b'-') => {
                    let suppress = first == b'-';
                    let at = start + usize::from(suppress);
                    // Oracle: `[[x]@a]` is no citation group, `[[x](u)@a]`,
                    // `[[^1]@a]` and `[\]@a]` are.
                    let after_bracket = self.prev() == Some(']')
                        && self.word_end.0 != start
                        && !self.escaped(start - 1)
                        && matches!(out.last(), Some(Inline::Str(_) | Inline::Cite(_)));
                    if (keys || after_bracket)
                        && self.s.byte(at) == Some(b'@')
                        && !self.after_word()
                        && let Some((key, end)) = self.cite_key(at)
                    {
                        if after_bracket {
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
            self.inline(InlineDestination::Result, &mut out);
            if self.i == start {
                self.i = self.s.next_pos(start);
            }
        }
    }

    fn suffix(&mut self, spaced: bool, text: Vec<Inline>) -> Vec<Inline> {
        if text.is_empty() {
            return text;
        }
        // A trailing abbreviation keeps its space as a no-break space.
        let mut out = trim_inlines(self.p.finish_inlines(text, Window::Content, true, true));
        if spaced && !out.is_empty() {
            out.insert_at(0, Inline::Space);
        }
        out
    }

    fn skip_white_space(&mut self) -> bool {
        let start = self.i;
        while matches!(self.cur_byte(), Some(b' ' | b'\t' | b'\n')) {
            self.i += 1;
        }
        self.i > start
    }
}
