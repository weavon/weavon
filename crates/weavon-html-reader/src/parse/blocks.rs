use super::*;
use weavon_ast::slicing::EditExt as _;
use weavon_core::shared::{IntoText, ascii_auto_identifier_into, auto_identifier, text_from};

impl<'a> Parser<'a> {
    /// Reads blocks to the end of the input.
    pub(crate) fn document(&mut self) -> Parse<Vec<Block>> {
        let mut out = Vec::with_capacity((self.tokens.tokens.len() / 16).clamp(8, 4096));
        while !self.at_end() {
            let before_len = out.len();
            let before_refs = self.note_refs;
            self.top_block_len = before_len;
            self.block(&mut out)?;
            if self.note_refs != before_refs {
                self.note_ref_blocks.extend(before_len..out.len());
            }
        }
        Ok(fix_plains(out, false))
    }

    /// Reads the content of a block container whose open tag is the current token.
    pub(crate) fn blocks_in(&mut self) -> Parse<Vec<Block>> {
        let element = self.element();
        self.nested(|parser| {
            parser.pos += 1;
            if parser.ends(element) {
                return Ok(Vec::new());
            }
            let mut out = Vec::with_capacity(4);
            loop {
                parser.block(&mut out)?;
                if parser.ends(element) {
                    return Ok(out);
                }
            }
        })
    }

    pub(super) fn block(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        if self.spans.is_none() {
            return self.block_untracked(out);
        }
        let (start, before) = (self.pos, out.len());
        let mark = self.spans.as_ref().map(weavon_core::SpanRecorder::mark);
        self.block_untracked(out)?;
        match out.get(before..) {
            Some([block]) => self.record_span(Some(weavon_core::NodeKind::of_block(block)), start),
            _ => {
                if let (Some(recorder), Some(mark)) = (self.spans.as_mut(), mark) {
                    recorder.truncate(mark);
                }
            }
        }
        Ok(())
    }

    fn block_untracked(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        self.step()?;
        let Some(&mark) = self.marks.get(self.pos) else {
            return Ok(());
        };
        match mark.kind {
            CompactKind::Text => {
                if self.mode == TextMode::Normal
                    && is_blank(self.token_text(self.pos))
                    && !self.at_open_at(self.pos + 1, Tag::Style)
                {
                    self.pos += 1;
                    return Ok(());
                }
                self.plain_or_raw(out)
            }
            CompactKind::Open => {
                let attr_range = self.open_attr_range_at(self.pos);
                self.block_element(mark.tag, attr_range, out)
            }
            CompactKind::Close if matches!(mark.tag, Tag::Html | Tag::Body | Tag::Head) => {
                self.pos += 1;
                Ok(())
            }
            _ => self.plain_or_raw(out),
        }
    }

