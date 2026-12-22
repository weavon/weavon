use crate::CrateResult as Result;
use std::borrow::Cow;
use weavon_ast::{Attr, Format, Inline, MathType, QuoteType, Target};
use weavon_core::{Extension, FormatId, LogMessage, WrapOption};
use weavon_layout::{Doc, blankline, cr, hang, literal, nest, nowrap, space};

use super::nesting::{flatten, inlines_nest_within};
use super::{Image, Note, Writer};

fn escape(text: &str) -> Cow<'_, str> {
    if !text.contains(['\\', '*', '`', '_', '|']) {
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
            '_' => before || !next.is_some_and(char::is_alphanumeric),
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

fn wrap(start: &str, body: Doc, end: &str) -> Doc {
    literal(start) + body + literal(end)
}

impl Writer<'_> {
    pub(super) fn inlines(&mut self, text: &[Inline], depth: usize) -> Result<Doc> {
        self.check_limits(depth)?;
        let plain = |inline: &Inline| {
            matches!(
                inline,
                Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::LineBreak
            )
        };
        if text.iter().all(plain) {
            return self.inline_list(text, depth);
        }
        if !inlines_nest_within(text, self.max_depth() - depth) {
            return Err(super::too_deep());
        }
        let text = flatten(text, self.context, &mut self.repeat_bytes_left)?;
        self.inline_list(&text, depth)
    }

    fn inline_list(&mut self, text: &[Inline], depth: usize) -> Result<Doc> {
        self.check_limits(depth)?;
        let mut out = Doc::default();
        for inline in text {
            out += self.inline(inline, depth + 1)?;
        }
        Ok(out)
    }

    fn inline(&mut self, inline: &Inline, depth: usize) -> Result<Doc> {
        let smart = self.options.extensions.contains(Extension::Smart);
        let (start, content, end) = match inline {
            Inline::Str(s) => {
                let text = escape(s);
                return Ok(match smart.then(|| escape_smart(&text)).flatten() {
                    Some(smart) => literal(smart),
                    None => literal(text),
                });
            }
            Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => {
                return Ok(cr());
            }
            Inline::Space | Inline::SoftBreak => return Ok(space()),
            Inline::LineBreak => return Ok(cr()),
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
            Inline::Code(b) => return Ok(code(&b.0, &b.1)),
            Inline::Math(MathType::InlineMath, s) => {
                return Ok(literal(crate::concat_slices(&[":math:`", s, "`"])));
            }
            Inline::Math(MathType::DisplayMath, s) => {
                let math = if s.contains('\n') {
                    literal(".. math::") + blankline() + nest(3, literal(s))
                } else {
                    literal(crate::concat_slices(&[".. math:: ", s]))
                };
                return Ok(blankline() + math + blankline());
            }
            Inline::RawInline(b) if b.0 == FormatId::Rst => return Ok(literal(&b.1)),
            Inline::RawInline(b) if is_tex(&b.0) => {
                self.raw_tex = true;
                return Ok(literal(crate::concat_slices(&[":raw-latex:`", &b.1, "`"])));
            }
            Inline::RawInline(..) => {
                let text =
                    weavon_native::show_inline(inline, self.context.limits.max_nesting_depth);
                self.context.report(LogMessage::InlineNotRendered(text));
                return Ok(Doc::default());
            }
            Inline::Link(b) => {
                return if let [Inline::Image(image)] = b.1.as_slice() {
                    self.image(image, Some(&b.2.url), depth)
                } else {
                    self.link(&b.1, &b.2, depth)
                };
            }
            Inline::Image(b) => return self.image(b, None, depth),
            Inline::Note(blocks) => {
                self.check_limits(depth)?;
                self.notes.push(Note {
                    blocks: blocks.clone(),
                    depth,
                    table_level: self.table_level,
                });
                let number = crate::usize_str(self.notes.len());
                return Ok(literal(crate::concat_slices(&[" [", &number, "]_"])));
            }
        };
        Ok(wrap(start, self.inline_list(content, depth)?, end))
    }

    fn link(&mut self, label: &[Inline], target: &Target, depth: usize) -> Result<Doc> {
        let url = &target.url;
        if let Some(text) = super::uri::bare_link(label, url) {
            return Ok(literal(text));
        }
        let text = self.inline_list(label, depth)?;
        if self.options.reference_links {
            let indices = self.link_labels.indices(label);
            let mut known = indices.iter().filter_map(|index| self.links.get(*index));
            let known = known.find(|(known, _)| known == label);
            if known.is_none_or(|(_, known)| known == target) {
                if known.is_none() {
                    indices.push(self.links.len());
                    self.links.push((label.to_vec(), target.clone()));
                }
                return Ok(wrap("`", text, "`_"));
            }
        }
        Ok(wrap("`", text, &crate::concat_slices(&[" <", url, ">`__"])))
    }

    pub(super) fn link_definition(&mut self, label: &[Inline], url: &str) -> Result<Doc> {
        let mut name = nowrap(self.inline_list(label, 0)?);
        if name.render(None).contains(':') {
            name = wrap("`", name, "`");
        }
        Ok(wrap(".. _", name, &crate::concat_slices(&[": ", url])))
    }

    fn image(
        &mut self,
        (attr, label, Target { url, title }): &(Attr, Vec<Inline>, Target),
        target: Option<&weavon_ast::Text>,
        depth: usize,
    ) -> Result<Doc> {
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
            let name = crate::concat_slices(&["image", &crate::usize_str(self.image_number)]);
            image.label = vec![Inline::Str(name.into())];
            let indices = self.image_labels.indices(&image.label);
            indices.push(self.images.len());
            self.images.push(image.clone());
        } else if known.is_none() {
            indices.push(self.images.len());
            self.images.push(image.clone());
        }
        Ok(wrap("|", self.inline_list(&image.label, depth)?, "|"))
    }

    pub(super) fn image_definition(&mut self, image: &Image) -> Result<Doc> {
        let label = nowrap(self.inline_list(&image.label, 0)?);
        let end = crate::concat_slices(&["| image:: ", &image.url]);
        let options = image_options(&image.attr, None, image.target.as_deref());
        // A template removes the last line end of a body, but not inside `nest`.
        // Pandoc keeps that line end here.
        Ok(wrap(".. |", label, &end) + nest(0, cr() + options))
    }
}

