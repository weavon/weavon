//! Cold inline parsers: superscript/subscript, strikeout, mark, smart
//! quotes/dashes, standalone `@cite`, bare URIs, raw TeX, backslash math,
//! HTML entities, emoji, attribute blocks, HTML comment stripping, and
//! abbreviation joining.

use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{
    Attr, Block, Citation, CitationMode, Format, Inline, MathType, QuoteType, Target, Text, ucd,
};
use weavon_core::Extension;
use weavon_core::FormatId;
use weavon_core::shared::is_haskell_alpha;
use weavon_core::shared::{IntoText, text_from};
use weavon_latex_reader::{CommandClass, RawKind};
use weavon_markdown_core::block::lists::example_label_len;

use crate::block::{SPACE, escape_uri};

mod abbreviations;
mod attributes;
mod scripts;
mod spans;

pub(crate) use abbreviations::join_abbreviations;
pub(crate) use attributes::parse_attributes;
pub(crate) use spans::autolink_len;
use spans::bare_email_len;

impl<'a, 's> ColdInl<'_, 'a, 's> {
    #[inline(always)]
    fn widened<R>(&mut self, f: impl FnOnce(&mut ColdInl<'_, 'a, 's>) -> R) -> R {
        self.0.widened(|inl| f(&mut ColdInl(inl)))
    }

    pub(crate) fn mark(&mut self, out: &mut Vec<Inline>) -> bool {
        self.delimited(
            2,
            Stop::Mark,
            |xs| Inline::span(Attr::new("", vec!["mark".into_text()], vec![]), xs),
            out,
        )
    }

    pub(crate) fn double_quoted(&mut self, out: &mut Vec<Inline>) -> bool {
        if is_space(self.peek(1)) {
            return false;
        }
        let start = self.i;
        if self.failed_before(start, Construct::Opener(Stop::DoubleQuote))
            || self.find(Find::Char('"'), start + 1).is_none()
        {
            let crosses = self
                .widened(|inl| inl.find_in_buffer(Find::Char('"'), start + 1))
                .is_some();
            self.note_crossing(crosses);
            self.i = start + 1;
            out.push(Inline::Str("\u{201c}".into_text()));
            return true;
        }
        if self.quote == Some(QuoteType::DoubleQuote) {
            return false;
        }
        self.i += 1;
        let outer = self.quote.replace(QuoteType::DoubleQuote);
        let contents = self.seq_closing(Stop::DoubleQuote);
        self.quote = outer;
        if let Some(contents) = contents {
            // An empty quote is not a quote: the opener is a literal mark,
            // and the next `"` is read again.
            if contents.is_empty() {
                self.i = start + 1;
                out.push(Inline::Str("\u{201c}".into_text()));
                return true;
            }
            self.i += 1;
            out.push(Inline::Quoted(
                QuoteType::DoubleQuote,
                trim_inlines(merge(contents)),
            ));
            return true;
        }
        self.remember_failure(start, Construct::Opener(Stop::DoubleQuote));
        self.i = start + 1;
        out.push(Inline::Str("\u{201c}".into_text()));
        true
    }

    /// Tells whether a closing single quote follows `start` in the window,
    /// and notes a closer after the window.
    fn single_closer(&mut self, start: usize) -> bool {
        if self.find(Find::QuoteCloser, start + 1).is_some() {
            return true;
        }
        let crosses = self
            .widened(|inl| inl.find_in_buffer(Find::QuoteCloser, start + 1))
            .is_some();
        self.note_crossing(crosses);
        false
    }

    pub(crate) fn single_quote(&mut self, out: &mut Vec<Inline>) {
        let start = self.i;
        if !self.after_word()
            && !is_space(self.peek(1))
            && !self.failed_before(start, Construct::Opener(Stop::SingleQuote))
            && self.quote != Some(QuoteType::SingleQuote)
            && self.single_closer(start)
        {
            self.i += 1;
            let outer = self.quote.replace(QuoteType::SingleQuote);
            let contents = self.seq_closing(Stop::SingleQuote);
            self.quote = outer;
            if let Some(contents) = contents
                && !contents.is_empty()
            {
                self.i += 1;
                out.push(Inline::Quoted(
                    QuoteType::SingleQuote,
                    trim_inlines(merge(contents)),
                ));
                return;
            }
            self.remember_failure(start, Construct::Opener(Stop::SingleQuote));
            self.i = start;
        }
        self.i = start + 1;
        out.push(Inline::Str("\u{2019}".into_text()));
    }

    pub(crate) fn dash(&mut self, out: &mut Vec<Inline>) -> bool {
        if self.ext(Extension::OldDashes) {
            if self.starts_with("--") {
                self.i += 2;
                out.push(Inline::Str("\u{2014}".into_text()));
                return true;
            }
            if self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
                self.i += 1;
                out.push(Inline::Str("\u{2013}".into_text()));
                return true;
            }
            return false;
        }
        if self.starts_with("---") {
            self.i += 3;
            out.push(Inline::Str("\u{2014}".into_text()));
            return true;
        }
        if self.starts_with("--") {
            self.i += 2;
            out.push(Inline::Str("\u{2013}".into_text()));
            return true;
        }
        false
    }

    pub(crate) fn at_sign(&mut self, out: &mut Vec<Inline>) -> bool {
        let start = self.i;
        let key = if self.ext(Extension::Citations) && !self.after_word() {
            self.cite_key(start)
        } else {
            None
        };
        let Some((key, end)) = key.filter(|(key, _)| !self.p.known().examples.contains(key)) else {
            return self.example_reference(out);
        };
        self.i = end;
        let note_num = self.cite_note_num();
        let mut open = end;
        let mut gap = ' ';
        while let Some(b @ (b' ' | b'\t' | b'\n')) = self.s.byte(open) {
            if b == b'\n' {
                gap = '\n';
            }
            open += 1;
        }
        let mut suffix = Vec::new();
        let mut more = Vec::new();
        // Oracle: the text of `@{key}` leaves out the braces.
        let mut raw = ["@", &*key].concat();
        if self.s.byte(open) == Some(b'[')
            && let Some(close) = self.matching_bracket(open)
            && !self.bracket_continues(close)
            && let Some(group) = self.cite_group(open, close, true)
        {
            suffix = group.locator.unwrap_or_default();
            more = group.cites;
            self.i = close + 1;
            raw.push(gap);
            raw.push_str(self.slice(open, self.i));
        }
        self.p.note_number = note_num;
        // Oracle: a key after the locator of `@a [p. 3]` ends a group, a key
        // after `@a` or `@a [@b]` does not.
        if self.i == end || !more.is_empty() {
            self.word_end = (self.i, false);
        }
        let mut all = Vec::with_capacity(1 + more.len());
        all.push(Citation {
            id: key,
            prefix: Vec::new(),
            suffix,
            mode: CitationMode::AuthorInText,
            note_num,
            hash: 0,
        });
        all.extend(more);
        out.push(Inline::cite(all, raw_content(&raw)));
        true
    }

    /// Reads `@label` as the number of an example. A label with no example is
    /// text (oracle: `a@_b_` has no emphasis).
    fn example_reference(&mut self, out: &mut Vec<Inline>) -> bool {
        if !self.ext(Extension::ExampleLists) {
            return false;
        }
        let from = self.i + 1;
        let len = example_label_len(self.s.slice(from..self.s.len()).unwrap_or(""));
        if len == 0 {
            return false;
        }
        let label = self.slice(from, from + len);
        let text = match self.p.known().examples.get(label).copied() {
            Some((number, defined_on)) => {
                if defined_on > self.p.source_line && self.ext(Extension::Citations) {
                    self.cite_note_num();
                }
                let mut text = Text::default();
                let _ = std::fmt::Write::write_fmt(&mut text, format_args!("{number}"));
                text
            }
            None => self.text(self.i, from + len),
        };
        self.i = from + len;
        self.word_end = (self.i, false);
        out.push(Inline::Str(text));
        true
    }

    pub(crate) fn suppress_cite(&mut self, out: &mut Vec<Inline>) -> bool {
        let start = self.i;
        self.i += 1;
        let mark = out.len();
        let note_number = self.p.note_number;
        self.at_sign(out);
        // The citation text leaves out the `-`.
        if let Some(Inline::Cite(b)) = out.get_mut(mark)
            && let Some(first) = b.0.first_mut()
        {
            first.mode = CitationMode::SuppressAuthor;
            return true;
        }
        out.truncate(mark);
        self.p.note_number = note_number;
        self.i = start;
        false
    }

    /// Reads a bare URI or e-mail address, except in the text of a link.
    pub(crate) fn bare_link(&mut self, out: &mut Vec<Inline>) -> bool {
        if self.in_link {
            return false;
        }
        let (start, mark) = (self.i, out.len());
        if !self.bare_uri(out) {
            return false;
        }
        // `</a>` ends the text of a raw HTML link.
        if self.starts_closing_anchor() {
            self.i = start;
            out.truncate(mark);
            return false;
        }
        true
    }

    /// Whether the text after any white space starts with an `</a>` tag.
    fn starts_closing_anchor(&self) -> bool {
        let rest = self.s.slice(self.i..self.s.hi).unwrap_or("").trim_start();
        let Some((tag, after)) = rest.split_at_checked(3) else {
            return false;
        };
        tag.eq_ignore_ascii_case("</a")
            && !is_alnum(after.chars().next())
            && (self.p.cold.html_tag_len)(rest).is_some()
    }

    fn bare_uri(&mut self, out: &mut Vec<Inline>) -> bool {
        if !self.ext(Extension::AutolinkBareUris) || is_alnum(self.prev()) {
            return false;
        }
        // A URI starts with a scheme and an e-mail address with a user name.
        // Both start with a letter or a digit, so other characters fail at once.
        if !is_alnum(self.cur()) {
            return false;
        }
        let cur_i = self.i;
        let space = self.find(Find::Space, cur_i).unwrap_or(self.s.hi);
        let has_at = self.find(Find::Char('@'), cur_i).is_some_and(|k| k < space);
        let mut scheme_end = self.i;
        while scheme_end < space
            && scheme_end - self.i < 12
            && self
                .s
                .byte(scheme_end)
                .is_some_and(|b| b.is_ascii_alphabetic())
        {
            scheme_end += 1;
        }
        let has_scheme = self.s.byte(scheme_end) == Some(b':');
        if !has_at && !has_scheme {
            return false;
        }
        let mut end = space;
        for tag in ['<', '>'] {
            end = self
                .find(Find::Char(tag), cur_i)
                .map_or(end, |at| at.min(end));
        }
        let rest = self.s.slice(cur_i..end).unwrap_or("");
        if let Some(len) = bare_email_len(rest) {
            let Some(email_slice) = rest.get(..len) else {
                return false;
            };
            let email = text_from(email_slice);
            self.i += len;
            let attr = Attr::new("", vec!["email".into_text()], vec![]);
            let mut mailto = Text::with_capacity(7 + email.len());
            mailto.push_str("mailto:");
            mailto.push_str(&email);
            let target = Target::new(mailto, "");
            out.push(Inline::link(attr, vec![Inline::Str(email)], target));
            return true;
        }
        let scheme_len = scheme_end - cur_i;
        let scheme = rest.get(..scheme_len).unwrap_or("");
        if !has_scheme
            || !weavon_ast::is_name!(
                scheme.to_ascii_lowercase().as_str(),
                "http" | "https" | "ftp" | "mailto" | "file" | "data" | "irc" | "tel"
            )
        {
            return false;
        }
        let len = uri_len(rest.get(scheme_len + 1..).unwrap_or(""));
        if len == 0 {
            return false;
        }
        let end = scheme_len + 1 + len;
        let url_slice = rest.get(..end).unwrap_or("");
        let url = text_from(url_slice);
        self.i += end;
        let attr = Attr::new("", vec!["uri".into_text()], vec![]);
        let escaped = escape_uri(&url);
        out.push(Inline::link(
            attr,
            vec![Inline::Str(url)],
            Target::new(escaped, ""),
        ));
        true
    }

    pub(crate) fn raw_tex(&mut self, out: &mut Vec<Inline>) -> bool {
        let start = self.i;
        let (text, raw) = if self.starts_with("\\begin{") {
            let Some(close) = self.find(Find::Char('}'), start + 7) else {
                return false;
            };
            let env = self.slice(start + 7, close);
            let after = self.s.all.get(close + 1..).unwrap_or("");
            let pos = if (self.p.cold.checks_nesting)(env, after) {
                self.checked_env_end(env, start)
            } else {
                self.env_end(env, start, close)
            };
            let Some(pos) = pos else {
                return false;
            };
            let text = self.slice(start, pos + env.len() + 6);
            let Some(mut raw) = weavon_latex_reader::raw_tex_inline(text) else {
                return false;
            };
            // The markers before `pos` are in TeX comments, so the
            // environment ends at `pos`.
            if matches!(raw.kind, RawKind::Environment { .. }) {
                raw.len = text.len();
                raw.text = text_from(text);
            }
            (text, raw)
        } else {
            if self.starts_with("\\end") && !self.s.char_at(start + 4).is_some_and(is_haskell_alpha)
            {
                return false;
            }
            let text = self.s.slice(start..self.s.hi).unwrap_or("");
            let Some(raw) = crate::raw_tex::inline_command(text) else {
                return false;
            };
            (text, raw)
        };
        let is_block = matches!(
            raw.kind,
            RawKind::Environment { math: false } | RawKind::Command(CommandClass::Block)
        );
        if is_block && self.window != Window::Text {
            // The inline text of a link, a span or a note ends at raw TeX
            // that is a block, as at a block tag.
            let dropped = self.s.slice(start..self.s.hi).unwrap_or("");
            crate::block::Cold(self.p).keep_dropped_graphicspath(dropped);
            self.s.hi = self.i;
            self.p.block_tag_cuts += 1;
            return true;
        }
        crate::block::Cold(self.p).keep_graphicspath(&raw.text, false);
        let content = if raw.kind == RawKind::Definition {
            (self.p.cold.define_macros)(self.p, &raw.text);
            raw.text
        } else {
            let mut expanded = (self.p.cold.expand_raw_inline)(self.p, &raw.text);
            if expanded != raw.text {
                let trimmed = raw.text.trim_end_matches([' ', '\t']);
                if !expanded.ends_with(char::is_whitespace) {
                    expanded.push_str(raw.text.at(trimmed.len()..));
                }
            }
            expanded
        };
        if raw.len > text.len() || !text.is_char_boundary(raw.len) {
            return false;
        }
        self.i = start + raw.len;
        self.word_end = (self.i, false);
        out.push(Inline::raw_inline(Format::new("tex"), content));
        true
    }

    pub(crate) fn backslash_math(&mut self, slashes: usize, out: &mut Vec<Inline>) -> bool {
        let Some(open) = self.s.byte(self.i + slashes) else {
            return false;
        };
        let (close, kind) = if open == b'(' {
            (')', MathType::InlineMath)
        } else {
            (']', MathType::DisplayMath)
        };
        let mut closer = Text::with_capacity(slashes + 1);
        for _ in 0..slashes {
            closer.push('\\');
        }
        closer.push(close);
        let start = self.i + slashes + 1;
        let Some(pos) = self.find_pattern(&closer, start) else {
            return false;
        };
        let body = self.slice(start, pos);
        self.i = pos + closer.len();
        let trimmed = trim_math(body);
        let body = (self.p.cold.expand_math)(self.p, &trimmed);
        out.push(Inline::Math(kind, body));
        true
    }

    /// Returns the first `\end{env}` after `from`. One pass collects the
    /// positions of each `\end{...}` by environment name.
    /// Returns the position of the first `\end{env}` at or after `from`
    /// that no TeX comment of raw TeX starting at `start` holds.
    fn env_end(&mut self, env: &str, start: usize, from: usize) -> Option<usize> {
        if self.ix.tables.borrow().env_ends.is_none() {
            let ends = self.widened(|this| this.env_ends());
            self.ix.tables.borrow_mut().env_ends = Some(ends);
        }
        let end = env.len() + 6;
        let tables = self.ix.tables.borrow();
        let list = tables.env_ends.as_ref()?.get(env)?;
        let mut index = list.partition_point(|e| e.at < from);
        // A sign after the start of the raw TeX starts a comment that holds
        // this marker and each later marker on the line.
        if let Some(first) = list.get(index)
            && first.comment.is_some_and(|sign| sign >= start)
        {
            index = first.next_plain;
        }
        list.get(index)
            .map(|e| e.at)
            .filter(|p| p + end <= self.s.hi)
    }

    /// Returns the position of the `\end{env}` that ends the environment
    /// whose `\begin` is at `start`, when its content holds only whole
    /// environments, as `checks_nesting` asks.
    fn checked_env_end(&mut self, env: &str, start: usize) -> Option<usize> {
        let all = self.s.all;
        let end = (self.p.cold.tex_text_env_end)(
            &mut self.ix.tables.borrow_mut().environments,
            all,
            start,
            env,
        )?;
        (end <= self.s.hi).then(|| end - env.len() - 6)
    }

    fn env_ends(&mut self) -> FastHashMap<Text, Vec<EnvEnd>> {
        // The comment signs of the text, each with the end of its line.
        let bytes = self.s.bytes();
        crate::step(bytes.len());
        let mut signs: Vec<(usize, usize)> = Vec::new();
        let mut line_signs = 0;
        let mut k = 0;
        while let Some(&b) = bytes.get(k) {
            match b {
                // A backslash escapes the next byte, but not a line end.
                b'\\' if bytes.get(k + 1) != Some(&b'\n') => k += 1,
                b'%' => signs.push((k, usize::MAX)),
                b'\n' => {
                    for sign in signs.get_mut(line_signs..).unwrap_or(&mut []) {
                        sign.1 = k;
                    }
                    line_signs = signs.len();
                }
                _ => {}
            }
            k += 1;
        }
        let mut ends: FastHashMap<Text, Vec<EnvEnd>> = FastHashMap::default();
        let mut k = 0;
        while let Some(pos) = self.find_pattern("\\end{", k) {
            let name_start = pos + 5;
            let close = self.find(Find::Char('}'), name_start);
            // A name that holds the next `\end{` names no environment,
            // so names do not overlap.
            let next = self.find_pattern("\\end{", name_start);
            if let Some(close) = close
                && next.is_none_or(|next| next > close)
            {
                let last = signs.partition_point(|s| s.0 < pos);
                let comment = last
                    .checked_sub(1)
                    .and_then(|i| signs.get(i))
                    .filter(|s| s.1 > pos)
                    .map(|s| s.0);
                ends.entry(self.text(name_start, close))
                    .or_default()
                    .push(EnvEnd {
                        at: pos,
                        comment,
                        next_plain: 0,
                    });
            }
            k = pos + 1;
        }
        for list in ends.values_mut() {
            let mut next = list.len();
            for (i, e) in list.iter_mut().enumerate().rev() {
                e.next_plain = next;
                if e.comment.is_none() {
                    next = i;
                }
            }
        }
        ends
    }

    pub(crate) fn entity(&mut self, out: &mut Vec<Inline>) -> bool {
        let limit = self.s.ceil_char_boundary(self.i + 40);
        let window = self.slice(self.i, limit);
        let Some((text, byte_len)) = entity_at(window) else {
            return false;
        };
        self.i += byte_len;
        out.push(Inline::Str(text));
        true
    }

    pub(crate) fn emoji(&mut self, out: &mut Vec<Inline>) -> bool {
        let mut k = self.i + 1;
        while self
            .s
            .byte(k)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
        {
            k += 1;
        }
        if self.s.byte(k) != Some(b':') || k == self.i + 1 {
            return false;
        }
        let name_str = self.slice(self.i + 1, k);
        let Some(symbol) = weavon_core::shared::emoji_from_alias(name_str) else {
            return false;
        };
        let name = text_from(name_str);
        self.i = k + 1;
        let attr = Attr::new(
            "",
            vec!["emoji".into_text()],
            vec![("data-emoji".into_text(), name)],
        );
        out.push(Inline::span(attr, vec![Inline::Str(symbol.into_text())]));
        true
    }
}

