use crate::CrateResult as Result;
use crate::gather::Put as _;
use weavon_ast::{CitationMode, Inline, MathType, QuoteType, Target};
use weavon_core::{Extension, LogMessage, WrapOption};

use super::Render;
use crate::shared::{raw_format, scheme};

impl Render<'_> {
    pub(super) fn inlines(&mut self, inlines: &[Inline], depth: usize) -> Result<()> {
        self.depth(depth)?;
        for (position, inline) in inlines.iter().enumerate() {
            // A line must not start with a list marker or a footnote reference.
            if matches!(inline, Inline::Space | Inline::SoftBreak)
                && match inlines.get(position + 1) {
                    Some(Inline::Note(_)) => true,
                    Some(Inline::Str(mark)) => list_word(mark),
                    _ => false,
                }
            {
                self.out.text(" ");
            } else {
                self.inline(inline, depth)?;
            }
        }
        Ok(())
    }

    fn space(&mut self) {
        if self.nowrap {
            self.out.text(" ");
        } else {
            self.out.space();
        }
    }

    fn string(&mut self, text: &str) {
        if text.starts_with(['*', '#', '|']) {
            self.out.at_line_start("\u{200b}");
        }
        let special = |c| matches!(c, '—' | '–' | '…' | '’' | '\u{ad}');
        if text.is_ascii()
            || !text.contains(special)
            || !(self.enabled(Extension::SpecialStrings) || self.enabled(Extension::Smart))
        {
            return self.out.text(text);
        }
        let mut plain = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '—' => plain.push_str("---"),
                '–' => plain.push_str("--"),
                '…' => plain.push_str("..."),
                '’' => plain.push('\''),
                '\u{ad}' => plain.push_str("\\-"),
                c => plain.push(c),
            }
        }
        self.out.text(&plain);
    }

    fn inline(&mut self, inline: &Inline, depth: usize) -> Result<()> {
        match inline {
            Inline::Str(text) => self.string(text),
            Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => {
                self.out.cr();
            }
            Inline::Space | Inline::SoftBreak if self.fixed_spaces => self.out.text(" "),
            Inline::Space | Inline::SoftBreak => self.space(),
            Inline::LineBreak => {
                self.out.text("\\\\");
                self.out.cr();
            }
            Inline::Emph(body) => self.delimit("/", body, "/", depth)?,
            Inline::Strong(body) => self.delimit("*", body, "*", depth)?,
            Inline::Underline(body) => self.delimit("_", body, "_", depth)?,
            Inline::Strikeout(body) => self.delimit("+", body, "+", depth)?,
            Inline::Superscript(body) => self.delimit("^{", body, "}", depth)?,
            Inline::Subscript(body) => self.delimit("_{", body, "}", depth)?,
            Inline::SmallCaps(body) => self.inlines(body, depth + 1)?,
            // An empty span with an id is an anchor. <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> writes it
            // only for a span without classes or attributes; native mode
            // keeps the anchor of each such span.
            Inline::Span(b)
                if b.1.is_empty()
                    && !b.0.id.is_empty()
                    && (self.options.native_features
                        || b.0.classes.is_empty() && b.0.attributes.is_empty()) =>
            {
                self.out.text(&weavon_data::concat3("<<", &b.0.id, ">>"));
            }
            Inline::Span(b) => {
                let (_, body) = &**b;
                self.inlines(body, depth + 1)?
            }
            Inline::Code(b) => {
                let (_, s) = &**b;
                let marker = if s.contains('=') && !s.contains('~') {
                    "~"
                } else {
                    "="
                };
                self.out.text(&weavon_data::concat3(marker, s, marker));
            }
            Inline::Quoted(kind, body) => {
                let smart = self.enabled(Extension::Smart) || self.enabled(Extension::SmartQuotes);
                let (start, end) = match (kind, smart) {
                    (QuoteType::SingleQuote, false) => ("‘", "’"),
                    (QuoteType::DoubleQuote, false) => ("“", "”"),
                    (QuoteType::SingleQuote, true) => ("'", "'"),
                    (QuoteType::DoubleQuote, true) => ("\"", "\""),
                };
                self.delimit(start, body, end, depth)?
            }
            Inline::Math(kind, body) => {
                let (start, end) = match kind {
                    MathType::InlineMath => ("\\(", "\\)"),
                    MathType::DisplayMath => ("\\[", "\\]"),
                };
                self.out.text(&weavon_data::concat3(start, body, end));
            }
            Inline::RawInline(b) if raw_format(&b.0) => self.out.text(&b.1),
            Inline::RawInline(_) => {
                self.context
                    .report(LogMessage::InlineNotRendered(weavon_native::show_inline(
                        inline,
                        self.context
                            .limits
                            .max_nesting_depth
                            .min(crate::shared::STACK_LIMIT),
                    )));
            }
            Inline::Link(b) => {
                let (_, body, target) = &**b;
                self.link(body, target, depth)?
            }
            Inline::Image(b) => {
                let (_, _, target) = &**b;
                self.out
                    .text(&weavon_data::concat3("[[", &url(target), "]]"));
            }
            Inline::Note(blocks) => {
                self.notes.put((blocks.clone(), depth + 1));
                let number = self.notes.len() as u64;
                self.out.text(&weavon_data::wrap_u64("[fn:", number, "]"));
            }
            Inline::Cite(b) if self.enabled(Extension::Citations) && !b.0.is_empty() => {
                let (citations, _) = &**b;
                let style = match citations.as_slice() {
                    [citation, ..] if citation.mode == CitationMode::AuthorInText => "/t",
                    [citation] if citation.mode == CitationMode::SuppressAuthor => "/na",
                    _ => "",
                };
                self.out.text(&weavon_data::concat3("[cite", style, ":"));
                for (index, citation) in citations.iter().enumerate() {
                    if index > 0 {
                        self.out.text(";");
                        self.space();
                    }
                    if !citation.prefix.is_empty() {
                        self.inlines(&citation.prefix, depth + 1)?;
                        self.space();
                    }
                    self.out.text(&weavon_data::concat2("@", &citation.id));
                    self.citation_suffix(&citation.suffix, depth)?;
                }
                self.out.text("]");
            }
            Inline::Cite(b) => {
                let (_, body) = &**b;
                self.inlines(body, depth + 1)?;
            }
        }
        Ok(())
    }

    /// Writes a citation suffix. A suffix that does not start with white space
    /// loses its leading comma, and a comma separates it from the key unless it
    /// starts with a locator such as `p. 12`.
    fn citation_suffix(&mut self, suffix: &[Inline], depth: usize) -> Result<()> {
        if matches!(suffix.first(), Some(Inline::Space | Inline::SoftBreak)) {
            let start = suffix
                .iter()
                .position(|inline| !matches!(inline, Inline::Space | Inline::SoftBreak))
                .unwrap_or(suffix.len());
            if start == suffix.len() {
                return Ok(());
            }
            let suffix = locator_space(suffix.get(start..).unwrap_or_default());
            self.space();
            return self.inlines(&suffix, depth + 1);
        }
        let mut suffix = suffix.to_vec();
        if let Some(Inline::Str(first)) = suffix.first_mut()
            && let Some(rest) = first.strip_prefix(',')
        {
            if rest.is_empty() {
                suffix.remove(0);
            } else {
                *first = weavon_core::shared::text_from(rest);
            }
        }
        let start = suffix
            .iter()
            .position(|inline| !matches!(inline, Inline::Space | Inline::SoftBreak))
            .unwrap_or(suffix.len());
        if start == suffix.len() {
            return Ok(());
        }
        let suffix = locator_space(suffix.get(start..).unwrap_or_default());
        // The layout drops a breakable space after text of zero width, and the
        // locator check must read that text without the space.
        let nowrap = std::mem::replace(&mut self.nowrap, false);
        let outer = self.out.begin();
        self.inlines(&suffix, depth + 1)?;
        let text = self.out.end(outer);
        self.nowrap = nowrap;
        self.space();
        if !locator(&self.out.render(&text.tape)) {
            self.out.text(",");
            self.space();
        }
        self.out
            .append(if nowrap { text.unwrapped() } else { text });
        Ok(())
    }

    fn delimit(&mut self, start: &str, body: &[Inline], end: &str, depth: usize) -> Result<()> {
        self.out.text(start);
        self.inlines(body, depth + 1)?;
        self.out.text(end);
        Ok(())
    }

    fn link(&mut self, body: &[Inline], target: &Target, depth: usize) -> Result<()> {
        let destination = url(target);
        let fixed_spaces = std::mem::replace(&mut self.fixed_spaces, true);
        let nowrap = std::mem::replace(&mut self.nowrap, false);
        let outer = self.out.begin();
        self.inlines(body, depth + 1)?;
        let text = self.out.end_text(outer);
        self.fixed_spaces = fixed_spaces;
        self.nowrap = nowrap;
        if text == target.url && !text.contains(char::is_whitespace) {
            self.out
                .text(&weavon_data::concat3("[[", &destination, "]]"));
            return Ok(());
        }
        let trailing_bracket = text.ends_with(']');
        let content = text.strip_suffix(']').unwrap_or(&text);
        let mut escaped = String::with_capacity(text.len());
        let mut chars = content.chars().peekable();
        while let Some(c) = chars.next() {
            escaped.push(c);
            if c == ']'
                && (chars.peek() == Some(&']') || (chars.peek().is_none() && trailing_bracket))
            {
                escaped.push('\u{200b}');
            }
        }
        let end = if trailing_bracket {
            "\u{200b}]]]"
        } else {
            "]]"
        };
        self.out.text(&weavon_data::concat5(
            "[[",
            &destination,
            "][",
            &escaped,
            end,
        ));
        Ok(())
    }
}