    fn block_element(
        &mut self,
        tag: Tag,
        attr_range: AttrRange,
        out: &mut Vec<Block>,
    ) -> Parse<()> {
        if self.has(Extension::EpubHtmlExts)
            && self.has_epub_type_raw(attr_range)
            && (tag.is_block() || tag.is_either())
        {
            let clean = self.clean_attrs(attr_range);
            let kinds = attribute(&clean, "epub:type").unwrap_or_default();
            let rule: Option<BlockRule<Self>> = match kinds {
                "footnote" | "rearnote" => Some(Self::epub_note),
                "footnotes" | "rearnotes" => Some(Self::endnotes),
                "toc" => Some(Self::epub_contents),
                _ if matches!(tag, Tag::Section | Tag::Aside | Tag::Nav | Tag::Article)
                    && kinds.contains("chapter") =>
                {
                    Some(Self::epub_chapter)
                }
                _ => None,
            };
            if let Some(rule) = rule {
                return self.attempt(out, rule);
            }
        }
        if self.raw_attr(attr_range, "role") == Some("doc-endnotes")
            && (tag.is_block() || tag.is_either())
        {
            return self.attempt(out, Self::endnotes);
        }
        let divs = self.has(Extension::NativeDivs);
        match tag {
            Tag::Html | Tag::Body => {
                self.set_lang(attr_range);
                if self.depth == 0 {
                    self.pos += 1;
                } else {
                    // Inside another element, the blocks of the element run
                    // to its close tag or to the end of the input. A stray
                    // close tag between them is skipped.
                    out.extend(self.blocks_in()?);
                }
                Ok(())
            }
            Tag::Doctype => {
                self.pos += 1;
                Ok(())
            }
            Tag::Head => self.head(),
            Tag::P => self.attempt(out, Self::para),
            _ if tag.is_heading() => self.attempt(out, Self::header),
            Tag::Blockquote => {
                let content = self.blocks_in()?;
                out.push(Block::BlockQuote(fix_plains(content, false)));
                Ok(())
            }
            Tag::Pre => self.attempt(out, Self::pre),
            Tag::Ol if self.in_endnotes && !self.in_note_list => self.attempt(out, Self::note_list),
            Tag::Ul | Tag::Ol => self.attempt(out, Self::list),
            Tag::Dl => self.attempt(out, Self::definition_list),
            Tag::Hr => {
                self.pos += 1;
                self.skip_close(Tag::Hr);
                if !self.in_endnotes || self.in_note_list {
                    out.push(Block::HorizontalRule);
                }
                Ok(())
            }
            Tag::Table => self.attempt(out, crate::table::table),
            // A `div` with the class `line-block` and other attributes is
            // unknown markup, also with `native_divs`.
            Tag::Div
                if self.has(Extension::LineBlocks)
                    && self.raw_attr(attr_range, "class") == Some("line-block") =>
            {
                if attr_range.len() == 1 {
                    self.attempt(out, Self::line_block)
                } else {
                    self.raw_block(out);
                    Ok(())
                }
            }
            Tag::Div | Tag::Section | Tag::Header | Tag::Aside | Tag::Main if divs => {
                self.attempt(out, Self::div)
            }
            Tag::Figure => self.attempt(out, Self::figure),
            Tag::Script if self.is_math_script() => self.plain_or_raw(out),
            Tag::Iframe => self.iframe(attr_range, out),
            Tag::Script | Tag::Style | Tag::Textarea => {
                let end = self.raw_element_end();
                if tag == Tag::Style && self.native && !self.has(Extension::RawHtml) {
                    self.capture_style_tokens(attr_range, self.pos + 1, end);
                }
                if let Some(raw) = self.skip_raw_escaped(end, tag == Tag::Textarea) {
                    out.push(Block::raw_block(Format::new("html"), raw));
                }
                Ok(())
            }
            _ => self.plain_or_raw(out),
        }
    }