fn is_mark(attr: &Attr) -> bool {
    attr.id.is_empty()
        && attr.attributes.is_empty()
        && matches!(attr.classes.as_slice(), [class] if class == "mark")
}

fn code(attr: &Attr, text: &str) -> Doc {
    if let Some(role) = attr
        .get("role")
        .filter(|_| attr.has_class("interpreted-text"))
    {
        return literal(crate::concat_slices(&[":", role, ":`", text, "`"]));
    }
    let text = text.trim_matches([' ', '\t', '\n', '\r']);
    literal(if text.contains('`') {
        crate::concat_slices(&[":literal:`", &escape(text), "`"])
    } else {
        crate::concat_slices(&["``", text, "``"])
    })
}

pub(super) fn image_options(
    attr: &Attr,
    figure: Option<(&Attr, Doc)>,
    target: Option<&str>,
) -> Doc {
    let mut out = Doc::default();
    let field = |parts: &[&str]| literal(crate::concat_slices(parts));
    let (aligns, class_field) = if let Some((figure, title)) = figure {
        if !figure.id.is_empty() {
            out += hang(3, literal("   name:"), space() + literal(&figure.id)) + cr();
        }
        if !title.is_empty() {
            out += hang(3, literal("   :alt:"), space() + title) + cr();
        }
        (
            ["align-left", "align-center", "align-right"],
            "   :figclass: ",
        )
    } else {
        (["align-top", "align-middle", "align-bottom"], "   :class: ")
    };
    match attr.classes.as_slice() {
        [] => {}
        [class] if aligns.contains(&class.as_str()) => {
            let align = class.strip_prefix("align-").unwrap_or(class);
            out += field(&["   :align: ", align]) + cr();
        }
        // A figure class has no use for an image in text.
        [class]
            if matches!(
                class.as_str(),
                "align-left" | "align-center" | "align-right"
            ) => {}
        classes => out += field(&[class_field, &classes.join(" ")]) + cr(),
    }
    if !attr.id.is_empty() {
        out = out.above(field(&["   :name: ", &attr.id]));
    }
    for name in ["width", "height"] {
        if let Some(value) = attr.get(name) {
            let percent = value.strip_suffix('%').and_then(|v| v.parse::<f64>().ok());
            let value = percent.map_or_else(|| value.to_owned(), |number| format!("{number:?}%"));
            out = out.above(field(&["   :", name, ": ", &value]));
        }
    }
    if let Some(target) = target {
        out = out.above(field(&["   :target: ", target]));
    }
    out
}

pub(super) fn is_tex(format: &Format) -> bool {
    format.0 == "tex" || format.0 == FormatId::Latex
}