pub(crate) fn strip_comments(xs: Vec<Inline>) -> Vec<Inline> {
    let strip = |c: Vec<Inline>| strip_comments(c);
    let strip_text = |c: Vec<Inline>| {
        let had = c.iter().any(
            |x| matches!(x, Inline::RawInline(b) if b.0.as_str() == FormatId::Html && is_one_comment(&b.1)),
        );
        let c = strip_comments(c);
        if had { normalize(c) } else { c }
    };
    let mut out: Vec<Inline> = Vec::with_capacity(xs.len());
    let mut removed = false;
    for x in xs {
        crate::step(1);
        out.push(match x {
            Inline::RawInline(b) if b.0.as_str() == FormatId::Html && is_one_comment(&b.1) => {
                removed = true;
                continue;
            }
            Inline::Emph(c) => Inline::Emph(strip(c)),
            Inline::Underline(c) => Inline::Underline(strip(c)),
            Inline::Strong(c) => Inline::Strong(strip(c)),
            Inline::Strikeout(c) => Inline::Strikeout(strip(c)),
            Inline::Superscript(c) => Inline::Superscript(strip(c)),
            Inline::Subscript(c) => Inline::Subscript(strip(c)),
            Inline::SmallCaps(c) => Inline::SmallCaps(strip(c)),
            Inline::Quoted(kind, c) => Inline::Quoted(kind, strip(c)),
            // Oracle: link text loses the white space at its ends.
            Inline::Link(b) => {
                let (attr, c, target) = *b;
                Inline::link(attr, strip_text(c), target)
            }
            Inline::Image(b) => {
                let (attr, c, target) = *b;
                Inline::image(attr, strip_text(c), target)
            }
            Inline::Span(b) => {
                let (attr, c) = *b;
                Inline::span(attr, strip(c))
            }
            // Oracle probes: the paragraph of an inline note keeps the white
            // space at its ends (`x^[ <!-- c --> b]`). A referenced note was
            // stripped when it was read, so a second strip keeps it.
            Inline::Note(blocks) => Inline::Note(
                blocks
                    .into_iter()
                    .filter(|b| !is_comment_block(b))
                    .map(|b| match b {
                        Block::Para(c) => Block::Para(strip(c)),
                        Block::Plain(c) => Block::Plain(strip(c)),
                        other => other,
                    })
                    .collect(),
            ),
            Inline::Cite(b) => {
                let (citations, c) = *b;
                Inline::cite(
                    citations
                        .into_iter()
                        .map(|mut citation| {
                            citation.prefix = strip(std::mem::take(&mut citation.prefix));
                            citation.suffix = strip(std::mem::take(&mut citation.suffix));
                            citation
                        })
                        .collect(),
                    strip(c),
                )
            }
            other => other,
        });
    }
    if !removed {
        return out;
    }
    let mut joined: Vec<Inline> = Vec::with_capacity(out.len());
    let rank = |x: &Inline| match x {
        Inline::Space => 1,
        Inline::SoftBreak => 2,
        Inline::LineBreak => 3,
        _ => 0,
    };
    for x in out {
        match (joined.last_mut(), x) {
            (Some(Inline::Str(a)), Inline::Str(b)) => a.push_str(&b),
            (Some(Inline::Emph(a)), Inline::Emph(mut b))
            | (Some(Inline::Strong(a)), Inline::Strong(mut b))
            | (Some(Inline::Underline(a)), Inline::Underline(mut b))
            | (Some(Inline::Strikeout(a)), Inline::Strikeout(mut b))
            | (Some(Inline::Superscript(a)), Inline::Superscript(mut b))
            | (Some(Inline::Subscript(a)), Inline::Subscript(mut b)) => a.append(&mut b),
            (Some(last), x) if rank(last) > 0 && rank(&x) > 0 => {
                if rank(&x) > rank(last) {
                    *last = x;
                }
            }
            (_, x) => joined.push(x),
        }
    }
    joined
}

/// Returns the length of the part of a bare URI after `scheme:` in `text`.
/// Oracle: that part does not start with `*`, `_` or `]`. A mark is a run of
/// commas, one of the ASCII signs below, or a character past ASCII that is no
/// letter and no number. It belongs to the URI when a character that is no
/// mark comes next, or when it closes an ASCII bracket around such characters
/// only.
fn uri_len(text: &str) -> usize {
    if text.starts_with(['*', '_', ']']) {
        return 0;
    }
    let is_mark = |c: char| {
        if c.is_ascii() {
            ".,;:!?\"'()[]{}*^`|~".contains(c)
        } else {
            !ucd::general_category_15_1(c).is_alphanumeric()
        }
    };
    let mut last_mark = None;
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if !is_mark(c) {
            continue;
        }
        while c == ',' && chars.next_if(|&(_, next)| next == c).is_some() {}
        let closes = last_mark.is_some_and(|(at, open)| {
            matches!((open, c), ('(', ')') | ('[', ']') | ('{', '}')) && start > at + 1
        });
        if !closes && chars.peek().is_none_or(|&(_, next)| is_mark(next)) {
            return start;
        }
        last_mark = Some((start, c));
    }
    text.len()
}
