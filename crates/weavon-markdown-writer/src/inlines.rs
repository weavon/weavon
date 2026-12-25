//! Inline elements.

use crate::Result;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Citation, CitationMode, Format, Inline, MathType, QuoteType, Target, Text};
use weavon_core::shared::{IntoText, text_from};
use weavon_core::{Extension, FormatId, LogMessage, WrapOption};
use weavon_layout::{Doc, Tape, tape_to_doc};

use weavon_core::shared::{is_haskell_alphanum, stringify};

use crate::{LinkRef, Variant, W};

mod critic;
mod images;
mod links;
mod scripts;

use critic::{critic_comment, critic_kind, critic_marks, critic_substitution};
pub(crate) use images::alt_inlines;

fn bare_citation_key(key: &str) -> bool {
    let is_key_char = |c| c == '_' || is_haskell_alphanum(c);
    let mut chars = key.trim_end_matches(is_haskell_space).chars().peekable();
    if !chars.next().is_some_and(|c| c == '*' || is_key_char(c)) {
        return false;
    }
    while let Some(c) = chars.next() {
        if is_key_char(c) {
            continue;
        }
        if !":.#$%&-+?<>~/".contains(c) {
            return false;
        }
        if matches!(c, ':' | '/') {
            while chars.next_if_eq(&'/').is_some() {}
        }
        if !chars.next().is_some_and(is_key_char) {
            return false;
        }
    }
    true
}

/// Returns `true` when the inlines after a shortcut reference `[text]` would
/// change its meaning: a link, a citation or a bracket text next to it, or a
/// parenthesis or a colon right after it.
fn continues_reference(rest: &[Inline]) -> bool {
    fn opens_bracket(inline: &Inline) -> bool {
        match inline {
            Inline::Link(..) | Inline::Cite(..) => true,
            Inline::Str(text) => text.starts_with('['),
            Inline::RawInline(b) => {
                let (_, text) = &**b;
                text.starts_with('[')
            }
            _ => false,
        }
    }
    match rest {
        [
            Inline::Space | Inline::SoftBreak | Inline::LineBreak,
            next,
            ..,
        ] => opens_bracket(next),
        [Inline::Str(text), ..] => text.starts_with(['[', '(', ':']),
        [Inline::RawInline(b), ..] => b.1.starts_with(['[', '(', ':']),
        [next, ..] => opens_bracket(next),
        [] => false,
    }
}

fn short_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.') || !b.is_ascii()
}

impl W<'_> {
    fn attr_parts(&self, attr: &Attr) -> Vec<String> {
        let mut parts = Vec::new();
        if !attr.id.is_empty() {
            let id = &attr.id;
            if (self.round_trip || self.opts.native_features) && !id.bytes().all(short_id_byte) {
                let value = id
                    .replace('&', "&amp;")
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "&#10;")
                    .replace('\r', "&#13;")
                    .replace('\t', "&#9;");
                parts.push(weavon_ast::join_text!("id=\"", value, "\""));
            } else {
                parts.push(weavon_ast::join_text!("#", id));
            }
        }
        for class in attr.classes.iter().filter(|class| !class.is_empty()) {
            parts.push(weavon_ast::join_text!(".", class));
        }
        for (key, value) in &attr.attributes {
            parts.push(format!(
                "{key}=\"{}\"",
                value.replace('\\', "\\\\").replace('"', "\\\"")
            ));
        }
        parts
    }

    /// Returns the attributes in the brace form `{#id .class key="value"}`.
    pub(crate) fn attr_text(&self, attr: &Attr) -> Text {
        format!("{{{}}}", self.attr_parts(attr).join(" ")).into_text()
    }

    pub(crate) fn write_attr(&mut self, attr: &Attr) {
        self.out.text("{");
        for (index, part) in self.attr_parts(attr).into_iter().enumerate() {
            if index > 0 {
                self.out.space();
            }
            self.out.text(&part);
        }
        self.out.text("}");
    }
}

