use super::*;
use crate::mathml::math_element_to_tex;
use weavon_core::shared::{PushCold as _, text_from};

impl<'a> Parser<'a> {
    pub(super) fn inlines_in_trimmed_exact(&mut self) -> Parse<Vec<Inline>> {
        let content = if let Some(text) = self.only_text() {
            self.skip_text_element()?;
            if let Some((_, items, _)) = self.plain_words(text) {
                return Ok(items);
            }
            let mut content = self.take_inlines();
            self.text(text, &mut content);
            content
        } else {
            self.inlines_in()?
        };
        Ok(self.finish_inlines_trimmed(content))
    }

    /// Reads the inline content of an element whose open tag is the current token.
    pub(super) fn inlines_in(&mut self) -> Parse<Inlines> {
        let element = self.element();
        self.nested(|parser| {
            parser.pos += 1;
            let mut content = parser.take_inlines();
            while !parser.ends(element) {
                if let Err(stop) = parser.inline(&mut content) {
                    parser.recycle_inlines(content);
                    return Err(stop);
                }
            }
            Ok(content)
        })
    }

    pub(super) fn inline(&mut self, out: &mut Inlines) -> Parse<()> {
        self.step()?;
        let Some(&mark) = self.marks.get(self.pos) else {
            return Err(Stop::Fail);
        };
        self.furthest_failure = self.furthest_failure.max(self.pos);
        match mark.kind {
            CompactKind::Text => {
                let text = self.token_text(self.pos);
                self.pos += 1;
                self.text(text, out);
            }
            CompactKind::Comment => self.raw_inline(out),
            CompactKind::Close => {
                if !self.raw_inline_allowed(mark.tag) {
                    return Err(Stop::Fail);
                }
                self.raw_inline(out);
            }
            CompactKind::Open => {
                let tag = mark.tag;
                let (start, before) = (self.pos, out.0.len());
                if let Some(wrap) = wrapper(tag)
                    && let Some(text) = self.only_text()
                {
                    self.wrapped_text(text, wrap, out)?;
                } else {
                    let attr_range = self.open_attr_range_at(self.pos);
                    let flag = if self.in_plain {
                        FAILED_IN_PLAIN
                    } else {
                        FAILED_IN_PARA
                    };
                    self.try_rule(flag, |parser| parser.inline_element(tag, attr_range, out))?;
                }
                if self.spans.is_some()
                    && out.0.len() == before + 1
                    && let Some(inline) = out.0.last()
                    && !matches!(inline, Inline::Str(_) | Inline::Space | Inline::SoftBreak)
                {
                    let kind = weavon_core::NodeKind::of_inline(inline);
                    self.record_span(Some(kind), start);
                }
            }
        }
        Ok(())
    }

    pub(super) fn text(&self, text: &str, out: &mut Inlines) {
        quoted_text_inlines(text, self.mode, self.extensions, self.quote_context, out);
    }

    fn raw_inline_allowed(&self, tag: Tag) -> bool {
        if self.in_plain {
            !tag.is_block() && !tag.is_either()
        } else {
            // An XML declaration is a processing instruction here, and the
            // close tag of a `style` or `script` element is raw HTML.
            !tag.is_block() || matches!(tag, Tag::XmlDeclaration | Tag::Style | Tag::Script)
        }
    }

    /// Consumes one tag or comment as unknown markup inside inline content.
    pub(super) fn raw_inline(&mut self, out: &mut Inlines) {
        if let Some(raw) = self.skip_raw(self.pos + 1) {
            out.push(Inline::raw_inline(Format::new("html"), raw));
        }
    }

    pub(super) fn is_math_script(&self) -> bool {
        match self.peek() {
            Some(Node::Open(Tag::Script, attr_range)) => self
                .raw_attr(attr_range, "type")
                .is_some_and(|kind| kind.starts_with("math/tex")),
            _ => false,
        }
    }