fn url(target: &Target) -> String {
    let url = &target.url;
    let prefix = if url.is_empty()
        || scheme(url)
        || url.starts_with(['#', '/'])
        || url.starts_with("./")
        || url.starts_with("../")
    {
        ""
    } else {
        "file:"
    };
    weavon_data::concat2(prefix, &(url.replace('[', "\\[").replace(']', "\\]")))
}

/// Returns `true` when text starts with a locator: a word with a digit, or a
/// locator label such as `p.` or `chap.` before a word with a digit.
/// Pandoc writes the no-break space after a locator label, as in `p. 12`,
/// as a normal space.
fn locator_space(suffix: &[Inline]) -> Vec<Inline> {
    let mut suffix = suffix.to_vec();
    if let Some(Inline::Str(first)) = suffix.first_mut()
        && let Some((label, rest)) = first.split_once('\u{a0}')
        && !label.is_empty()
        && locator(first)
    {
        *first = weavon_core::shared::text_owned(weavon_data::concat3(label, " ", rest));
    }
    suffix
}

fn locator(text: &str) -> bool {
    let digit = |word: &str| word.bytes().any(|b| b.is_ascii_digit());
    let mut words = text.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    digit(first)
        || (weavon_data::cold::contains_line(
            weavon_data::cold::ORG_LOCATORS,
            first.strip_suffix('.').unwrap_or(first),
        ) && words.next().is_some_and(digit))
}

fn list_word(word: &str) -> bool {
    word == "-"
        || word
            .strip_suffix(['.', ')'])
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}