/// Returns the length of the longest run of `c` in `text`.
pub(crate) fn longest_run(text: &str, c: char) -> usize {
    let mut longest = 0;
    let mut current = 0;
    for ch in text.chars() {
        if ch == c {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

/// Returns `true` when the exclamation mark at the end of `text` would make
/// an image of the bracket that `next` starts with.
pub(crate) fn would_make_image(text: &str, next: Option<&Inline>) -> bool {
    text.ends_with('!') && matches!(next, Some(Inline::Link(..) | Inline::Span(..)))
}

/// Returns `true` when the element ends a line or a word for the purpose of
/// line-start escapes.
fn is_separator(inline: Option<&Inline>) -> bool {
    matches!(
        inline,
        None | Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
    )
}

impl W<'_> {
    /// Renders a list of inlines. `line_start` is `true` when the first
    /// element is at the start of a line.
    pub(crate) fn inline_list(&mut self, inlines: &[Inline], line_start: bool) -> Result<Doc> {
        self.tape(&mut |w| w.write_inlines(inlines, line_start))
            .map(|tape| tape_to_doc(&tape))
    }

    /// Writes a list of inlines. `line_start` is `true` when the first
    /// element is at the start of a line.
    pub(crate) fn write_inlines(&mut self, inlines: &[Inline], line_start: bool) -> Result<()> {
        self.write_inlines_with_breaks(inlines, line_start, line_start)
    }

    /// Writes a list of inlines where `line_start` applies to the first
    /// element and `breaks_start_line` applies after any `LineBreak`.
    pub(crate) fn write_inlines_with_breaks(
        &mut self,
        inlines: &[Inline],
        line_start: bool,
        breaks_start_line: bool,
    ) -> Result<()> {
        self.enter()?;
        self.out.open_inlines();
        self.write_inline_list(inlines, line_start, breaks_start_line)?;
        self.out.close_inlines();
        self.leave();
        Ok(())
    }

    fn write_inline_list(
        &mut self,
        inlines: &[Inline],
        line_start: bool,
        breaks_start_line: bool,
    ) -> Result<()> {
        let mut at_start = line_start;
        let critic = !self.plain() && self.has(Extension::XCriticmarkup);
        let soft_break_is_space = self.breaks_as_spaces
            || self.opts.wrap_text != WrapOption::WrapPreserve
            || self.in_heading && !self.heading_has_breaks
            || !self.plain() && self.has(Extension::HardLineBreaks);
        let plain_words = !self.upper && !self.in_script;
        let mut index = 0;
        while let Some(inline) = inlines.get(index) {
            self.step()?;
            if plain_words && !at_start {
                let words = self
                    .out
                    .words(inlines.at(index..), &self.escapes, soft_break_is_space);
                if words > 0 {
                    index += words;
                    continue;
                }
            }
            index += 1;
            let next = inlines.get(index);
            if critic {
                if let Some((old, new)) = critic_substitution(inline, next) {
                    index += 1;
                    at_start = false;
                    self.critic_pair(old, new)?;
                    continue;
                }
                if let Some((range, note, end)) = critic_comment(inlines, index - 1) {
                    index = end + 1;
                    at_start = false;
                    self.critic_note(range, note)?;
                    // The end mark can hold other marks, such as the end of
                    // another comment or a bookmark anchor. They stay.
                    if let Some(Inline::Span(mark)) = inlines.get(end)
                        && !mark.1.is_empty()
                    {
                        self.write_inlines(&mark.1, false)?;
                    }
                    continue;
                }
            }
            match inline {
                Inline::Str(text) => self.write_str(text, at_start, next),
                Inline::LineBreak if !self.breaks_as_spaces => self.write_line_break(),
                Inline::SoftBreak if !soft_break_is_space => self.out.cr(),
                Inline::Space | Inline::SoftBreak | Inline::LineBreak => {
                    if self.in_script {
                        self.out.text("\\ ");
                    } else {
                        self.out.space();
                    }
                }
                other => self.write_inline(other, inlines.at(index..))?,
            }
            // Pandoc separates math from a following digit or empty text
            // with an HTML comment in each form of the math, also when it
            // converts the math.
            if matches!(inline, Inline::Math(..))
                && matches!(next, Some(Inline::Str(s))
                    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()))
                && self.variant != Variant::Markua
            {
                self.write_math_separator();
            }
            at_start = matches!(inline, Inline::LineBreak)
                && !self.breaks_as_spaces
                && breaks_start_line
                && !self.in_heading;
        }
        Ok(())
    }

    fn write_str(&mut self, text: &str, at_start: bool, next: Option<&Inline>) {
        let upper;
        let text = if self.upper {
            upper = text.to_uppercase();
            &upper
        } else {
            text
        };
        let mut escaped = self.escape_text(text);
        if at_start {
            escaped = self.escape_line_start(text, escaped, is_separator(next));
        }
        if would_make_image(text, next)
            && let Some(prefix) = escaped.strip_suffix('!')
        {
            escaped = weavon_ast::join_text!(prefix, "\\!").into();
        }
        self.out.text(&escaped);
    }

    fn write_math_separator(&mut self) {
        if self.has(Extension::RawAttribute) {
            self.out.text("`<!-- -->`{=html}");
        } else if self.has(Extension::RawHtml) {
            self.out.text(self.separator_comment());
        } else {
            self.messages
                .push(LogMessage::InlineNotRendered(weavon_native::show_inline(
                    &Inline::raw_inline(Format::new("html"), "<!-- -->".into_text()),
                    self.max_depth,
                )));
        }
    }

    pub(crate) fn write_line_break(&mut self) {
        let commonmark = self.variant == Variant::Commonmark;
        if self.in_heading && !self.heading_has_breaks {
            if self.in_script && !commonmark {
                self.out.text("\\ ");
            } else {
                self.out.space();
            }
            return;
        }
        if !self.plain() && self.variant != Variant::Markua && !self.has(Extension::HardLineBreaks)
        {
            let escaped = commonmark || self.has(Extension::EscapedLineBreaks);
            self.out.text(if escaped { "\\" } else { "  " });
        }
        self.out.cr();
    }

    fn write_inline(&mut self, inline: &Inline, rest: &[Inline]) -> Result<()> {
        let plain = self.plain();
        if self.in_toc {
            // An entry of the table of contents has no notes and no links.
            match inline {
                Inline::Note(_) => return Ok(()),
                Inline::Link(b) => return self.write_inlines(&b.1, false),
                _ => {}
            }
        }
        match inline {
            Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::LineBreak => {}
            Inline::Emph(content) => {
                // Pandoc writes directly nested emphasis as no emphasis.
                if let [Inline::Emph(inner)] = content.as_slice() {
                    return self.write_inlines(inner, false);
                }
                let mark = match (plain, self.has(Extension::Gutenberg)) {
                    (false, _) => "*",
                    (true, true) => "_",
                    (true, false) => "",
                };
                self.delimited(content, mark, mark)?;
            }
            Inline::Strong(content) => {
                let outer = self.upper;
                self.upper |= plain && self.has(Extension::Gutenberg);
                let mark = if plain { "" } else { "**" };
                self.delimited(content, mark, mark)?;
                self.upper = outer;
            }
            Inline::Strikeout(content) => {
                let (open, close) =
                    if self.variant == Variant::Markua || self.has(Extension::Strikeout) {
                        ("~~", "~~")
                    } else if self.has(Extension::RawHtml) {
                        ("<s>", "</s>")
                    } else {
                        ("", "")
                    };
                self.delimited(content, open, close)?;
            }
            Inline::Superscript(content) => self.script(content, true)?,
            Inline::Subscript(content) => self.script(content, false)?,
            Inline::SmallCaps(content) => self.small_caps(content)?,
            Inline::Underline(content) => self.underline(content)?,
            Inline::Quoted(kind, content) => {
                let (open, close) = self.quote_marks(*kind);
                self.enclosed(content, open, close)?;
            }
            Inline::Cite(b) => {
                let (citations, fallback) = &**b;
                self.cite(citations, fallback)?;
            }
            Inline::Code(b) => {
                let (attr, text) = &**b;
                self.code(attr, text);
            }
            Inline::Math(kind, text) => self.math(*kind, text)?,
            Inline::RawInline(b) => {
                let (format, text) = &**b;
                self.inline_raw(inline, format, text);
            }
            Inline::Link(b) => {
                let (attr, content, target) = &**b;
                let collapsed = !self.shortcut_references() || continues_reference(rest);
                self.link(attr, content, target, collapsed)?;
            }
            Inline::Image(b) => {
                let (attr, content, target) = &**b;
                self.image(attr, content, target)?;
            }
            Inline::Note(blocks) => self.inline_note(inline, blocks)?,
            Inline::Span(b) => {
                let (attr, content) = &**b;
                self.span(attr, content)?;
            }
        }
        Ok(())
    }

    fn quote_marks(&self, kind: QuoteType) -> (&'static str, &'static str) {
        let ascii = self.has(Extension::Smart) || self.variant == Variant::Markua;
        match (kind, ascii, self.opts.prefer_ascii) {
            (QuoteType::SingleQuote, true, _) => ("'", "'"),
            (QuoteType::DoubleQuote, true, _) => ("\"", "\""),
            (QuoteType::SingleQuote, false, true) => ("&lsquo;", "&rsquo;"),
            (QuoteType::DoubleQuote, false, true) => ("&ldquo;", "&rdquo;"),
            (QuoteType::SingleQuote, false, false) => ("\u{2018}", "\u{2019}"),
            (QuoteType::DoubleQuote, false, false) => ("\u{201C}", "\u{201D}"),
        }
    }

    fn enclosed(&mut self, content: &[Inline], open: &str, close: &str) -> Result<()> {
        self.out.text(open);
        self.write_inlines(content, false)?;
        self.out.text(close);
        Ok(())
    }

    #[inline(never)]
    fn inline_raw(&mut self, inline: &Inline, format: &Format, text: &str) {
        let name = format.as_str().to_lowercase();
        if !self.raw_inline(&name, text) {
            self.messages
                .push(LogMessage::InlineNotRendered(weavon_native::show_inline(
                    inline,
                    self.max_depth,
                )));
        }
    }

    #[inline(never)]
    fn inline_note(&mut self, inline: &Inline, blocks: &[weavon_ast::Block]) -> Result<()> {
        let key = crate::note_key(inline);
        let body = if self.note_keys.binary_search(&key).is_ok() {
            crate::NoteBody::Inner(key)
        } else {
            // The copy of a deeper tree could overflow the stack.
            let room = self.max_depth.saturating_sub(self.depth);
            if crate::deeper_than(blocks, room) {
                return Err(crate::depth_error().into());
            }
            #[cfg(test)]
            {
                self.note_copies += 1;
            }
            crate::NoteBody::Owned(blocks.to_vec())
        };
        self.note_count += 1;
        let number = self.note_count;
        self.notes.push(crate::PendingNote {
            body,
            state: crate::NoteState {
                number,
                depth: self.depth,
                upper: self.upper,
                breaks_as_spaces: (self.in_heading && !self.heading_has_breaks)
                    || self.breaks_as_spaces,
            },
        });
        let caret = if self.has(Extension::Footnotes) || self.variant == Variant::Markua {
            "^"
        } else {
            ""
        };
        let prefix = &self.opts.identifier_prefix;
        self.out.text(&format!("[{caret}{prefix}{number}]"));
        Ok(())
    }

    /// Outer breakable spaces and line breaks go outside non-HTML delimiters.
    /// Under `nowrap`, a recording keeps them breakable for this step.
    fn delimited(
        &mut self,
        content: &[Inline],
        open: &'static str,
        close: &'static str,
    ) -> Result<()> {
        if content.is_empty() {
            return Ok(());
        }
        if open.is_empty() {
            return self.write_inlines(content, false);
        }
        if open.starts_with('<') {
            return self.enclosed(content, open, close);
        }
        if self.out.nowrap {
            let tape = self.tape(&mut |w| w.delimited(content, open, close))?;
            self.out.append(&tape);
            return Ok(());
        }
        let delimiter = self.out.begin_delimited(open);
        self.write_inlines(content, false)?;
        self.out.end_delimited(delimiter, close);
        Ok(())
    }

    /// Returns the attributes with the identifier prefix of the options
    /// before the identifier.
    pub(crate) fn prefixed<'x>(&self, attr: &'x Attr) -> std::borrow::Cow<'x, Attr> {
        if self.opts.identifier_prefix.is_empty() || attr.id.is_empty() {
            return std::borrow::Cow::Borrowed(attr);
        }
        let mut out = attr.clone();
        out.id = weavon_ast::join_text!(self.opts.identifier_prefix, attr.id).into_text();
        std::borrow::Cow::Owned(out)
    }

    /// Returns `true` when links and images take attributes in braces.
    pub(crate) fn link_attributes(&self) -> bool {
        self.has(Extension::LinkAttributes) || self.has(Extension::Attributes)
    }

    pub(crate) fn code(&mut self, attr: &Attr, text: &str) {
        if self.plain() {
            return self.out.text(text);
        }
        if text.contains('`') {
            let ticks = "`".repeat(longest_run(text, '`') + 1);
            self.out.parts(&[&ticks, " ", text, " ", &ticks]);
        } else {
            self.out.parts(&["`", text, "`"]);
        }
        if self.variant == Variant::Markua {
            if let Some(attrs) = self.markua_attrs(attr, "", "") {
                self.out.text(&attrs);
            }
        } else if !attr.is_empty()
            && (self.has(Extension::InlineCodeAttributes) || self.has(Extension::Attributes))
        {
            self.write_attr(&self.prefixed(attr));
        }
    }

    fn math(&mut self, kind: MathType, text: &str) -> Result<()> {
        let display = kind == MathType::DisplayMath;
        if self.variant == Variant::Markua {
            if display {
                self.out.blankline();
                self.out.text("{format: latex}");
                self.out.cr();
                self.write_fenced("```", text.strip_suffix('\n').unwrap_or(text), "```");
                self.out.blankline();
            } else {
                self.out.text(&weavon_ast::join_text!("`", text, "`$"));
            }
            return Ok(());
        }
        let text = if display { text } else { text.trim() };
        let syntax = [
            Extension::TexMathGfm,
            Extension::TexMathDollars,
            Extension::TexMathSingleBackslash,
            Extension::TexMathDoubleBackslash,
        ]
        .into_iter()
        .find(|extension| self.has(*extension));
        let (open, close) = match (syntax, display) {
            (None, _) => return self.math_fallback(kind, text),
            (Some(Extension::TexMathGfm), true) => {
                self.out.cr();
                self.write_fenced("``` math", text.trim_matches('\n'), "```");
                self.out.cr();
                return Ok(());
            }
            (Some(Extension::TexMathGfm), false) => ("$`", "`$"),
            (Some(Extension::TexMathDollars), true) => ("$$", "$$"),
            (Some(Extension::TexMathDollars), false) => ("$", "$"),
            (Some(Extension::TexMathSingleBackslash), true) => ("\\[", "\\]"),
            (Some(Extension::TexMathSingleBackslash), false) => ("\\(", "\\)"),
            (Some(_), true) => ("\\\\[", "\\\\]"),
            (Some(_), false) => ("\\\\(", "\\\\)"),
        };
        if !display && ends_with_tex_comment(text) {
            self.out.parts(&[open, text, "\n", close]);
        } else {
            self.out.parts(&[open, text, close]);
        }
        Ok(())
    }

    /// Writes text on its own lines between two fences.
    pub(crate) fn write_fenced(&mut self, open: &str, text: &str, close: &str) {
        self.out.text(open);
        self.out.cr();
        self.out.text(text);
        self.out.cr();
        self.out.text(close);
    }

    /// Writes math when the format has no math syntax: the conversion of
    /// `weavon-math` as inlines, or the TeX in dollars with a warning.
    fn math_fallback(&mut self, kind: MathType, tex: &str) -> Result<()> {
        let display = kind == MathType::DisplayMath;
        let remaining = self.max_depth.saturating_sub(self.depth);
        let trimmed = tex.trim();
        let mut inlines = match weavon_math::to_inlines(kind, trimmed, remaining) {
            Ok(inlines) => inlines,
            Err(error) => {
                self.messages.push(LogMessage::CouldNotConvertTexMath(
                    text_from(tex),
                    error.detail(trimmed).into_text(),
                ));
                let delimiter = if display { "$$" } else { "$" };
                vec![Inline::Str(
                    format!("{delimiter}{tex}{delimiter}").into_text(),
                )]
            }
        };
        if self.plain() && !display {
            // Pandoc writes inline math of `plain` with a `Span` for each
            // `Emph`.
            weavon_ast::walk::walk_inlines_mut(&mut inlines, |inline| {
                if let Inline::Emph(content) = inline {
                    *inline = Inline::span(Attr::default(), std::mem::take(content));
                }
            });
        }
        let outer_upper = std::mem::replace(&mut self.upper, false);
        if display {
            self.out.cr();
        }
        self.write_inlines(&inlines, false)?;
        if display {
            self.out.cr();
        }
        self.upper = outer_upper;
        Ok(())
    }

    /// Writes raw text of `format`, or returns `false` when the output
    /// format drops it.
    pub(crate) fn raw_inline(&mut self, format: &str, text: &str) -> bool {
        let own = match self.variant {
            Variant::Plain => format == FormatId::Plain,
            Variant::Commonmark => {
                matches!(
                    FormatId::from_name(format),
                    Some(
                        FormatId::Markdown
                            | FormatId::Commonmark
                            | FormatId::Gfm
                            | FormatId::CommonmarkX
                    )
                )
            }
            Variant::Markdown => format.starts_with("markdown"),
            Variant::Markua => false,
        };
        if own {
            self.out.text(text);
            return true;
        }
        if self.has(Extension::RawAttribute) {
            let ticks = "`".repeat(longest_run(text, '`') + 1);
            self.out.text(&format!("{ticks}{text}{ticks}{{={format}}}"));
            return true;
        }
        let html = self.has(Extension::RawHtml)
            && matches!(
                FormatId::from_name(format),
                Some(FormatId::Html | FormatId::Html4 | FormatId::Html5)
            );
        if html && self.has(Extension::XMdxSafe) {
            self.out.text(&crate::mdx::sanitize_html(text));
            return true;
        }
        let tex = format == FormatId::Latex || format == "tex";
        let shown = html || tex && self.has(Extension::RawTex);
        if shown {
            self.out.text(text);
        }
        shown
    }

    fn cite(&mut self, citations: &[Citation], fallback: &[Inline]) -> Result<()> {
        if !self.has(Extension::Citations) {
            return self.write_inlines(fallback, false);
        }
        let Some((first, rest)) = citations.split_first() else {
            return self.write_inlines(fallback, false);
        };
        let mut group = citations;
        if first.mode == CitationMode::AuthorInText {
            // The suffix of an author-in-text citation opens the bracket
            // group of the other citations.
            self.citation_key(first);
            let suffix = self.tape(&mut |w| w.write_inlines(&first.suffix, false))?;
            if suffix.is_empty() && rest.is_empty() {
                return Ok(());
            }
            self.out.space();
            self.out.text("[");
            if !suffix.is_empty() {
                self.out.append(&suffix);
                if !rest.is_empty() {
                    self.out.text(";");
                    self.out.space();
                }
            }
            group = rest;
        } else {
            self.out.text("[");
        }
        for (index, citation) in group.iter().enumerate() {
            if index > 0 {
                self.out.text("; ");
            }
            if !citation.prefix.is_empty() {
                self.write_inlines(&citation.prefix, false)?;
                self.out.space();
            }
            self.citation_key(citation);
            let separated = match citation.suffix.first() {
                None => continue,
                Some(Inline::Space | Inline::SoftBreak) => true,
                Some(Inline::Str(s)) => s.starts_with([',', ';', ':', '.']),
                _ => false,
            };
            if !separated {
                self.out.space();
            }
            self.write_inlines(&citation.suffix, false)?;
        }
        self.out.text("]");
        Ok(())
    }

    fn citation_key(&mut self, citation: &Citation) {
        let dash = if citation.mode == CitationMode::SuppressAuthor {
            "-"
        } else {
            ""
        };
        let id = &citation.id;
        self.out.text(&if bare_citation_key(id) {
            format!("{dash}@{id}")
        } else {
            format!("{dash}@{{{id}}}")
        });
    }

    fn small_caps(&mut self, content: &[Inline]) -> Result<()> {
        if !self.plain() && (self.has(Extension::NativeSpans) || self.has(Extension::RawHtml)) {
            return self.class_span("smallcaps", content);
        }
        let outer = std::mem::replace(&mut self.upper, true);
        self.write_inlines(content, false)?;
        self.upper = outer;
        Ok(())
    }

    fn class_span(&mut self, class: &str, content: &[Inline]) -> Result<()> {
        self.span(&Attr::new("", vec![class.into_text()], Vec::new()), content)
    }

    fn underline(&mut self, content: &[Inline]) -> Result<()> {
        if content.is_empty() {
            Ok(())
        } else if self.plain() {
            self.write_inlines(content, false)
        } else if self.has(Extension::BracketedSpans) {
            self.delimited(content, "[", "]{.underline}")
        } else if self.has(Extension::NativeSpans) {
            self.class_span("underline", content)
        } else if self.has(Extension::RawHtml) {
            self.delimited(content, "<u>", "</u>")
        } else if let [Inline::Emph(inner)] = content {
            self.write_inlines(inner, false)
        } else {
            let (first, second) = self.repeated(false, &mut |w| w.delimited(content, "*", "*"))?;
            self.out.append(&second.unwrap_or(first));
            Ok(())
        }
    }

    pub(crate) fn span(&mut self, attr: &Attr, content: &[Inline]) -> Result<()> {
        if !self.plain()
            && self.has(Extension::XCriticmarkup)
            && let Some(kind) = critic_kind(attr)
            && !(kind == "mark" && self.in_critic_highlight)
        {
            let (open, close) = critic_marks(kind);
            return self.enclosed(content, open, close);
        }
        if attr.id.is_empty()
            && attr.classes.as_slice() == ["emoji"]
            && matches!(content, [Inline::Str(_)])
        {
            if self.has(Extension::Emoji)
                && let Some(name) = attr.get("data-emoji")
            {
                self.out.text(&weavon_ast::join_text!(":", name, ":"));
                return Ok(());
            }
            return self.write_inlines(content, false);
        }
        if self.has(Extension::Mark)
            && attr.id.is_empty()
            && attr.attributes.is_empty()
            && attr.classes.as_slice() == ["mark"]
        {
            return self.enclosed(content, "==", "==");
        }
        if attr.is_empty() && self.variant != Variant::Markua {
            return self.write_inlines(content, false);
        }
        if let [class] = attr.classes.as_slice()
            && weavon_ast::is_name!(
                class.as_str(),
                "csl-block" | "csl-left-margin" | "csl-indent"
            )
        {
            self.out.cr();
        }
        if self.plain() {
            return self.write_inlines(content, false);
        }
        if self.variant == Variant::Markua {
            self.enclosed(content, "`", "`")?;
            if let Some(attrs) = self.markua_attrs(attr, "", "") {
                self.out.text(&attrs);
            }
            return Ok(());
        }
        if self.has(Extension::BracketedSpans) {
            self.enclosed(content, "[", "]")?;
            self.write_attr(&self.prefixed(attr));
            return Ok(());
        }
        if self.has(Extension::NativeSpans) || self.has(Extension::RawHtml) {
            self.write_html_tag("span", &self.html_attr_parts(attr));
            self.write_inlines(content, false)?;
            self.out.text("</span>");
            return Ok(());
        }
        self.write_inlines(content, false)
    }
}

