use crate::CrateResult as Result;
use crate::gather::{Put as _, one};
use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Format, Inline, MathType, QuoteType, Target};
use weavon_core::shared::is_haskell_alphanum;
use weavon_core::{Extension, FormatId, LogMessage, WrapOption};

use super::nesting::{flatten, inlines_nest_within, is_flat};
use super::page::{Lead, Page, Position};
use super::{Image, Note, Writer};

const PLAIN: u8 = 0;
/// A character that [`escape`] can change.
const MARK: u8 = 1;
/// An ASCII character that [`escape_smart`] can change.
const SMART: u8 = 2;
/// A character that is not printable ASCII.
const WIDE: u8 = 4;

static CLASSES: [u8; 256] = {
    let mut classes = [WIDE; 256];
    let mut byte = 0;
    while byte < 0x80 {
        classes[byte as usize] = match byte {
            b'\\' | b'*' | b'`' | b'_' | b'|' => MARK,
            b'-' | b'.' | b'"' | b'\'' => SMART,
            b' '..=b'~' => PLAIN,
            _ => WIDE,
        };
        byte += 1;
    }
    classes
};

fn class(byte: u8) -> u8 {
    CLASSES.copy_at(usize::from(byte))
}

fn escape(text: &str) -> Cow<'_, str> {
    if !text.bytes().any(|byte| class(byte) == MARK) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut prev = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let before = prev.is_none_or(|c: char| c.is_whitespace() || "-:/'\"<([{".contains(c));
        let next = chars.peek().copied();
        let marks = match c {
            '\\' => true,
            '_' => before || !next.is_some_and(is_haskell_alphanum),
            '*' | '`' | '|' if before => !next.is_some_and(char::is_whitespace),
            '*' | '`' | '|' => {
                next.is_none_or(|next| next.is_whitespace() || "-:/'\">)]}.,;!?".contains(next))
            }
            _ => false,
        };
        if marks {
            out.push('\\');
        }
        out.push(c);
        prev = Some(c);
    }
    Cow::Owned(out)
}

/// Returns `None` when `text` has no character that changes.
#[inline(never)]
fn escape_smart(mut text: &str) -> Option<String> {
    if !text.contains([
        '-', '.', '"', '\'', '\u{2019}', '\u{2026}', '\u{2013}', '\u{2014}',
    ]) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    while let Some(c) = text.chars().next() {
        text = weavon_core::shared::str_from(text, c.len_utf8());
        match c {
            '-' | '.' => {
                let run = text.bytes().take_while(|&next| next == c as u8).count();
                text = weavon_core::shared::str_from(text, run);
                let len = run + 1;
                let minimum = if c == '-' { 2 } else { 3 };
                if len >= minimum {
                    for _ in 0..=len - minimum {
                        out.push('\\');
                        out.push(c);
                    }
                    out.extend(std::iter::repeat_n(c, minimum - 1));
                } else {
                    out.extend(std::iter::repeat_n(c, len));
                }
            }
            '"' | '\'' => {
                out.push('\\');
                out.push(c);
            }
            '\u{2019}' => out.push('\''),
            '\u{2026}' => out.push_str("..."),
            '\u{2013}' => out.push_str("--"),
            '\u{2014}' => out.push_str("---"),
            _ => out.push(c),
        }
    }
    Some(out)
}