    fn inline_element(&mut self, tag: Tag, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        if let Some(wrap) = wrapper(tag) {
            let content = self.inlines_in()?;
            self.push_wrapped(content, out, wrap);
            return Ok(());
        }
        match tag {
            Tag::Br => {
                self.pos += 1;
                self.skip_close(Tag::Br);
                out.push(Inline::LineBreak);
                Ok(())
            }
            Tag::Mark | Tag::Kbd | Tag::Dfn | Tag::Abbr => {
                let mut attr = to_attr(&self.clean_attrs(attr_range));
                attr.classes.insert(0, text_from(self.token_text(self.pos)));
                let content = self.inlines_or_stop()?;
                let exact = self.finish_inlines(content);
                out.push(Inline::span(attr, exact));
                Ok(())
            }
            Tag::Bdo => {
                let direction = attribute(&self.clean_attrs(attr_range), "dir").map(Text::new);
                let mut content = self.inlines_in()?;
                match direction {
                    Some(direction) => {
                        let pair = (text_from("dir"), direction);
                        let attr = Attr::new("", Vec::new(), vec![pair]);
                        let exact = self.finish_inlines(content);
                        out.push(Inline::span(attr, exact));
                    }
                    None => {
                        out.append_from(&mut content);
                        self.recycle_inlines(content);
                    }
                }
                Ok(())
            }
            Tag::Q => self.quoted(attr_range, out),
            Tag::A => self.link(attr_range, out),
            Tag::Img => self.image(attr_range, out),
            Tag::Code | Tag::Tt | Tag::Samp | Tag::Var => self.code(tag, attr_range, out),
            Tag::Span => self.span(attr_range, out),
            Tag::Svg if self.has(Extension::RawHtml) => Err(Stop::Fail),
            Tag::Svg => self.svg(attr_range, out),
            Tag::Script => self.script_math(attr_range, out),
            Tag::Input
                if self
                    .raw_attr(attr_range, "type")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("checkbox")) =>
            {
                self.checkbox(attr_range, out)
            }
            Tag::Math => {
                let Some(close) = self.next_close(Tag::Math) else {
                    return Err(self.fail_at_end());
                };
                if let Some(math) = self.math(attr_range, self.pos..close + 1)? {
                    out.push(math);
                }
                self.pos = close + 1;
                Ok(())
            }
            Tag::Style => {
                let Some(close) = self.next_close(Tag::Style) else {
                    return Err(Stop::Fail);
                };
                let style_pos = self.pos;
                if self.native && !self.has(Extension::RawHtml) {
                    self.capture_style_tokens(attr_range, style_pos + 1, close);
                }
                if let Some(raw) = self.skip_raw(close + 1) {
                    if self.native && !self.is_in_template(style_pos) {
                        self.style_seen_in_top_block = true;
                    }
                    out.push(Inline::raw_inline(Format::new("html"), raw));
                }
                Ok(())
            }
            _ if self.raw_inline_allowed(tag) => {
                self.raw_inline(out);
                Ok(())
            }
            _ => Err(Stop::Fail),
        }
    }

    /// MathML that Pandoc does not read becomes its text in a `Span`. An
    /// element that shows nothing gives no inline.
    fn math(
        &mut self,
        attr_range: AttrRange,
        range: std::ops::Range<usize>,
    ) -> Parse<Option<Inline>> {
        let tex = match self.tex_annotation(range.end) {
            Some(tex) => tex,
            None => {
                let (input, tokens, max_depth) = (self.input, self.tokens, self.max_depth);
                let tex = math_element_to_tex(input, tokens, range.clone(), max_depth, |node| {
                    self.check_deadline_at_token(node.token)?;
                    self.math_memory
                        .charge_nodes(1, node.bytes)
                        .map_err(|_| Stop::MathMemory)
                })?;
                match tex {
                    Some(tex) if tex.is_empty() => return Ok(None),
                    Some(tex) => tex,
                    None => return Ok(Some(self.math_text(attr_range, range))),
                }
            }
        };
        let kind = if self.raw_attr(attr_range, "display") == Some("block") {
            MathType::DisplayMath
        } else {
            MathType::InlineMath
        };
        Ok(Some(Inline::Math(kind, tex)))
    }

    fn math_text(&self, attr_range: AttrRange, range: std::ops::Range<usize>) -> Inline {
        let mut content = Inlines::new();
        for index in range {
            if let Some(Node::Text(text)) = self.node(index) {
                text_inlines(text, TextMode::Normal, Extensions::empty(), &mut content);
            }
        }
        let attributes = self
            .clean_attrs(attr_range)
            .iter()
            .map(|(key, value)| (text_from(key), text_from(value)))
            .collect();
        Inline::span(
            Attr::new("", vec![Text::new("math")], attributes),
            content.into_exact(),
        )
    }

    /// The TeX of the first `annotation` with the encoding
    /// `application/x-tex` in the `math` element from the current token to
    /// `end`.
    fn tex_annotation(&self, end: usize) -> Option<Text> {
        let marks = self.marks.get(..end)?;
        let search_start = self.pos + 1;
        let mut start = None;
        for (rel, &mark) in marks.get(search_start..)?.iter().enumerate() {
            if mark.kind == CompactKind::Open && mark.tag == Tag::Annotation {
                let index = search_start + rel;
                if let Some(token) = self.tokens.tokens.get(index)
                    && self.raw_attr(token.attr_range(), "encoding") == Some("application/x-tex")
                {
                    start = Some(index);
                    break;
                }
            }
        }
        let start = start?;
        if let (Some(first), Some(second)) = (marks.get(start + 1), marks.get(start + 2))
            && first.kind == CompactKind::Text
            && second.kind == CompactKind::Close
            && second.tag == Tag::Annotation
        {
            return Some(text_from(self.token_text(start + 1)));
        }
        let mut tex = Text::default();
        for (rel, &mark) in marks.get(start + 1..)?.iter().enumerate() {
            match mark.kind {
                CompactKind::Close if mark.tag == Tag::Annotation => break,
                CompactKind::Text => tex.push_str(self.token_text(start + 1 + rel)),
                _ => {}
            }
        }
        Some(tex)
    }

    /// Reads the inline content of an element that Pandoc does not read a
    /// second way: when the content does not fit, the conversion stops.
    fn inlines_or_stop(&mut self) -> Parse<Inlines> {
        self.furthest_failure = self.pos;
        match self.inlines_in() {
            Err(Stop::Fail) => Err(self.stop_at(self.furthest_failure)),
            result => result,
        }
    }

    /// Stops the conversion at a token. A paragraph, a heading or a term
    /// fails instead, and the reader reads its text again as plain inlines.
    fn stop_at(&self, index: usize) -> Stop {
        if self.in_plain {
            Stop::Fatal(index)
        } else {
            Stop::Fail
        }
    }

    fn wrapped_text(
        &mut self,
        text: &str,
        wrap: fn(Vec<Inline>) -> Inline,
        out: &mut Inlines,
    ) -> Parse<()> {
        self.skip_text_element()?;
        if let Some((left, items, right)) = self.plain_words(text) {
            push_between(left, wrap(items), right, out);
        } else {
            let mut content = self.take_inlines();
            self.text(text, &mut content);
            self.push_wrapped(content, out, wrap);
        }
        Ok(())
    }

    fn quoted(&mut self, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        let kind = if self.quote_context == Some(QuoteType::DoubleQuote) {
            QuoteType::SingleQuote
        } else {
            QuoteType::DoubleQuote
        };
        let was = self.quote_context.replace(kind);
        let content = self.inlines_or_stop();
        self.quote_context = was;
        let content = content?;
        if self.ended_at_eof {
            self.recycle_inlines(content);
            return Err(self.stop_at(self.tokens.tokens.len()));
        }
        let clean = self.clean_attrs(attr_range);
        self.push_wrapped(content, out, |content| {
            let content = match attribute(&clean, "cite") {
                Some(_) => vec![Inline::span(to_attr(&clean), content)],
                None => content,
            };
            Inline::Quoted(kind, content)
        });
        Ok(())
    }

    fn url(&self, url: &str) -> Text {
        let resolved = self
            .base
            .as_ref()
            .and_then(|base| resolve_against(&base.parts(), url));
        escape_uri(resolved.as_deref().unwrap_or(url))
    }

    fn link(&mut self, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        let clean = self.clean_attrs(attr_range);
        let start = self.pos;
        let mut role = None;
        let mut epub_type = None;
        let mut type_attr = None;
        let mut href = None;
        let mut title = None;
        let mut has_other_attrs = false;
        for &(key, value) in clean.as_slice() {
            has_other_attrs |= !matches!(key, "href" | "title");
            match key {
                "role" => role = Some(value),
                "epub:type" => epub_type = Some(value),
                "type" => type_attr = Some(value),
                "href" => href = Some(value),
                "title" => title = Some(value),
                _ => {}
            }
        }
        let is_note_reference = role == Some("doc-noteref")
            || (self.has(Extension::EpubHtmlExts)
                && (epub_type == Some("noteref") || type_attr == Some("noteref")));
        let note_id = href.and_then(|h| h.strip_prefix('#'));
        if let (true, Some(id)) = (is_note_reference, note_id) {
            let Some(close) = self.next_close(Tag::A) else {
                return Err(self.fail_at_end());
            };
            self.pos = close + 1;
            self.note_refs += 1;
            let id = text_from(id);
            if let Some(&slot) = self.note_ref_uses.get(&id) {
                let uses = &mut self.note_ref_use_values[slot];
                uses.count = uses.count.saturating_add(1);
            } else {
                let slot = self.note_ref_use_values.len();
                self.note_ref_use_values.push(NoteRefUses {
                    count: 1,
                    first_token: start,
                });
                self.note_ref_uses.insert(id.clone(), slot);
            }
            out.push(Inline::raw_inline(Format::new(NOTE_REF_FORMAT), id));
            return Ok(());
        }
        let is_dropped = self.in_endnotes && role == Some("doc-backlink");
        let build_attr = || {
            if has_other_attrs {
                to_attr_excluding(&clean, &["title", "href"])
            } else {
                Attr::default()
            }
        };
        let build = |parser: &Self, content| {
            let attr = build_attr();
            match href {
                Some(href) => {
                    let target = Target::new(parser.url(href), title.unwrap_or_default());
                    Inline::link(attr, content, target)
                }
                None => Inline::span(attr, content),
            }
        };
        if !is_dropped && let Some(text) = self.only_text() {
            self.skip_text_element()?;
            if let Some((left, items, right)) = self.plain_words(text) {
                push_between(left, build(self, items), right, out);
                return Ok(());
            }
            self.pos = start;
        }
        let mut content = self.inlines_in()?;
        if self.ended_at_eof {
            self.recycle_inlines(content);
            return Err(self.fail_at_end());
        }
        if is_dropped {
            self.recycle_inlines(content);
            return Ok(());
        }
        content.push_wrapped_from(out, |content| build(self, content));
        self.recycle_inlines(content);
        Ok(())
    }

    fn image(&mut self, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        let clean = self.clean_attrs(attr_range);
        let Some(source) = attribute(&clean, "src") else {
            return Err(Stop::Fail);
        };
        self.pos += 1;
        self.skip_close(Tag::Img);
        let mut alt = self.take_inlines();
        let alt_text = attribute(&clean, "alt").unwrap_or_default();
        text_inlines(alt_text, TextMode::Attribute, Extensions::empty(), &mut alt);
        let target = Target::new(
            self.url(source),
            attribute(&clean, "title").unwrap_or_default(),
        );
        let attr = to_attr_excluding(&clean, &["src", "alt", "title"]);
        let exact = self.finish_inlines(alt);
        out.push(Inline::image(attr, exact, target));
        Ok(())
    }

    fn code(&mut self, tag: Tag, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        if self.code_depth == 0
            && tag == Tag::Code
            && attr_range.is_empty()
            && self.mode != TextMode::Pre
            && let Some(text) = self.only_text()
            && is_plain_word(text, self.extensions)
        {
            self.skip_text_element()?;
            #[cfg(test)]
            CODIFY_VISITS.with(|visits| visits.set(visits.get() + 1));
            out.push(Inline::code(Attr::default(), text_from(text)));
            return Ok(());
        }
        let mut attr = to_attr(&self.clean_attrs(attr_range));
        match tag {
            Tag::Samp => attr.classes.insert(0, "sample".into()),
            Tag::Var => attr.classes.insert(0, "variable".into()),
            _ => {}
        }
        self.code_depth += 1;
        let content = self.inlines_in();
        self.code_depth -= 1;
        let mut content = content?;
        if self.ended_at_eof {
            self.recycle_inlines(content);
            return Err(self.fail_at_end());
        }
        if content.is_empty() {
            self.recycle_inlines(content);
            return Ok(());
        }
        if self.code_depth > 0 {
            // The outermost code element converts this content in the same
            // walk as its own. A conversion here would make that walk visit
            // this content again, and nested code elements quadratic.
            let exact = self.finish_inlines(content);
            out.push(Inline::cite(Vec::new(), vec![Inline::span(attr, exact)]));
        } else if content.0.len() == 1 && matches!(content.0.first(), Some(Inline::Str(_))) {
            #[cfg(test)]
            CODIFY_VISITS.with(|visits| visits.set(visits.get() + 1));
            if let Some(Inline::Str(text)) = content.0.pop()
                && !text.is_empty()
            {
                out.push(Inline::code(attr, text));
            }
            self.recycle_inlines(content);
        } else {
            codify_into(&attr, &mut content.0, false, out);
            self.recycle_inlines(content);
        }
        Ok(())
    }

    fn span(&mut self, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        let clean = self.clean_attrs(attr_range);
        let attr = to_attr(&clean);
        let helper = MathHelper::of(&attr.classes);
        if helper.is_some() || !self.has(Extension::NativeSpans) {
            if helper.is_none() && self.has(Extension::RawHtml) {
                self.raw_inline(out);
                return Ok(());
            }
            let mut content = self.inlines_in()?;
            if helper != Some(MathHelper::Dropped) {
                out.append_from(&mut content);
            }
            self.recycle_inlines(content);
            return Ok(());
        }
        let small_caps = attr.classes.iter().any(|class| class == "smallcaps")
            || attribute(&clean, "style")
                .and_then(|style| style_property(style, "font-variant"))
                .is_some_and(|value| value.eq_ignore_ascii_case("small-caps"));
        if let Some(text) = self.only_text()
            && let Some((left, mut items, right)) = self.plain_words(text)
        {
            self.skip_text_element()?;
            let right = right.filter(|_| !items.is_empty());
            items.splice(0..0, left);
            items.extend(right);
            out.push(if small_caps {
                Inline::SmallCaps(items)
            } else {
                Inline::span(attr, items)
            });
            return Ok(());
        }
        let content = self.inlines_in()?;
        let exact = self.finish_inlines(content);
        out.push(if small_caps {
            Inline::SmallCaps(exact)
        } else {
            Inline::span(attr, exact)
        });
        Ok(())
    }

    /// An inline `svg` element is an image with the element as a data URI,
    /// rendered as `tagsoup` does. It uses a single tag for certain empty
    /// elements and escapes text outside `style` and `script`. The image
    /// has the identifier and the classes of the SVG element.
    fn svg(&mut self, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        let full = to_attr(&self.clean_attrs(attr_range));
        let fixed_width = full
            .classes
            .iter()
            .any(|class| weavon_ast::is_name!(class.as_str(), "fa-fw" | "fa-w-14" | "fa-w-16"));
        let width = if fixed_width {
            vec![(Text::new("width"), Text::new("1em"))]
        } else {
            Vec::new()
        };
        let attr = Attr::new(full.id, full.classes, width);
        let end = self.element_end();
        let mut raw = String::new();
        let mut raw_text = None;
        let mut index = self.pos;
        while let Some(view) = self.view_at(index).filter(|_| index < end) {
            let next = if index + 1 < end {
                self.view_at(index + 1)
            } else {
                None
            };
            let is_raw_text = raw_text.is_some();
            raw_text = raw_text_element(raw_text, view);
            match (view, next) {
                (CompactTokenView::Open(name, attrs), Some(CompactTokenView::Close(close)))
                    if close == name
                        && weavon_ast::is_name!(
                            name,
                            "br" | "col" | "hr" | "img" | "link" | "meta" | "path" | "rect" | "use"
                        ) =>
                {
                    render_open_compact(name, self.input, self.tokens, attrs, &mut raw);
                    raw.pop();
                    raw.push_str(" />");
                    index += 2;
                    continue;
                }
                (CompactTokenView::Text(text), _) if !is_raw_text => {
                    escape_into(text, &mut raw);
                }
                _ => self.render(index, &mut raw),
            }
            index += 1;
        }
        let closed = matches!(
            self.view_at(end.wrapping_sub(1)),
            Some(CompactTokenView::Close("svg"))
        );
        if !closed {
            raw.push_str("</svg>");
        }
        self.pos = end;
        let mut url = text_from("data:image/svg+xml;base64,");
        base64_into(raw.as_bytes(), &mut url);
        out.push(Inline::image(attr, Vec::new(), Target::new(url, "")));
        Ok(())
    }

    /// A `script` element with the type `math/tex` is TeX math.
    fn script_math(&mut self, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        if !self.is_math_script() {
            return Err(Stop::Fail);
        }
        let display = self
            .raw_attr(attr_range, "type")
            .is_some_and(|kind| kind.contains("mode=display"));
        let end = self.raw_element_end();
        let text = match self.node(self.pos + 1) {
            Some(Node::Text(text)) if end > self.pos + 1 => text_from(text.trim()),
            _ => Text::default(),
        };
        self.pos = end;
        let kind = if display {
            MathType::DisplayMath
        } else {
            MathType::InlineMath
        };
        out.push(Inline::Math(kind, text));
        Ok(())
    }

    /// A check box inside a list item is a ballot box character and a space.
    fn checkbox(&mut self, attr_range: AttrRange, out: &mut Inlines) -> Parse<()> {
        if !self.in_list_item {
            return Err(Stop::Fail);
        }
        self.pos += 1;
        self.skip_close(Tag::Input);
        let checked = self.raw_attr(attr_range, "checked").is_some();
        let mark = if checked { "\u{2612}" } else { "\u{2610}" };
        out.push(Inline::Str(weavon_ast::Text::new(mark)));
        out.push(Inline::Space);
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// The inlines that `codify` visited on this thread.
    pub(crate) static CODIFY_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn wrapper(tag: Tag) -> Option<fn(Vec<Inline>) -> Inline> {
    Some(match tag {
        Tag::Em | Tag::I => Inline::Emph,
        Tag::Strong | Tag::B => Inline::Strong,
        Tag::U | Tag::Ins => Inline::Underline,
        Tag::S | Tag::Strike | Tag::Del => Inline::Strikeout,
        Tag::Sub => Inline::Subscript,
        Tag::Sup => Inline::Superscript,
        Tag::Small => |content| {
            let attr = Attr::new("", vec![text_from("small")], Vec::new());
            Inline::span(attr, content)
        },
        _ => return None,
    })
}

fn push_between(left: Option<Inline>, inline: Inline, right: Option<Inline>, out: &mut Inlines) {
    if let Some(left) = left {
        out.push(left);
    }
    out.push(inline);
    if let Some(right) = right {
        out.push(right);
    }
}

/// Makes the content of a `code` element code: each run of words and spaces
/// is one `Code`, and an element with formatting keeps its place around it.
/// A `Cite` without citations holds a nested code element (see `code`); the
/// reader makes no other `Cite`.
fn codify(attr: &Attr, mut inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out = Inlines::new();
    codify_into(attr, &mut inlines, false, &mut out);
    out.into_exact()
}

/// Pandoc removes a space next to a line break of a nested code element.
/// `after_space` tells that `out` ends with such a space.
fn codify_into(attr: &Attr, inlines: &mut Vec<Inline>, after_space: bool, out: &mut Inlines) {
    #[cfg(test)]
    CODIFY_VISITS.with(|visits| visits.set(visits.get() + inlines.len() as u64));
    let start = out.0.len();
    let mut run = Text::default();
    let mut ends_in_space = after_space;
    let mut after_nested_break = false;
    let flush = |run: &mut Text, out: &mut Inlines| {
        if !run.is_empty() {
            out.push(Inline::code(attr.clone(), std::mem::take(run)));
        }
    };
    for inline in inlines.drain(..) {
        let inner = match inline {
            Inline::Str(text) => {
                run.push_str_cold(&text);
                ends_in_space = false;
                continue;
            }
            Inline::Space | Inline::SoftBreak => {
                if !(after_nested_break && run.is_empty()) {
                    run.push_cold(' ');
                    ends_in_space = true;
                }
                continue;
            }
            Inline::Quoted(..) => {
                run.push_str_cold(&stringify(std::slice::from_ref(&inline)));
                ends_in_space = false;
                continue;
            }
            Inline::Emph(content) => Inline::Emph(codify(attr, content)),
            Inline::Strong(content) => Inline::Strong(codify(attr, content)),
            Inline::Underline(content) => Inline::Underline(codify(attr, content)),
            Inline::Strikeout(content) => Inline::Strikeout(codify(attr, content)),
            Inline::Superscript(content) => Inline::Superscript(codify(attr, content)),
            Inline::Subscript(content) => Inline::Subscript(codify(attr, content)),
            Inline::SmallCaps(content) => Inline::SmallCaps(codify(attr, content)),
            Inline::Span(b) => {
                let (span, content) = *b;
                Inline::span(span, codify(attr, content))
            }
            Inline::Link(b) => {
                let (link, content, target) = *b;
                Inline::link(link, codify(attr, content), target)
            }
            Inline::Image(b) => {
                let (image, alt, target) = *b;
                Inline::image(image, codify(attr, alt), target)
            }
            Inline::Cite(b) if b.0.is_empty() => {
                let (_citations, mut nested) = *b;
                if let Some(Inline::Span(b)) = nested.pop() {
                    let (inner, mut content) = *b;
                    flush(&mut run, out);
                    codify_into(&inner, &mut content, ends_in_space, out);
                    after_nested_break = out.0.last() == Some(&Inline::LineBreak);
                    ends_in_space = false;
                }
                continue;
            }
            Inline::LineBreak if ends_in_space && run.is_empty() && out.0.len() == start => {
                if let Some(Inline::Code(b)) = out.0.last_mut() {
                    b.1.pop();
                    if b.1.is_empty() {
                        out.0.pop();
                    }
                }
                Inline::LineBreak
            }
            other => other,
        };
        flush(&mut run, out);
        out.push(inner);
        after_nested_break = false;
        ends_in_space = false;
    }
    flush(&mut run, out);
}

/// What Pandoc keeps of a `span` that KaTeX or MathJax writes next to the
/// math.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MathHelper {
    Dropped,
    Unwrapped,
}