/// Tells whether the last line of `text` contains an unescaped TeX `%` comment.
fn ends_with_tex_comment(text: &str) -> bool {
    let last_line = text.rsplit('\n').next().unwrap_or(text);
    let mut backslashes = 0usize;
    for b in last_line.bytes() {
        match b {
            b'\\' => backslashes += 1,
            b'%' if backslashes.is_multiple_of(2) => return true,
            _ => backslashes = 0,
        }
    }
    false
}

/// The white space of Haskell's `isSpace`.
pub(crate) fn is_haskell_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t'..='\r' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}'
            | '\u{205f}' | '\u{3000}'
    )
}

#[cfg(test)]
mod tests {
    use weavon_ast::{Attr, Block, Inline};
    use weavon_core::{WriterOptions, default_extensions};

    use crate::{Variant, W};

    /// `n` levels of `Emph` and `Strong` in turn around `x`. Each level has a
    /// space at each end.
    fn nested(n: usize) -> Vec<Inline> {
        let spaced = |inline| vec![Inline::Space, inline, Inline::Space];
        (0..n).fold(spaced(Inline::Str("x".into())), |inner, level| {
            spaced(if level % 2 == 0 {
                Inline::Emph(inner)
            } else {
                Inline::Strong(inner)
            })
        })
    }