impl Writer<'_> {
    pub(super) fn inlines(&mut self, out: &mut Page, text: &[Inline], depth: usize) -> Result<()> {
        self.check_limits(depth)?;
        if is_flat(text, self.max_depth() - depth) {
            return self.inline_list(out, text, depth);
        }
        if !inlines_nest_within(text, self.max_depth() - depth) {
            return Err(super::too_deep());
        }
        let text = flatten(text, self.context, &mut self.repeat_bytes_left)?;
        self.inline_list(out, &text, depth)
    }

    fn inline_list(&mut self, out: &mut Page, text: &[Inline], depth: usize) -> Result<()> {
        self.check_limits(depth)?;
        for inline in text {
            match inline {
                Inline::Str(text) => self.text(out, text),
                Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => out.cr(),
                Inline::Space | Inline::SoftBreak => out.space(),
                Inline::LineBreak => out.cr(),
                _ => self.inline(out, inline, depth + 1)?,
            }
        }
        Ok(())
    }

    fn text(&self, out: &mut Page, text: &str) {
        let classes = text.bytes().fold(PLAIN, |all, byte| all | class(byte));
        if classes == PLAIN {
            if !text.is_empty() {
                out.ascii(text);
            }
            return;
        }
        let text = if classes & MARK == 0 {
            Cow::Borrowed(text)
        } else {
            escape(text)
        };
        let smart =
            classes & (SMART | WIDE) != 0 && self.options.extensions.contains(Extension::Smart);
        match smart.then(|| escape_smart(&text)).flatten() {
            Some(smart) => out.text(&smart),
            None => out.text(&text),
        }
    }

    /// Writes an inline that is not text, a space or a line break.
    #[inline(never)]
    fn inline(&mut self, out: &mut Page, inline: &Inline, depth: usize) -> Result<()> {
        let smart = self.options.extensions.contains(Extension::Smart);
        let (start, content, end) = match inline {
            Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::LineBreak => {
                return Ok(());
            }
            Inline::Emph(content) | Inline::Underline(content) => ("*", content, "*"),
            Inline::Strong(content) => ("**", content, "**"),
            Inline::Strikeout(content) => ("[STRIKEOUT:", content, "]"),
            Inline::Subscript(content) => (":sub:`", content, "`"),
            Inline::Superscript(content) => (":sup:`", content, "`"),
            Inline::SmallCaps(content) => ("", content, ""),
            Inline::Span(b) if is_mark(&b.0) => (":mark:`", &b.1, "`"),
            Inline::Span(b) => ("", &b.1, ""),
            Inline::Cite(b) => ("", &b.1, ""),
            Inline::Quoted(QuoteType::SingleQuote, content) if smart => ("'", content, "'"),
            Inline::Quoted(QuoteType::DoubleQuote, content) if smart => ("\"", content, "\""),
            Inline::Quoted(QuoteType::SingleQuote, content) => ("‘", content, "’"),
            Inline::Quoted(QuoteType::DoubleQuote, content) => ("“", content, "”"),
            Inline::Code(b) => {
                code(out, &b.0, &b.1);
                return Ok(());
            }
            Inline::Math(MathType::InlineMath, s) => {
                out.parts(&[":math:`", s, "`"]);
                return Ok(());
            }
            Inline::Math(MathType::DisplayMath, s) => {
                out.blankline();
                if s.contains('\n') {
                    out.ascii(".. math::");
                    out.blankline();
                    let nest = out.open_nest(3);
                    out.text(s);
                    out.close(nest);
                } else {
                    out.parts(&[".. math:: ", s]);
                }
                out.blankline();
                return Ok(());
            }
            Inline::RawInline(b) if b.0 == FormatId::Rst => {
                out.text(&b.1);
                return Ok(());
            }
            Inline::RawInline(b) if is_tex(&b.0) => {
                self.raw_tex = true;
                out.parts(&[":raw-latex:`", &b.1, "`"]);
                return Ok(());
            }
            Inline::RawInline(..) => {
                let text =
                    weavon_native::show_inline(inline, self.context.limits.max_nesting_depth);
                self.context.report(LogMessage::InlineNotRendered(text));
                return Ok(());
            }
            Inline::Link(b) => {
                return if let [Inline::Image(image)] = b.1.as_slice() {
                    self.image(out, image, Some(&b.2.url), depth)
                } else {
                    self.link(out, &b.1, &b.2, depth)
                };
            }
            Inline::Image(b) => return self.image(out, b, None, depth),
            Inline::Note(blocks) => {
                self.check_limits(depth)?;
                self.notes.put(Note {
                    blocks: blocks.clone(),
                    depth,
                    table_level: self.table_level,
                });
                let number = self.notes.len().to_string();
                out.parts(&[" [", &number, "]_"]);
                return Ok(());
            }
        };
        out.text(start);
        self.inline_list(out, content, depth)?;
        out.text(end);
        Ok(())
    }

    #[inline(never)]
    fn link(
        &mut self,
        out: &mut Page,
        label: &[Inline],
        target: &Target,
        depth: usize,
    ) -> Result<()> {
        let url = &target.url;
        if let Some(text) = super::uri::bare_link(label, url) {
            out.text(text);
            return Ok(());
        }
        out.ascii("`");
        self.inline_list(out, label, depth)?;
        if self.options.reference_links {
            let indices = self.link_labels.indices(label);
            let mut known = indices.iter().filter_map(|index| self.links.get(*index));
            let known = known.find(|(known, _)| known == label);
            if known.is_none_or(|(_, known)| known == target) {
                if known.is_none() {
                    indices.push(self.links.len());
                    self.links.put((label.to_vec(), target.clone()));
                }
                out.ascii("`_");
                return Ok(());
            }
        }
        out.parts(&[" <", url, ">`__"]);
        Ok(())
    }

    pub(super) fn link_definition(
        &mut self,
        out: &mut Page,
        label: &[Inline],
        url: &str,
    ) -> Result<()> {
        let name = out.record(&mut |out| {
            self.unbroken(out, &mut |out, writer| writer.inline_list(out, label, 0))
        })?;
        let name = name.tape;
        let limit = super::output_limit(self.context);
        let text = name.render_limited_with_stop(None, limit, self.context.layout_stop());
        let quote = if text.ok_or_else(super::too_long)?.contains(':') {
            "`"
        } else {
            ""
        };
        out.parts(&[".. _", quote]);
        out.append(&name);
        out.recycle(name);
        out.parts(&[quote, ": ", url]);
        Ok(())
    }

    fn image(
        &mut self,
        out: &mut Page,
        (attr, label, Target { url, title }): &(Attr, Vec<Inline>, Target),
        target: Option<&weavon_ast::Text>,
        depth: usize,
    ) -> Result<()> {
        let mut image = Image {
            label: label.clone(),
            attr: attr.clone(),
            url: url.clone(),
            title: title.clone(),
            target: target.cloned(),
        };
        let indices = self.image_labels.indices(label);
        let newest = indices.iter().rev();
        let mut known = newest.filter_map(|index| self.images.get(*index));
        let known = known.find(|old| old.label == image.label);
        let named = known.is_none_or(|old| *old == image);
        if label.is_empty() || !named {
            self.image_number += 1;
            let name = ["image", &self.image_number.to_string()].concat();
            image.label = one(Inline::Str(name.into()));
            let indices = self.image_labels.indices(&image.label);
            indices.push(self.images.len());
            self.images.push(image.clone());
        } else if known.is_none() {
            indices.push(self.images.len());
            self.images.push(image.clone());
        }
        out.ascii("|");
        self.inline_list(out, &image.label, depth)?;
        out.ascii("|");
        Ok(())
    }

    pub(super) fn image_definition(&mut self, out: &mut Page, image: &Image) -> Result<()> {
        out.ascii(".. |");
        self.unbroken(out, &mut |out, writer| {
            writer.inline_list(out, &image.label, 0)
        })?;
        out.parts(&["| image:: ", &image.url]);
        // A template removes the last line end of a body, but not inside `nest`.
        // Pandoc keeps that line end here.
        let nest = out.open_nest(0);
        out.cr();
        let start = out.position();
        let aligns = ["align-top", "align-middle", "align-bottom"];
        image_options(out, start, &image.attr, aligns, "   :class: ");
        if let Some(target) = &image.target {
            out.line_below(start);
            out.parts(&["   :target: ", target]);
        }
        out.close(nest);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn figure_options(
        &mut self,
        out: &mut Page,
        image: &Attr,
        figure: &Attr,
        (label, target): (&[Inline], &Target),
        depth: usize,
    ) -> Result<()> {
        let above = out.position();
        out.lead(Lead::Line);
        let start = out.position();
        if !figure.id.is_empty() {
            out.ascii("   name:");
            let nest = out.open_nest(3);
            out.space();
            out.text(&figure.id);
            out.close(nest);
            out.cr();
        }
        let alt = out.position();
        out.lead(Lead::Text("   :alt:"));
        let nest = out.open_nest(3);
        out.lead(Lead::Space);
        if label.is_empty() {
            out.text(&target.title);
        } else {
            self.inlines(out, label, depth)?;
        }
        if out.wrote_since(alt) {
            out.close(nest);
            out.cr();
        }
        let aligns = ["align-left", "align-center", "align-right"];
        image_options(out, start, image, aligns, "   :figclass: ");
        out.wrote_since(above);
        Ok(())
    }
}