    pub(super) fn iframe(&mut self, attr_range: AttrRange, out: &mut Vec<Block>) -> Parse<()> {
        let Some(src) = self.raw_attr(attr_range, "src") else {
            return self.plain_or_raw(out);
        };
        if self.has(Extension::RawHtml) {
            return self.plain_or_raw(out);
        }
        let start = self.pos;
        let mut end = start + 1;
        while match self.node(end) {
            Some(Node::Comment) => true,
            Some(Node::Text(text)) => is_blank(text),
            _ => false,
        } {
            end += 1;
            self.step()?;
        }
        match self.node(end) {
            Some(Node::Close(Tag::Iframe)) | None => {}
            _ => return self.plain_or_raw(out),
        }
        if src.is_empty() {
            self.skip_iframe(start, end);
            return Ok(());
        }
        let slot = match self.iframes.entry(start) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                let resolved = self
                    .base
                    .as_ref()
                    .and_then(|base| resolve_against(&base.parts(), src));
                let Some(read) = &mut self.read_iframe else {
                    return self.plain_or_raw(out);
                };
                let depth = self.max_depth.saturating_sub(self.depth + 1);
                let slot = self.iframe_values.len();
                self.iframe_values
                    .push(read(resolved.as_deref().unwrap_or(src), depth));
                *entry.insert(slot)
            }
        };
        let outcome = &self.iframe_values[slot];
        self.logs
            .extend(outcome.logs.iter().cloned().map(|log| (start, log)));
        if outcome.block.is_some() {
            // Insert the child after this document has resolved its headings
            // and notes. The child has its own identifiers and note references.
            let mut idx = Text::default();
            let _ = std::fmt::Write::write_fmt(&mut idx, format_args!("{start}"));
            out.push(Block::raw_block(Format::new(IFRAME_FORMAT), idx));
        } else {
            self.skip_iframe(start, end);
        }
        self.pos = (end + 1).min(self.tokens.tokens.len());
        self.check_deadline()
    }

    fn skip_iframe(&mut self, start: usize, end: usize) {
        let mut raw = String::new();
        self.render(start, &mut raw);
        raw.push_str("</iframe>");
        let position = self.position(end.min(self.tokens.tokens.len() - 1));
        self.logs
            .push((start, LogMessage::SkippedContent(text_from(&raw), position)));
        self.pos = (end + 1).min(self.tokens.tokens.len());
    }

    pub(crate) fn resolve_iframes(&self, blocks: &mut Vec<Block>) {
        if self.iframes.is_empty() {
            return;
        }
        weavon_ast::walk::walk_blocks_mut(blocks, |block| {
            if let Block::RawBlock(b) = block
                && b.0.0 == IFRAME_FORMAT
                && let Ok(index) = b.1.parse::<usize>()
                && let Some(&slot) = self.iframes.get(&index)
                && let Some(child) = self.iframe_values[slot].block.as_ref()
            {
                *block = child.clone();
            }
        });
    }

    /// Runs a block rule. When the rule fails, the tag is unknown markup.
    fn attempt(
        &mut self,
        out: &mut Vec<Block>,
        rule: fn(&mut Self, &mut Vec<Block>) -> Parse<()>,
    ) -> Parse<()> {
        let saved = out.len();
        match self.try_rule(self.block_flag(FAILED_BLOCK), |parser| rule(parser, out)) {
            Ok(()) => {}
            Err(Stop::Fail) => {
                out.truncate(saved);
                self.raw_block(out);
            }
            Err(stop) => {
                out.truncate(saved);
                return Err(stop);
            }
        }
        Ok(())
    }

    /// Reads inlines as a `Plain` block, or one tag as unknown markup.
    pub(super) fn plain_or_raw(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let start = self.pos;
        let was_plain = std::mem::replace(&mut self.in_plain, true);
        let mut inlines = self.take_inlines();
        let result = loop {
            if self.at_end() {
                break Ok(());
            }
            match self.inline(&mut inlines) {
                Ok(()) => {}
                Err(Stop::Fail) => break Ok(()),
                Err(stop) => break Err(stop),
            }
        };
        self.in_plain = was_plain;
        if let Err(stop) = result {
            self.recycle_inlines(inlines);
            return Err(stop);
        }
        if self.pos == start {
            self.recycle_inlines(inlines);
            self.raw_block(out);
            return Ok(());
        }
        let exact = self.finish_inlines_trimmed(inlines);
        if !exact.is_empty() {
            out.push(Block::Plain(exact));
        }
        Ok(())
    }

    /// Consumes one tag as unknown markup at block level.
    fn raw_block(&mut self, out: &mut Vec<Block>) {
        let silent = matches!(
            self.peek(),
            Some(
                Node::Open(Tag::Doctype | Tag::XmlDeclaration, _)
                    | Node::Close(Tag::XmlDeclaration)
            )
        );
        if silent {
            self.pos += 1;
            return;
        }
        if let Some(raw) = self.skip_raw(self.pos + 1) {
            out.push(Block::raw_block(Format::new("html"), raw));
        }
    }

    pub(super) fn skip_close(&mut self, tag: Tag) {
        if self.is_close(self.pos, tag) {
            self.pos += 1;
        }
    }

    fn para(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let exact = self.inlines_in_trimmed_exact()?;
        if !exact.is_empty() || self.has(Extension::EmptyParagraphs) {
            out.push(Block::Para(exact));
        }
        Ok(())
    }

    fn header(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let Some(Node::Open(tag, attr_range)) = self.peek() else {
            return Err(Stop::Fail);
        };
        let level = match tag {
            Tag::H1 => 1,
            Tag::H2 => 2,
            Tag::H3 => 3,
            Tag::H4 => 4,
            Tag::H5 => 5,
            Tag::H6 => 6,
            _ => return Err(Stop::Fail),
        };
        let mut attr = match self.tokens.raw_attrs(attr_range) {
            [] => Attr::default(),
            [a] if self.tokens.resolve(self.input, a.key) == "id" => Attr::new(
                self.tokens.resolve(self.input, a.value),
                Vec::new(),
                Vec::new(),
            ),
            _ => to_heading_attr(&self.clean_attrs(attr_range)),
        };
        let exact = self.inlines_in_trimmed_exact()?;
        let id = std::mem::take(&mut attr.id);
        let id = if !id.is_empty() {
            HeadingId::Explicit(id)
        } else if self.has(Extension::AutoIdentifiers) {
            HeadingId::AutomaticBase(automatic_identifier_base(&exact, self.extensions))
        } else {
            HeadingId::None
        };
        let _ = std::fmt::Write::write_fmt(&mut attr.id, format_args!("{}", self.headings.len()));
        self.headings.push(Heading {
            id,
            end_token: self.pos.saturating_sub(1),
            leading_div_id: Text::default(),
        });
        if self.depth > 0 {
            self.has_nested_headings = true;
        }
        out.push(Block::header(level, attr, exact));
        Ok(())
    }

    fn div(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let Some(Node::Open(tag, attr_range)) = self.peek() else {
            return Err(Stop::Fail);
        };
        let clean = self.clean_attrs(attr_range);
        let mut attr = to_attr(&clean);
        match tag {
            Tag::Section | Tag::Header | Tag::Aside => {
                attr.classes.insert(0, text_from(self.token_text(self.pos)));
            }
            Tag::Main if attr.get("role").is_none() => {
                attr.attributes
                    .insert_at(0, ("role".into_text(), "main".into_text()));
            }
            _ => {}
        }
        if attr.get("role") == Some("main") {
            self.has_main_div = true;
        }
        let content = self.blocks_in()?;
        if !attr.id.is_empty()
            && let Some(Block::Header(b)) = content.first()
            && let Ok(index) = b.1.id.parse::<usize>()
            && let Some(heading) = self.headings.get_mut(index)
        {
            heading.leading_div_id = attr.id.clone();
        }
        out.push(Block::div(attr, content));
        Ok(())
    }

    /// A block or either element whose `epub:type` is exactly `footnote` or
    /// `rearnote`: its blocks are the note with its identifier, also without
    /// `native_divs`.
    fn epub_note(&mut self, _out: &mut Vec<Block>) -> Parse<()> {
        let Some(Node::Open(_, attr_range)) = self.peek() else {
            return Err(Stop::Fail);
        };
        let id = text_from(attribute(&self.clean_attrs(attr_range), "id").unwrap_or_default());
        let refs_before = self.note_refs;
        let content = self.blocks_in()?;
        let has_refs = self.note_refs > refs_before;
        self.notes.push(Note {
            id,
            content,
            has_refs,
        });
        Ok(())
    }

    /// A block or either element whose `epub:type` is exactly `toc`: Pandoc
    /// drops it with its content.
    fn epub_contents(&mut self, _out: &mut Vec<Block>) -> Parse<()> {
        self.blocks_in()?;
        Ok(())
    }

    /// A `section`, `aside`, `nav` or `article` whose `epub:type` contains
    /// `chapter`: its blocks without a `Div`.
    fn epub_chapter(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        out.append(&mut self.blocks_in()?);
        Ok(())
    }

    /// A block or either element with the role `doc-endnotes`, or whose
    /// `epub:type` is exactly `footnotes` or `rearnotes`. Each list item with
    /// an identifier is a note. The rest stays in a `Div` without the element
    /// name as a class, also without `native_divs`.
    fn endnotes(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let Some(Node::Open(_, attr_range)) = self.peek() else {
            return Err(Stop::Fail);
        };
        let attr = to_attr(&self.clean_attrs(attr_range));
        self.in_endnotes = true;
        let content = self.blocks_in()?;
        self.in_endnotes = false;
        if !content.is_empty() {
            out.push(Block::div(attr, content));
        }
        Ok(())
    }

    /// The `ol` of a note section. Each item with an identifier is a note,
    /// and the content between the items is dropped. The headings in the
    /// dropped blocks take identifiers.
    ///
    /// Blocks can come before the first item. After it, each element between
    /// the items only holds blocks, whatever its name is, and text fails the
    /// list. The list needs its close tag.
    fn note_list(&mut self, _out: &mut Vec<Block>) -> Parse<()> {
        let list = self.element();
        self.nested(|parser| {
            parser.pos += 1;
            if matches!(parser.peek(), Some(Node::Text(text)) if is_blank(text)) {
                parser.pos += 1;
            }
            let mut dropped = Vec::new();
            while !parser.ends(list) {
                parser.step()?;
                let after_item = parser.in_note_list;
                match parser.peek() {
                    Some(Node::Open(Tag::Li, attr_range)) => {
                        if !parser.in_endnotes {
                            return Err(Stop::Fail);
                        }
                        parser.in_note_list = true;
                        let id = parser.item_id(attr_range);
                        let refs_before = parser.note_refs;
                        let content = parser.blocks_in()?;
                        if !id.is_empty() {
                            let has_refs = parser.note_refs > refs_before;
                            parser.notes.push(Note {
                                id,
                                content,
                                has_refs,
                            });
                        }
                        continue;
                    }
                    Some(Node::Close(_)) => return Err(Stop::Fail),
                    Some(Node::Comment) if after_item => parser.pos += 1,
                    Some(Node::Text(text)) if after_item => {
                        if !is_blank(text) {
                            return Err(Stop::Fail);
                        }
                        parser.pos += 1;
                    }
                    Some(Node::Open(..)) if after_item => {
                        dropped = parser.blocks_in()?;
                    }
                    Some(Node::Text(_)) => parser.plain_or_raw(&mut dropped)?,
                    _ => parser.block(&mut dropped)?,
                }
                dropped.clear();
            }
            if parser.ended_at_eof {
                return Err(Stop::Fail);
            }
            Ok(())
        })?;
        self.in_note_list = false;
        Ok(())
    }

    fn set_lang(&mut self, attr_range: AttrRange) {
        let attrs = self.clean_attrs(attr_range);
        if let Some(lang) = attribute(&attrs, "lang") {
            let mut inlines = self.take_inlines();
            text_inlines(lang, TextMode::Attribute, Extensions::empty(), &mut inlines);
            let exact = self.finish_inlines(inlines);
            self.set_meta("lang", MetaValue::MetaInlines(exact), true);
        }
        if self.native
            && let Some(dir) = attribute(&attrs, "dir")
            && !dir.trim().is_empty()
        {
            let mut inlines = self.take_inlines();
            text_inlines(dir, TextMode::Attribute, Extensions::empty(), &mut inlines);
            let exact = self.finish_inlines(inlines);
            self.set_meta("dir", MetaValue::MetaInlines(exact), true);
        }
    }

    fn set_meta(&mut self, key: &str, value: MetaValue, replaces: bool) {
        self.meta.push(MetaField {
            key: text_from(key),
            value,
            replaces,
        });
    }

    /// Reads the `head` element at the current token: the title, the `meta`
    /// elements with a name and a content, and the `base` element.
    fn head(&mut self) -> Parse<()> {
        self.pos += 1;
        while let Some(kind) = self.peek() {
            self.check_deadline_at_token(self.pos)?;
            match kind {
                Node::Close(Tag::Head) => {
                    self.pos += 1;
                    return Ok(());
                }
                Node::Open(Tag::Body, _) => return Ok(()),
                Node::Close(Tag::Td | Tag::Th) => return Ok(()),
                Node::Open(tag, attr_range) => {
                    self.pos += 1;
                    match tag {
                        Tag::Title => {
                            // The title ends at the first open tag or at the
                            // end of the input. A comment or a close tag
                            // before it is raw HTML.
                            let mut inlines = self.take_inlines();
                            let logs = self.logs.len();
                            let mut failed = false;
                            loop {
                                self.check_deadline_at_token(self.pos)?;
                                match self.peek() {
                                    Some(Node::Text(text)) => {
                                        self.pos += 1;
                                        self.text(text, &mut inlines);
                                    }
                                    Some(Node::Comment) => {
                                        self.raw_inline(&mut inlines);
                                    }
                                    // The close tag of a block: the title has no value.
                                    Some(Node::Close(tag))
                                        if tag.is_block()
                                            && !matches!(
                                                tag,
                                                Tag::Title
                                                    | Tag::Script
                                                    | Tag::Style
                                                    | Tag::XmlDeclaration
                                            ) =>
                                    {
                                        failed = true;
                                        break;
                                    }
                                    Some(Node::Close(tag)) if tag != Tag::Title => {
                                        self.raw_inline(&mut inlines);
                                    }
                                    _ => break,
                                }
                            }
                            if !failed {
                                let exact = self.finish_inlines_trimmed(inlines);
                                let title = MetaValue::MetaInlines(exact);
                                self.set_meta("title", title, true);
                            } else {
                                self.logs.truncate(logs);
                                self.recycle_inlines(inlines);
                            }
                        }
                        Tag::Meta => {
                            let clean = self.clean_attrs(attr_range);
                            let name = attribute(&clean, "name").unwrap_or_default();
                            if !name.is_empty() {
                                let content = attribute(&clean, "content").unwrap_or_default();
                                let mut inlines = self.take_inlines();
                                text_inlines(
                                    content,
                                    TextMode::Attribute,
                                    Extensions::empty(),
                                    &mut inlines,
                                );
                                let exact = self.finish_inlines(inlines);
                                let value = MetaValue::MetaInlines(exact);
                                self.set_meta(name, value, false);
                            }
                        }
                        Tag::Base => {
                            let clean = self.clean_attrs(attr_range);
                            if let Some(href) = attribute(&clean, "href") {
                                self.base = uri_parts(href).map(|parts| BaseUri::new(&parts));
                            }
                        }
                        Tag::Style if self.native => {
                            self.head_style(attr_range)?;
                        }
                        _ => {}
                    }
                }
                _ => self.pos += 1,
            }
        }
        Ok(())
    }

    /// Reads one `<style>` element inside `<head>` in native mode.
    fn head_style(&mut self, attr_range: AttrRange) -> Parse<()> {
        let start = self.pos;
        let end = loop {
            self.check_deadline_at_token(self.pos)?;
            match self.peek() {
                Some(Node::Close(Tag::Style)) => {
                    let close = self.pos;
                    self.pos += 1;
                    break close;
                }
                Some(Node::Close(Tag::Head)) | Some(Node::Open(Tag::Body, _)) | None => {
                    break self.pos;
                }
                _ => {
                    self.pos += 1;
                }
            }
        };
        self.capture_style_tokens(attr_range, start, end);
        Ok(())
    }

    fn is_in_template(&self, style_pos: usize) -> bool {
        let ranges = self.template_ranges.get_or_init(|| {
            let mut ranges = Vec::new();
            let mut depth = 0usize;
            let mut open_start = 0usize;
            for (index, mark) in self.marks.iter().enumerate() {
                if mark.tag == Tag::Other
                    && matches!(mark.kind, CompactKind::Open | CompactKind::Close)
                    && self.token_text(index).eq_ignore_ascii_case("template")
                {
                    if mark.kind == CompactKind::Open {
                        if depth == 0 {
                            open_start = index;
                        }
                        depth += 1;
                    } else if depth > 0 {
                        depth -= 1;
                        if depth == 0 {
                            ranges.push((open_start, index));
                        }
                    }
                }
            }
            if depth > 0 {
                ranges.push((open_start, self.marks.len()));
            }
            ranges
        });
        let idx = ranges.partition_point(|&(start, _)| start < style_pos);
        idx > 0 && style_pos < ranges[idx - 1].1
    }

    /// Captures CSS text from tokens `start..end` of a `<style>` element when
    /// it is outside `<template>`, its `type` is absent, empty, or `text/css`,
    /// and its `media` query is not skipped for print output.
    pub(super) fn capture_style_tokens(&mut self, attr_range: AttrRange, start: usize, end: usize) {
        use weavon_core::shared::css_media::{
            PrintMediaEval, evaluate_print_media_query_list, truncate_utf8,
        };

        const MAX_HEAD_STYLE_BYTES: usize = 1 << 20;
        const MAX_UNSUPPORTED_PREVIEW_BYTES: usize = 192;
        const MAX_UNSUPPORTED_MEDIA_BLOCKS: usize = 64;

        if self.is_in_template(start.saturating_sub(1)) {
            return;
        }
        let clean = self.clean_attrs(attr_range);
        let is_css = attribute(&clean, "type")
            .map(str::trim)
            .is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("text/css"));
        if !is_css {
            return;
        }
        let media = attribute(&clean, "media")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(text_from);
        let media_eval = match media.as_deref() {
            Some(query) => evaluate_print_media_query_list(query),
            None => PrintMediaEval::Applies,
        };
        match media_eval {
            PrintMediaEval::Skipped => return,
            PrintMediaEval::Unsupported => {
                if self.head_style_unsupported >= MAX_UNSUPPORTED_MEDIA_BLOCKS {
                    return;
                }
                let mut css = String::new();
                for index in start..end {
                    if let Some(Node::Text(text)) = self.node(index) {
                        let remaining = MAX_UNSUPPORTED_PREVIEW_BYTES.saturating_sub(css.len());
                        if remaining == 0 {
                            break;
                        }
                        css.push_str(truncate_utf8(text, remaining));
                    }
                }
                if !css.trim().is_empty() {
                    self.head_style_unsupported += 1;
                    self.head_styles.push(weavon_core::HtmlStyleEntry {
                        before_block: self.top_block_len,
                        media,
                        css: Text::new(css),
                        bytes: 0,
                    });
                }
                return;
            }
            PrintMediaEval::Applies => {}
        }
        let mut css = String::new();
        let mut consumed = 0usize;
        for index in start..end {
            if let Some(Node::Text(text)) = self.node(index) {
                let remaining = MAX_HEAD_STYLE_BYTES.saturating_sub(self.head_style_bytes);
                let slice = truncate_utf8(text, remaining);
                let take = text.len().min(remaining);
                css.push_str(slice);
                self.head_style_bytes += take;
                consumed += take;
                if let Some(tail) = text.get(slice.len()..)
                    && !tail.trim().is_empty()
                {
                    self.head_style_truncated = true;
                }
            }
        }
        if consumed > 0 {
            let css = if css.trim().is_empty() {
                Text::default()
            } else {
                Text::new(css)
            };
            self.head_styles.push(weavon_core::HtmlStyleEntry {
                before_block: self.top_block_len,
                media,
                css,
                bytes: consumed,
            });
        }
    }
}

fn automatic_identifier_base(content: &[Inline], extensions: Extensions) -> Text {
    let mut id = String::with_capacity(64);
    if ascii_auto_identifier_into(content, extensions, &mut id) {
        text_from(&id)
    } else {
        auto_identifier(content, extensions)
    }
}