    #[test]
    fn deeply_nested_delimited_inlines_render_linearly() {
        std::thread::Builder::new()
            .stack_size(1 << 28)
            .spawn(|| {
                for n in [500, 1_000, 2_000, 4_000] {
                    let marks = "***".repeat(n / 2);
                    let unbreakable_spaces = " ".repeat(n + 1);
                    let list = nested(n);
                    let heading = vec![Block::header(1, Attr::default(), list.clone())];
                    let blocks = vec![Block::Para(list)];
                    let mut options = options("markdown");
                    options.columns = 100_000;
                    for (blocks, text) in [
                        (blocks, format!("{marks}x{marks}\n")),
                        (
                            heading,
                            format!("# {unbreakable_spaces}{marks}x{marks}{unbreakable_spaces}\n"),
                        ),
                    ] {
                        let mut w = W::new(&options, Variant::Markdown, 2 * n + 10);
                        w.document(&blocks)
                            .expect("the nesting is within the limit");
                        let replayed = w.out.replayed;
                        assert!(replayed <= 8 * n, "{n}: {replayed} events");
                        let written = w.finish().expect("the output has no limit");
                        assert!(written == text, "{n}: {written}");
                        std::mem::forget(blocks);
                    }
                }
            })
            .map(|thread| thread.join().is_ok())
            .map_or_else(|_| unreachable!("the thread starts"), |ok| assert!(ok));
    }

