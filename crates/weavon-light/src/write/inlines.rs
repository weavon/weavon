use crate::CrateResult as Result;
use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Format as RawFormat, Inline, MathType, QuoteType, Target, Text};
use weavon_core::FormatId;
use weavon_core::WrapOption;
use weavon_core::shared::stringify;
use weavon_layout::sink::TapeEvent;
use weavon_layout::{Sink, chomp, doc_to_tape, tape_to_doc};
use weavon_markdown_writer::{autolink_label, escape_uri};

use super::vimdoc::{dimension_pixels, vim_help, vim_url};
use super::{Note, State};
use crate::{ByteSets, Format, output_limit};

pub(super) const EMPTY_VERBATIM: &str = "<verbatim></verbatim>";

impl<'a, 'd> State<'a, 'd> {
    pub(super) fn inlines(&mut self, xs: &'d [Inline], out: &mut Sink) -> Result<()> {
        if self.format == Format::Muse {
            self.muse_inlines(xs, out)?;
            return Ok(());
        }
        for x in xs {
            self.inline(x, out)?;
        }
        Ok(())
    }

    /// Returns whether emphasis after the inlines needs a tag.
    fn muse_inlines(&mut self, xs: &'d [Inline], out: &mut Sink) -> Result<bool> {
        let mut index = 0;
        let mut tag_next = false;
        while let Some(x) = xs.get(index) {
            let start = index;
            index += 1;
            let tag_before = if is_empty_str(x) {
                tag_next
            } else {
                std::mem::take(&mut tag_next)
            };
            if start == 0 && !self.in_inline && matches!(x, Inline::Space | Inline::SoftBreak) {
                out.text(EMPTY_VERBATIM);
            }
            if !matches!(x, Inline::Str(text) if !text.is_empty())
                && let Some((parts, end)) = self.muse_emphasis_run(xs, start)?
            {
                index = end;
                let next = xs.at(end..).iter().find(|x| !is_empty_str(x));
                let mut tag = tag_before || muse_emph_tag(next) || muse_loose(&parts);
                // A strong run does not convert the math after it. The body goes
                // first, so that the warnings stay in document order.
                let body = if !tag && let Some(Inline::Math(kind, tex)) = next {
                    out.begin();
                    self.muse_parts(&parts, out)?;
                    let body = out.end();
                    tag = self
                        .muse_math(*kind, tex)?
                        .starts_with(char::is_alphanumeric);
                    Some(body)
                } else {
                    None
                };
                let (open, close) = match (!matches!(x, Inline::Strong(_)), tag) {
                    (true, true) => ("<em>", "</em>"),
                    (true, false) => ("*", "*"),
                    (false, true) => ("<strong>", "</strong>"),
                    (false, false) => ("**", "**"),
                };
                tag_next = !tag;
                out.text(open);
                if let Some(body) = body {
                    out.append(&body);
                    out.recycle(body);
                } else {
                    self.muse_parts(&parts, out)?;
                }
                out.text(close);
                continue;
            }
            match x {
                Inline::Math(kind, tex) => {
                    // Math written as one emphasis joined the emphasis run
                    // above. Other math reads like a word next to emphasis.
                    let rendered = self.muse_math(*kind, tex)?;
                    tag_next = rendered.ends_with(char::is_alphanumeric);
                    out.text(&rendered);
                    continue;
                }
                Inline::Underline(ys) => {
                    let prev_inline = std::mem::replace(&mut self.in_inline, true);
                    out.text("_");
                    tag_next = self.muse_inlines(ys, out)?;
                    out.text("_");
                    self.in_inline = prev_inline;
                    continue;
                }
                Inline::Str(text) if !text.is_empty() => {
                    // A space after the word clears the tag, so the word needs no
                    // scan.
                    tag_next = !matches!(xs.get(index), Some(Inline::Space))
                        && text.ends_with(char::is_alphanumeric)
                        && !muse_verbatim(text);
                    if text.strip_prefix('>').is_some_and(|rest| {
                        rest.is_empty() || rest.starts_with(char::is_whitespace)
                    }) && (start == 0
                        || matches!(xs.get(start - 1), Some(Inline::LineBreak))
                        || self.options.wrap_text == WrapOption::WrapPreserve
                            && matches!(xs.get(start - 1), Some(Inline::SoftBreak)))
                    {
                        out.text(EMPTY_VERBATIM);
                    }
                    // A line that starts like a rule, or like a list marker inside
                    // a list item or definition, is escaped as Pandoc does.
                    if !self.muse_line_block
                        && (muse_rule(text) || !self.list.is_empty() && muse_list_marker(text))
                        && xs[..start]
                            .iter()
                            .rev()
                            .find(|x| !is_empty_str(x))
                            .map_or(!self.in_inline, |x| matches!(x, Inline::LineBreak))
                        && xs[index..]
                            .iter()
                            .find(|x| !is_empty_str(x))
                            .is_none_or(|x| matches!(x, Inline::Space | Inline::LineBreak))
                    {
                        out.text(EMPTY_VERBATIM);
                    }
                }
                Inline::Code(b) => {
                    let mut text = b.1.to_string();
                    while let Some(Inline::Code(next)) = xs.get(index) {
                        text.push_str(&next.1);
                        index += 1;
                    }
                    // Like emphasis, code next to a word takes a tag.
                    let next = xs.at(index..).iter().find(|x| !is_empty_str(x));
                    muse_code(&text, tag_before || muse_emph_tag(next), out);
                    continue;
                }
                Inline::Space | Inline::SoftBreak
                    if matches!(xs.get(index), Some(Inline::Note(_))) =>
                {
                    out.text(" ");
                    continue;
                }
                _ => {}
            }
            self.inline(x, out)?;
        }
        Ok(tag_next)
    }