impl MathHelper {
    fn of(classes: &[Text]) -> Option<Self> {
        let dropped = |class: &Text| {
            weavon_ast::is_name!(
                class.as_str(),
                "MathJax_Preview" | "MathJax_CHTML" | "mjx-chtml"
            )
        };
        if matches!(classes, [class] if class == "katex-html") || classes.iter().any(dropped) {
            Some(Self::Dropped)
        } else if classes.iter().any(|class| class == "MJX_Assistive_MathML") {
            Some(Self::Unwrapped)
        } else {
            None
        }
    }
}

/// Writes the standard base64 form of `bytes`.
fn base64_into(bytes: &[u8], out: &mut Text) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let symbol =
        |index: u32| char::from(ALPHABET.get(index as usize & 63).copied().unwrap_or(b'='));
    for chunk in bytes.chunks(3) {
        let byte = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
        let group = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        out.push(symbol(group >> 18));
        out.push(symbol(group >> 12));
        out.push(if chunk.len() > 1 {
            symbol(group >> 6)
        } else {
            '='
        });
        out.push(if chunk.len() > 2 { symbol(group) } else { '=' });
    }
}

#[test]
fn writes_base64() {
    let mut out = Text::default();
    base64_into(b"<svg></svg>", &mut out);
    assert_eq!(out, "PHN2Zz48L3N2Zz4=");
    out.clear();
    base64_into(b"ab", &mut out);
    assert_eq!(out, "YWI=");
}