    /// `n` notes, each in a paragraph of the note before it.
    fn note_chain(n: usize) -> Vec<Block> {
        let mut body = vec![Block::Para(vec![Inline::Str("end".into())])];
        for _ in 0..n {
            body = vec![Block::Para(vec![
                Inline::Str("n".into()),
                Inline::Note(body),
            ])];
        }
        body
    }

    #[test]
    fn nested_notes_are_copied_and_walked_once() {
        std::thread::Builder::new()
            .stack_size(1 << 28)
            .spawn(|| {
                for n in [1_000, 8_000] {
                    let blocks = note_chain(n);
                    let options = options("markdown");
                    let mut w = W::new(&options, Variant::Markdown, 4 * n + 10);
                    crate::NOTE_WALK.with(|count| count.set(0));
                    let text = w.document_doc(&blocks).map(|doc| doc.render(None));
                    let walked = crate::NOTE_WALK.with(std::cell::Cell::get);
                    let text = text.unwrap_or_default();
                    assert!(text.starts_with("n[^1]\n\n[^1]: n[^2]\n"), "{n}");
                    assert!(text.trim_end().ends_with(&format!("[^{n}]: end")), "{n}");
                    // The writer copies and checks the first note only. The
                    // inner notes take their content from it.
                    assert_eq!(w.note_copies, 1, "{n}");
                    // The depth check walks the 2n lists of the chain once,
                    // and each note finds its inner note in its own 2 lists.
                    // A walk for each inner note would visit about n² lists.
                    assert!(walked <= 4 * n + 8, "{n}: {walked} lists");
                    std::mem::forget(blocks);
                }
            })
            .map(|thread| thread.join().is_ok())
            .map_or_else(|_| unreachable!("the thread starts"), |ok| assert!(ok));
    }