fn is_mark(attr: &Attr) -> bool {
    attr.id.is_empty()
        && attr.attributes.is_empty()
        && matches!(attr.classes.as_slice(), [class] if class == "mark")
}

fn code(out: &mut Page, attr: &Attr, text: &str) {
    if let Some(role) = attr
        .get("role")
        .filter(|_| attr.has_class("interpreted-text"))
    {
        out.parts(&[":", role, ":`", text, "`"]);
        return;
    }
    let text = text.trim_matches([' ', '\t', '\n', '\r']);
    if text.contains('`') {
        out.parts(&[":literal:`", &escape(text), "`"]);
    } else {
        out.parts(&["``", text, "``"]);
    }
}

fn image_options(
    out: &mut Page,
    start: Position,
    attr: &Attr,
    aligns: [&str; 3],
    class_field: &str,
) {
    match attr.classes.as_slice() {
        [] => {}
        [class] if aligns.contains(&class.as_str()) => {
            let align = class.strip_prefix("align-").unwrap_or(class);
            out.parts(&["   :align: ", align]);
            out.cr();
        }
        // A figure class has no use for an image in text.
        [class]
            if matches!(
                class.as_str(),
                "align-left" | "align-center" | "align-right"
            ) => {}
        classes => {
            out.parts(&[class_field, &classes.join(" ")]);
            out.cr();
        }
    }
    if !attr.id.is_empty() {
        out.line_below(start);
        out.parts(&["   :name: ", &attr.id]);
    }
    for name in ["width", "height"] {
        if let Some(value) = attr.get(name) {
            let percent = value.strip_suffix('%').and_then(|v| v.parse::<f64>().ok());
            let value = percent.map_or_else(|| value.to_owned(), |number| format!("{number:?}%"));
            out.line_below(start);
            out.parts(&["   :", name, ": ", &value]);
        }
    }
}

fn is_tex(format: &Format) -> bool {
    format.0 == "tex" || format.0 == FormatId::Latex
}