    fn muse_parts(&mut self, parts: &[MusePart<'d>], out: &mut Sink) -> Result<()> {
        let prev_inline = std::mem::replace(&mut self.in_inline, true);
        for part in parts {
            match part {
                MusePart::Inlines(part) => self.inlines(part, out)?,
                MusePart::Math(text) => out.text(text),
            }
        }
        self.in_inline = prev_inline;
        Ok(())
    }

    fn space(&self, out: &mut Sink) {
        if self.nowrap || matches!(self.format, Format::T2t | Format::Textile) {
            out.text(" ");
        } else {
            out.space();
        }
    }

    pub(super) fn inline(&mut self, x: &'d Inline, out: &mut Sink) -> Result<()> {
        use Format::*;
        let f = self.format;
        match x {
            Inline::Str(s) => out.text(&escape(f, s)),
            Inline::Space => self.space(out),
            Inline::SoftBreak
                if f != Textile && self.options.wrap_text == WrapOption::WrapPreserve =>
            {
                out.cr();
            }
            Inline::SoftBreak => self.space(out),
            Inline::LineBreak => match f {
                Muse => {
                    out.text("<br>");
                    if !self.muse_single_line {
                        out.cr();
                    }
                }
                T2t => out.text("\\\\\n"),
                Textile | Vimdoc => out.newline(),
                _ => out.cr(),
            },
            Inline::Emph(xs) => {
                let mark = match f {
                    Textile => "_",
                    Muse => "*",
                    T2t => "//",
                    Haddock => "/",
                    _ => "",
                };
                self.enclose(xs, mark, mark, out)?;
            }
            Inline::Strong(xs) => {
                let mark = match f {
                    Textile => "*",
                    Muse | T2t => "**",
                    Haddock => "__",
                    _ => "",
                };
                self.enclose(xs, mark, mark, out)?;
            }
            Inline::Underline(xs) => {
                let mark = match f {
                    Textile => "+",
                    T2t => "__",
                    Muse => "_",
                    Haddock => "/",
                    _ => "",
                };
                self.enclose(xs, mark, mark, out)?;
            }
            Inline::Strikeout(xs) => {
                let (open, close) = match f {
                    Textile => ("-", "-"),
                    Muse => ("<del>", "</del>"),
                    T2t => ("--", "--"),
                    Haddock => ("~~", "~~"),
                    _ => ("", ""),
                };
                self.enclose(xs, open, close, out)?;
            }
            Inline::Superscript(xs) => {
                let (open, close) = match f {
                    Textile => ("[^", "^]"),
                    Muse | T2t => ("<sup>", "</sup>"),
                    _ => ("", ""),
                };
                self.enclose(xs, open, close, out)?;
            }
            Inline::Subscript(xs) => {
                let (open, close) = match f {
                    Textile => ("[~", "~]"),
                    Muse | T2t => ("<sub>", "</sub>"),
                    _ => ("", ""),
                };
                self.enclose(xs, open, close, out)?;
            }
            Inline::SmallCaps(xs) => {
                let mark = if f == Muse { "*" } else { "" };
                self.enclose(xs, mark, mark, out)?;
            }
            Inline::Quoted(kind, xs) => {
                let (open, close) = match (f, kind) {
                    (Muse | T2t | Haddock, QuoteType::SingleQuote) => ("‘", "’"),
                    (Muse | T2t | Haddock, QuoteType::DoubleQuote) => ("“", "”"),
                    (_, QuoteType::SingleQuote) => ("'", "'"),
                    (_, QuoteType::DoubleQuote) => ("\"", "\""),
                };
                self.enclose(xs, open, close, out)?;
            }
            Inline::Code(b) => {
                let (attr, s) = &**b;
                code_markup(f, attr, s, out);
            }
            Inline::Math(kind, s) if f == Muse => out.text(&self.math(*kind, s)?),
            Inline::Math(kind, s) => math_markup(f, *kind, s, out),
            Inline::RawInline(b) => {
                let (format, s) = &**b;
                raw_inline(f, format, s, out);
            }
            Inline::Link(b) => {
                let (attr, xs, target) = &**b;
                self.link(attr, xs, target, out)?;
            }
            Inline::Image(b) => {
                let (attr, xs, target) = &**b;
                out.text(&self.image(attr, xs, target)?);
            }
            Inline::Note(blocks) => self.note(blocks, out)?,
            Inline::Span(b) if f == Textile && b.0.has_class("underline") => {
                self.enclose(&b.1, "+", "+", out)?;
            }
            Inline::Span(b) if f == Muse => {
                let (attr, xs) = &**b;
                if !attr.id.is_empty() {
                    out.text_parts(&["#", &attr.id]);
                    if !xs.is_empty() {
                        out.text(" ");
                    }
                }
                if attr.id.is_empty() || !xs.is_empty() {
                    match attr.classes.first() {
                        Some(class) => out.text_parts(&["<class name=\"", class, "\">"]),
                        None => out.text("<class>"),
                    }
                    self.inlines(xs, out)?;
                    out.text("</class>");
                }
            }
            Inline::Span(b) if f == Haddock && !b.0.id.is_empty() && b.1.is_empty() => {
                out.text_parts(&["#", &b.0.id, "#"]);
            }
            Inline::Span(b) => self.inlines(&b.1, out)?,
            Inline::Cite(b) => self.inlines(&b.1, out)?,
        }
        Ok(())
    }

    fn note(&mut self, blocks: &'d [Block], out: &mut Sink) -> Result<()> {
        use Format::*;
        let f = self.format;
        if f == T2t {
            out.begin();
            self.blocks(blocks, out)?;
            let body = out.end();
            let mut opens = None;
            let mut closes = false;
            body.for_each_event(|event| {
                let text = if let TapeEvent::Text(text, _) = event {
                    text
                } else {
                    " "
                };
                let edge = |c: char| !c.is_whitespace();
                opens.get_or_insert(text.starts_with(edge));
                closes = text.ends_with(edge);
            });
            if closes && opens == Some(true) {
                out.text("(");
                out.append(&body);
                out.text(")");
                out.recycle(body);
                return Ok(());
            }
            let doc = chomp(tape_to_doc(&body));
            out.recycle(body);
            // White space at either end of a txt2tags note is dropped.
            let text = super::render_unwrapped(&doc, self.budget)?;
            let trimmed = text.trim_matches(char::is_whitespace);
            out.text("(");
            if trimmed.len() == text.len()
                && let Some(body) = doc_to_tape(&doc)
            {
                out.append(&body);
            } else {
                out.text(trimmed);
            }
            out.text(")");
            return Ok(());
        }
        self.notes.push(Note {
            blocks,
            compact: f == Textile && !self.list.is_empty(),
        });
        let n = self.notes.len() as u64;
        let reference = match f {
            Haddock => weavon_data::wrap_u64("<#notes [", n, "]>"),
            // The space before a Vimdoc reference merges with a space
            // before it and goes away at the start of a line.
            Vimdoc => {
                self.space(out);
                weavon_data::wrap_u64("|footnote", n, "|")
            }
            _ => weavon_data::wrap_u64("[", n, "]"),
        };
        out.text(&reference);
        Ok(())
    }

    fn enclose(
        &mut self,
        xs: &'d [Inline],
        before: &str,
        after: &str,
        out: &mut Sink,
    ) -> Result<()> {
        let prev = std::mem::replace(&mut self.in_inline, true);
        out.text(before);
        self.inlines(xs, out)?;
        out.text(after);
        self.in_inline = prev;
        Ok(())
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Result<String> {
        use weavon_archive::xml::{XmlLimits, XmlNode, XmlOptions, parse_fragment};
        let mut options = self.options.clone();
        options.template = None;
        options.wrap_text = WrapOption::WrapNone;
        options.html_math_method = weavon_core::HtmlMathMethod::PlainMath;
        let html = weavon_html::render_blocks(
            &[Block::Plain(vec![Inline::Math(
                kind,
                weavon_core::shared::text_from(tex),
            )])],
            &options,
            self.context,
        )?;
        let xml = parse_fragment(
            &html,
            &XmlLimits::from_conversion_limits(&self.context.conversion_limits()),
            XmlOptions {
                html_entities: true,
                ..Default::default()
            },
        );
        let Ok(xml) = xml else {
            return self.rendered(self.budget, &mut |_, out| {
                out.text(tex);
                Ok(())
            });
        };
        let mut out = Sink::new(None, self.budget);
        let mut pending = xml
            .nodes
            .iter()
            .rev()
            .map(|node| (Some(node), ""))
            .collect::<Vec<_>>();
        while let Some((node, close)) = pending.pop() {
            match node {
                None if close == "*"
                    && matches!(pending.last(), Some((Some(XmlNode::Element(next)), _))
                    if matches!(next.name.local.as_str(), "em" | "i")) =>
                {
                    let next_emphasis = pending.pop();
                    if let Some((Some(XmlNode::Element(next)), _)) = next_emphasis {
                        pending.push((None, "*"));
                        pending.extend(next.children.iter().rev().map(|node| (Some(node), "")));
                    }
                }
                None => out.text(close),
                Some(XmlNode::Text(text)) => {
                    if self.format == Format::Muse && text.contains(['=', '*', '[', ']']) {
                        out.text_parts(&["<verbatim>", text, "</verbatim>"]);
                    } else {
                        out.text(text);
                    }
                }
                Some(XmlNode::Element(element)) => {
                    let (start, close) = match (self.format, element.name.local.as_str()) {
                        (Format::Muse, "em" | "i") => ("*", "*"),
                        (_, "strong" | "b") => ("**", "**"),
                        (_, "sub") => ("<sub>", "</sub>"),
                        (_, "sup") => ("<sup>", "</sup>"),
                        _ => ("", ""),
                    };
                    out.text(start);
                    pending.push((None, close));
                    pending.extend(element.children.iter().rev().map(|node| (Some(node), "")));
                }
            }
        }
        out.finish().ok_or_else(|| output_limit().into())
    }

    /// Numbers the notes of a link label that the output does not show.
    fn hidden_label(&mut self, xs: &'d [Inline], out: &mut Sink) -> Result<()> {
        out.begin();
        self.label(xs, out)?;
        let label = out.end();
        out.recycle(label);
        Ok(())
    }

    fn label(&mut self, xs: &'d [Inline], out: &mut Sink) -> Result<()> {
        if self.format != Format::Muse {
            return self.inlines(xs, out);
        }
        for x in xs {
            match x {
                Inline::Str(text) if text.contains(['[', ']']) => {
                    out.text_parts(&["<verbatim>", text, "</verbatim>"]);
                }
                _ => self.inline(x, out)?,
            }
        }
        Ok(())
    }

    fn link(
        &mut self,
        attr: &Attr,
        xs: &'d [Inline],
        target: &Target,
        out: &mut Sink,
    ) -> Result<()> {
        let url = target.url.as_str();
        let plain = stringify(xs);
        let mail = url.strip_prefix("mailto:");
        let auto = plain == url || mail == Some(plain.as_str());
        match self.format {
            Format::Textile => {
                let same = plain == url;
                out.text("\"");
                if !(attr.classes.is_empty() || same && attr.classes == ["uri"]) {
                    out.text_parts(&["(", &attr.classes.join(" "), ")"]);
                }
                if same {
                    self.hidden_label(xs, out)?;
                    out.text("$");
                } else {
                    self.label(xs, out)?;
                }
                out.text_parts(&["\":", url]);
            }
            Format::Muse if auto && mail.is_none() || xs.is_empty() => {
                self.hidden_label(xs, out)?;
                out.text_parts(&["[[", url, "]]"]);
            }
            Format::Muse => {
                out.text_parts(&["[[", url, "]["]);
                self.label(xs, out)?;
                out.text("]]");
            }
            Format::T2t if auto => {
                self.hidden_label(xs, out)?;
                if mail.is_some() {
                    out.text_parts(&["<", &plain, ">"]);
                } else {
                    out.text(&plain);
                }
            }
            Format::T2t => {
                out.text("[");
                self.label(xs, out)?;
                out.text_parts(&[" ", url.strip_prefix('/').unwrap_or(url), "]"]);
            }
            Format::Haddock
                if matches!(xs, [Inline::Str(text)] if escape_uri(text) == url)
                    && autolink_label(url).is_some() =>
            {
                out.text_parts(&["<", url, ">"]);
            }
            Format::Haddock => {
                out.text_parts(&["<", url, " "]);
                out.text(&escape(Format::Haddock, &plain));
                out.text(">");
            }
            Format::Vimdoc => {
                // Only a URL with a known scheme reads as an autolink, and
                // only when the label is the bare URL text.
                let auto = auto
                    && matches!(xs, [Inline::Str(_)])
                    && url
                        .split_once(':')
                        .is_some_and(|(scheme, _)| weavon_core::shared::is_uri_scheme(scheme));
                if !auto && !xs.is_empty() {
                    self.label(xs, out)?;
                    self.space(out);
                }
                match vim_url(url) {
                    Some(tag) => out.text_parts(&["|", &tag, "|"]),
                    None => out.text(mail.unwrap_or(url)),
                }
            }
            Format::Opml => self.label(xs, out)?,
        }
        Ok(())
    }

    fn image(&mut self, attr: &Attr, xs: &'d [Inline], target: &Target) -> Result<String> {
        let url = &target.url;
        let alt = if self.format == Format::Haddock {
            stringify(xs).into_string()
        } else {
            self.rendered(self.budget, &mut |state, out| state.inlines(xs, out))?
        };
        let title: &str =
            if target.title.is_empty() || self.format == Format::Haddock && !alt.is_empty() {
                &alt
            } else {
                &target.title
            };
        let dimension = |name| {
            attr.get(name)
                .and_then(weavon_html::shared::Dimension::parse)
        };
        Ok(match self.format {
            Format::Textile => {
                let (width, height) = (dimension("width"), dimension("height"));
                let style = if width.is_none() && height.is_none() {
                    String::new()
                } else {
                    let css = |value: Option<weavon_html::shared::Dimension>| {
                        value.map_or_else(
                            || "auto".into(),
                            |value| {
                                dimension_pixels(&value, self.options.dpi).map_or_else(
                                    || value.css(),
                                    |pixels| weavon_data::concat2(&pixels, "px"),
                                )
                            },
                        )
                    };
                    weavon_data::concat5("{width:", &css(width), ";height:", &css(height), ";}")
                };
                if title.is_empty() {
                    weavon_data::concat4("!", &style, url, "!")
                } else {
                    weavon_data::concat_slices(&["!", &style, url, "(", title, ")!"])
                }
            }
            Format::Muse => {
                if title.is_empty() {
                    weavon_data::concat3("[[", url, "]]")
                } else {
                    weavon_data::concat5("[[", url, "][", title, "]]")
                }
            }
            Format::T2t => {
                let pixels = |name| {
                    dimension(name).and_then(|value| dimension_pixels(&value, self.options.dpi))
                };
                let size = match (pixels("width"), pixels("height")) {
                    (width, Some(height)) => {
                        weavon_data::concat4("?", width.as_deref().unwrap_or("0"), "x", &height)
                    }
                    (Some(width), None) => weavon_data::concat2("?", &width),
                    (None, None) => String::new(),
                };
                if title.is_empty() {
                    weavon_data::concat4("[", url, &size, "]")
                } else {
                    weavon_data::concat_slices(&["[", url, &size, "|", title, "]"])
                }
            }
            Format::Haddock => {
                if title.is_empty() {
                    weavon_data::concat3("<<", url, ">>")
                } else {
                    weavon_data::concat5("<<", url, " ", title, ">>")
                }
            }
            _ => String::new(),
        })
    }
}

fn code_markup(f: Format, attr: &Attr, s: &str, out: &mut Sink) {
    use Format::*;
    match f {
        Textile => out.text_parts(&["@", s, "@"]),
        Muse => muse_code(s, false, out),
        T2t => out.text_parts(&["``", s, "``"]),
        Haddock if attr.has_class("identifier") => out.text_parts(&["'", s, "'"]),
        Haddock if attr.has_class("module") => out.text_parts(&["\"", s, "\""]),
        Haddock => out.text_parts(&["@", &escape(f, s), "@"]),
        Vimdoc => match vim_help(s) {
            Some(topic) => out.text_parts(&["|", topic, "|"]),
            None => out.text_parts(&["`", s, "`"]),
        },
        Opml => out.text(s),
    }
}

fn math_markup(f: Format, kind: MathType, s: &str, out: &mut Sink) {
    use Format::*;
    let (open, close) = match (f, kind) {
        (Textile, _) => {
            let text = weavon_html::shared::escape_text(s, false).replace('"', "&quot;");
            out.text_parts(&["<span class=\"math\">", &text, "</span>"]);
            return;
        }
        (Haddock, MathType::DisplayMath) => ("\\[", "\\]"),
        (Haddock, MathType::InlineMath) => ("\\(", "\\)"),
        (Vimdoc, _) => ("`$", "$`"),
        (T2t, MathType::DisplayMath) => ("$$", "$$"),
        (T2t, MathType::InlineMath) => ("$", "$"),
        (Muse | Opml, _) => ("", ""),
    };
    out.text_parts(&[open, s, close]);
}

fn raw_inline(f: Format, format: &RawFormat, s: &str, out: &mut Sink) {
    use Format::*;
    let format = format.as_str();
    if f == Muse && format != FormatId::Muse {
        out.text_parts(&["<literal style=\"", format, "\">", s, "</literal>"]);
    } else if f == T2t && format.eq_ignore_ascii_case(FormatId::Html.as_str()) {
        // txt2tags passes tagged text through between doubled quotes.
        out.text_parts(&["\"\"", s, "\"\""]);
    } else if format == FormatId::Html && f == Textile || Format::get(format) == Some(f) {
        out.text(s);
    }
}

fn muse_emph_tag(next: Option<&Inline>) -> bool {
    matches!(next, Some(Inline::Str(text)) if text.starts_with(char::is_alphanumeric)
        || muse_verbatim(text))
}

/// One piece of a Muse emphasis run: the contents of an emphasis node, or
/// the text of math that renders as one emphasis.
enum MusePart<'d> {
    Inlines(&'d [Inline]),
    Math(String),
}

impl<'d> State<'_, 'd> {
    /// Collects the emphasis nodes from `start` on that Muse writes as one
    /// emphasis. Math that renders as one emphasis joins a run of emphasis.
    /// Returns `None` when the node at `start` does not open a run.
    fn muse_emphasis_run(
        &mut self,
        xs: &'d [Inline],
        start: usize,
    ) -> Result<Option<(Vec<MusePart<'d>>, usize)>> {
        let emph = !matches!(xs.get(start), Some(Inline::Strong(_)));
        let mut parts = Vec::new();
        let mut end = start;
        for (i, x) in xs.iter().enumerate().skip(start) {
            match x {
                Inline::Emph(items) | Inline::SmallCaps(items) if emph => {
                    parts.push(MusePart::Inlines(items.as_slice()));
                }
                Inline::Strong(items) if !emph => parts.push(MusePart::Inlines(items.as_slice())),
                Inline::Math(kind, tex) if emph => match self.muse_math_emphasis(*kind, tex)? {
                    Some(inner) => parts.push(MusePart::Math(inner)),
                    None => break,
                },
                x if is_empty_str(x) => continue,
                _ => break,
            }
            end = i + 1;
        }
        Ok((!parts.is_empty()).then_some((parts, end)))
    }

    /// Returns the text inside `*…*` when math renders as one emphasis.
    fn muse_math_emphasis(&mut self, kind: MathType, tex: &'d Text) -> Result<Option<String>> {
        let rendered = self.muse_math(kind, tex)?;
        Ok(muse_single_emphasis(&rendered).map(str::to_owned))
    }

    /// Converts each math node once, so it reports each warning once.
    fn muse_math(&mut self, kind: MathType, tex: &'d Text) -> Result<String> {
        let key = std::ptr::from_ref(tex);
        if let Some(rendered) = self.muse_maths.get(&key) {
            return Ok(rendered.clone());
        }
        let rendered = self.math(kind, tex)?;
        self.muse_maths.insert(key, rendered.clone());
        Ok(rendered)
    }
}

/// Returns the text inside `*…*` when the rendered math is one emphasis.
fn muse_single_emphasis(rendered: &str) -> Option<&str> {
    let inner = rendered.strip_prefix('*')?.strip_suffix('*')?;
    (!inner.is_empty() && !inner.contains(['*', '<', '\n'])).then_some(inner)
}

/// Tells whether a word reads as a Muse rule: four or more dashes.
fn muse_rule(text: &str) -> bool {
    text.len() >= 4 && text.bytes().all(|b| b == b'-')
}

/// Tells whether a word reads as a Muse list marker: a dash, or digits,
/// lowercase letters or one uppercase letter before a period.
fn muse_list_marker(text: &str) -> bool {
    if text == "-" {
        return true;
    }
    let Some(label) = text.strip_suffix('.') else {
        return false;
    };
    !label.is_empty()
        && (label.bytes().all(|b| b.is_ascii_digit())
            || label.bytes().all(|b| b.is_ascii_lowercase())
            || label.len() == 1 && label.bytes().all(|b| b.is_ascii_uppercase()))
}

fn is_empty_str(x: &Inline) -> bool {
    matches!(x, Inline::Str(text) if text.is_empty())
}

/// Tells whether emphasis contents are empty or start or end with white
/// space, which Muse cannot mark with `*`, so Pandoc writes a tag.
fn muse_loose(parts: &[MusePart<'_>]) -> bool {
    fn loose(x: Option<Option<&Inline>>, edge: fn(&str) -> Option<char>) -> bool {
        match x {
            None | Some(Some(Inline::Space | Inline::SoftBreak)) => true,
            Some(Some(Inline::Str(text))) => edge(text).is_some_and(char::is_whitespace),
            _ => false,
        }
    }
    // Math text never starts or ends with white space, so it stands in as
    // `None`.
    let nodes = || {
        parts
            .iter()
            .flat_map(|part| match part {
                MusePart::Inlines(items) => items.iter().map(Some).collect::<Vec<_>>(),
                MusePart::Math(_) => vec![None],
            })
            .filter(|x| !x.is_some_and(is_empty_str))
    };
    loose(nodes().next(), |text| text.chars().next())
        || loose(nodes().next_back(), |text| text.chars().next_back())
}

/// Writes Muse code as `=…=`, or as a `<code>` tag when `tag` is set or the
/// text cannot sit between `=` marks.
fn muse_code(s: &str, tag: bool, out: &mut Sink) {
    if tag
        || s.is_empty()
        || s.contains('=')
        || s.starts_with(char::is_whitespace)
        || s.ends_with(char::is_whitespace)
    {
        out.text_parts(&["<code>", s, "</code>"]);
    } else {
        out.text_parts(&["=", s, "="]);
    }
}

/// Tells whether a Muse word needs `<verbatim>`, because it holds markup
/// characters or a `::` that would read as a definition.
fn muse_verbatim(text: &str) -> bool {
    text.bytes()
        .any(|byte| matches!(byte, b'*' | b'=' | b'#' | b'<' | b'|'))
        || text.contains("::")
}

/// The bytes that can start text that a format escapes.
const ESCAPED: ByteSets = ByteSets::new(&[
    (Format::Textile, b"<>&\"*+-@_|\xe2"),
    (Format::Muse, b"*=#<|:"),
    (Format::T2t, b"-*/_`"),
    (Format::Haddock, b"/'`\"@<\\"),
    (Format::Vimdoc, b"\xe2"),
]);

fn escape(format: Format, s: &str) -> Cow<'_, str> {
    if !s.bytes().any(|byte| ESCAPED.has(format, byte)) {
        return Cow::Borrowed(s);
    }
    if format == Format::T2t {
        return t2t_escape(s);
    }
    if format == Format::Muse {
        if !muse_verbatim(s) {
            return Cow::Borrowed(s);
        }
        let text = s.replace("</verbatim>", "<</verbatim><verbatim>/verbatim>");
        return Cow::Owned(weavon_data::concat3("<verbatim>", &text, "</verbatim>"));
    }
    let mut out = String::with_capacity(s.len() + 8);
    let mut copied = 0;
    for (at, c) in s.char_indices() {
        let Some(escaped) = escape_of(format, c) else {
            continue;
        };
        out.push_str(s.at(copied..at));
        copied = at + c.len_utf8();
        match escaped {
            Escaped::Text(text) => out.push_str(text),
            Escaped::NumericReference => {
                out.push_str(&weavon_data::wrap_u64("&#", u64::from(c), ";"));
            }
            Escaped::BackslashBefore => {
                out.push('\\');
                out.push(c);
            }
        }
    }
    out.push_str(s.at(copied..));
    Cow::Owned(out)
}

/// Wraps each doubled txt2tags markup pair in a word in `%%` so it reads as
/// text, scanning left to right.
pub(super) fn t2t_escape(s: &str) -> Cow<'_, str> {
    let bytes = s.as_bytes();
    let mut out = String::new();
    let mut copied = 0;
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        if b"-*/_`".contains(byte) && bytes.get(at + 1) == Some(byte) {
            out.push_str(s.at(copied..at));
            out.push_str("%%");
            out.push_str(s.at(at..at + 2));
            out.push_str("%%");
            at += 2;
            copied = at;
        } else {
            at += 1;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(s);
    }
    out.push_str(s.at(copied..));
    Cow::Owned(out)
}

enum Escaped {
    Text(&'static str),
    NumericReference,
    BackslashBefore,
}

fn escape_of(format: Format, c: char) -> Option<Escaped> {
    Some(Escaped::Text(match (format, c) {
        (Format::Textile, '<') => "&lt;",
        (Format::Textile, '>') => "&gt;",
        (Format::Textile, '&') => "&amp;",
        (Format::Textile, '"') => "&quot;",
        (Format::Textile, '*' | '+' | '-' | '@' | '_' | '|') => {
            return Some(Escaped::NumericReference);
        }
        (Format::Textile | Format::Vimdoc, '’') => "'",
        (Format::Vimdoc, '—') => "---",
        (Format::Vimdoc, '–') => "--",
        (Format::Vimdoc, '…') => "...",
        (Format::Textile, '—') => " -- ",
        (Format::Textile, '–') => " - ",
        (Format::Textile, '…') => "...",
        (Format::Haddock, '/' | '\'' | '`' | '"' | '@' | '<' | '\\') => {
            return Some(Escaped::BackslashBefore);
        }
        _ => return None,
    }))
}