    #[test]
    fn nested_notes_keep_the_numbers_of_pandoc() {
        // `pandoc -f native -t markdown`: the inner notes of the first note
        // come after the second note.
        let note = |inlines: Vec<Inline>| Inline::Note(vec![Block::Para(inlines)]);
        let s = |text: &str| Inline::Str(text.into());
        let blocks = vec![Block::Para(vec![
            s("a"),
            note(vec![s("b"), note(vec![s("c"), note(vec![s("d")])])]),
            s("e"),
            note(vec![s("f"), note(vec![s("g")])]),
        ])];
        let options = options("markdown");
        let mut w = W::new(&options, Variant::Markdown, 128);
        let text = w.document_doc(&blocks).map(|doc| doc.render(None));
        assert_eq!(
            text.unwrap_or_default(),
            "a[^1]e[^2]\n\n[^1]: b[^3]\n\n[^2]: f[^4]\n\n[^3]: c[^5]\n\n[^4]: g\n\n[^5]: d\n"
        );
    }

    #[test]
    fn a_note_counts_the_nesting_depth_of_its_position() {
        let quotes = |n: usize, inner: Vec<Block>| {
            (0..n).fold(inner, |inner, _| vec![Block::BlockQuote(inner)])
        };
        let body = quotes(100, vec![Block::Para(vec![Inline::Str("x".into())])]);
        let options = options("markdown");
        // The note alone is within the limit.
        let alone = vec![Block::Para(vec![Inline::Note(body.clone())])];
        assert!(
            W::new(&options, Variant::Markdown, 128)
                .document_doc(&alone)
                .is_ok()
        );
        // Behind 60 quotes, the note content goes past the limit.
        let deep = quotes(60, alone);
        let result = W::new(&options, Variant::Markdown, 128).document_doc(&deep);
        assert!(result.is_err_and(|e| e.to_string().contains("nested too deeply")));
    }

    fn options(format: &str) -> WriterOptions {
        let mut options = WriterOptions::default();
        options.extensions = default_extensions(format);
        options
    }

    #[test]
    fn reference_links_lookup_is_linear_at_scale() {
        use weavon_ast::Target;
        let mut opts = options("markdown");
        opts.reference_links = true;

        // 1. Many distinct links + repeated targets in one document.
        let n = 4_000usize;
        let mut inlines = Vec::with_capacity(n * 2);
        for i in 0..n {
            if i > 0 {
                inlines.push(Inline::Space);
            }
            inlines.push(Inline::link(
                Attr::default(),
                vec![Inline::Str(format!("link-{i}").into())],
                Target::new(format!("https://example.com/{i}"), ""),
            ));
        }
        let blocks = vec![Block::Para(inlines)];
        let mut w = W::new(&opts, Variant::Markdown, 128);
        let rendered = w.document_doc(&blocks).expect("render").render(None);
        assert!(rendered.contains("[link-0]"));
        assert!(rendered.contains(&format!("[link-{}]: https://example.com/{}", n - 1, n - 1)));
        let pending_probes = w.pending_target_index.probes.get();
        let label_probes = w.ref_label_index.probes.get();
        let target_probes = w.ref_target_index.probes.get();
        assert!(
            pending_probes <= 4 * n && label_probes <= 4 * n && target_probes <= 4 * n,
            "expected O(1) lookups per reference link for n={n}: pending={pending_probes}, label={label_probes}, target={target_probes}"
        );

        // 2. Many colliding text labels plus pre-claimed numeric labels to exercise
        //    both `ref_targets` and `next_free_number`.
        let m = 2_000usize;
        let mut colliding = Vec::with_capacity(m * 3);
        for i in 1..=500usize {
            colliding.push(Inline::link(
                Attr::default(),
                vec![Inline::Str(i.to_string().into())],
                Target::new(format!("https://num.example/{i}"), ""),
            ));
            colliding.push(Inline::Space);
        }
        for i in 0..m {
            if i > 0 {
                colliding.push(Inline::Space);
            }
            colliding.push(Inline::link(
                Attr::default(),
                vec![Inline::Str("same".into())],
                Target::new(format!("https://same.example/{i}"), ""),
            ));
        }
        let blocks2 = vec![Block::Para(colliding)];
        let mut w2 = W::new(&opts, Variant::Markdown, 128);
        let rendered2 = w2.document_doc(&blocks2).expect("render").render(None);
        assert!(rendered2.contains("[500]: https://num.example/500"));
        assert!(rendered2.contains("[501]: https://same.example/1"));
        let total = 500 + m;
        assert!(
            w2.ref_label_index.probes.get() <= 6 * total
                && w2.ref_target_index.probes.get() <= 6 * total
                && w2.pending_target_index.probes.get() <= 6 * total,
            "expected linear probes under colliding labels: label={}, target={}, pending={}",
            w2.ref_label_index.probes.get(),
            w2.ref_target_index.probes.get(),
            w2.pending_target_index.probes.get()
        );
    }
}
