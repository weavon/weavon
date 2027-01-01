use super::*;
use weavon_core::shared::text_from;

impl<'a> Parser<'a> {
    /// A `div` with the class `line-block`: lines that `br` elements separate.
    pub(super) fn line_block(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let mut content = self.inlines_in()?;
        if !self.is_close_at(self.pos.wrapping_sub(1), Tag::Div) {
            return Err(Stop::Fail);
        }
        let mut lines: Vec<Vec<Inline>> = Vec::new();
        let mut line = self.take_inlines();
        for inline in content.0.drain(..) {
            if inline == Inline::LineBreak {
                let mut trimmed = line.drain_trimmed_exact();
                trimmed.retain(|inline| *inline != Inline::SoftBreak);
                lines.push(trimmed);
            } else {
                line.0.push(inline);
            }
        }
        self.recycle_inlines(content);
        let mut trimmed = self.finish_inlines_trimmed(line);
        trimmed.retain(|inline| *inline != Inline::SoftBreak);
        lines.push(trimmed);
        out.push(Block::LineBlock(lines));
        Ok(())
    }

    pub(super) fn figure(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let Some(Node::Open(_, attr_range)) = self.peek() else {
            return Err(Stop::Fail);
        };
        let attr = to_attr(&self.clean_attrs(attr_range));
        let figure = self.element();
        let track_order = self.native && self.has(Extension::RawHtml);
        let ord = if track_order {
            let ord = self.figure_count;
            self.figure_count += 1;
            ord
        } else {
            0
        };
        let mut runs: Vec<i32> = Vec::new();
        let mut saw_body = false;
        let mut reordered = false;
        let (content, caption) = self.nested(|parser| {
            parser.pos += 1;
            let mut content = Vec::new();
            let mut caption = Vec::new();
            while !parser.ends(figure) {
                if parser.at_open(Tag::Figcaption) {
                    let before = caption.len();
                    caption.append(&mut parser.blocks_in()?);
                    let added = caption.len() - before;
                    if track_order && added > 0 {
                        if saw_body {
                            reordered = true;
                        }
                        push_figure_run(&mut runs, true, added);
                    }
                } else {
                    let before = content.len();
                    parser.block(&mut content)?;
                    let added = content.len() - before;
                    if track_order && added > 0 {
                        saw_body = true;
                        push_figure_run(&mut runs, false, added);
                    }
                }
            }
            Ok((content, caption))
        })?;
        if reordered {
            self.reordered_figures.push((
                ord,
                weavon_core::shared::css_media::encode_figure_runs(&runs),
            ));
        }
        let caption = Caption {
            short: None,
            long: caption,
        };
        out.push(Block::figure(attr, caption, content));
        Ok(())
    }

    pub(super) fn pre(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let Some(Node::Open(_, pre_range)) = self.peek() else {
            return Err(Stop::Fail);
        };
        if !self.at_open_at(self.pos + 1, Tag::Code) {
            // Without a `code` element first, the content is read as blocks.
            // White space stays: see `TextMode::Pre`.
            let was = std::mem::replace(&mut self.mode, TextMode::Pre);
            let content = self.blocks_in();
            self.mode = was;
            out.append(&mut content?);
            return Ok(());
        }
        let code_range = self.open_attr_range_at(self.pos + 1);
        let mut attr = if pre_range.is_empty() && code_range.is_empty() {
            Attr::default()
        } else if pre_range.is_empty() {
            to_attr(&self.clean_attrs(code_range))
        } else if code_range.is_empty() {
            to_attr(&self.clean_attrs(pre_range))
        } else {
            let clean = clean_attributes_iter(
                self.raw_attrs_iter(pre_range)
                    .chain(self.raw_attrs_iter(code_range)),
            );
            to_attr(&clean)
        };
        for class in &mut attr.classes {
            if let Some(language) = class.strip_prefix("language-") {
                *class = text_from(language);
            }
        }
        if let Some([m_text, m_code, m_pre]) = self.marks.get(self.pos + 2..self.pos + 5)
            && m_text.kind == CompactKind::Text
            && m_code.kind == CompactKind::Close
            && m_code.tag == Tag::Code
            && m_pre.kind == CompactKind::Close
            && m_pre.tag == Tag::Pre
        {
            self.check_deadline_at_token(self.pos + 2)?;
            self.check_deadline_at_token(self.pos + 3)?;
            self.check_deadline_at_token(self.pos + 4)?;
            let raw = self.token_text(self.pos + 2);
            let text = text_from(raw.strip_suffix('\n').unwrap_or(raw));
            self.ended_at_eof = false;
            self.pos += 5;
            out.push(Block::code_block(attr, text));
            return Ok(());
        }
        let mut text = Text::with_capacity(128);
        let mut idx = self.pos + 2;
        let len = self.marks.len();
        self.ended_at_eof = true;
        while idx < len {
            self.check_deadline_at_token(idx)?;
            let Some(&mark) = self.marks.get(idx) else {
                break;
            };
            match mark.kind {
                CompactKind::Text => text.push_str(self.token_text(idx)),
                CompactKind::Open if mark.tag == Tag::Br => text.push('\n'),
                CompactKind::Close if mark.tag == Tag::Pre => {
                    self.ended_at_eof = false;
                    idx += 1;
                    break;
                }
                CompactKind::Close if mark.tag.is_cell() => {
                    self.ended_at_eof = false;
                    break;
                }
                _ => {}
            }
            idx += 1;
        }
        self.pos = idx;
        if text.ends_with('\n') {
            text.pop();
        }
        out.push(Block::code_block(attr, text));
        Ok(())
    }

    pub(super) fn list(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let Some(Node::Open(tag, attr_range)) = self.peek() else {
            return Err(Stop::Fail);
        };
        let ordered = tag == Tag::Ol;
        let list_attr = if ordered {
            if attr_range.is_empty() {
                weavon_ast::ListAttributes::default()
            } else {
                list_attributes(&self.clean_attrs(attr_range))
            }
        } else {
            weavon_ast::ListAttributes::default()
        };
        let list = self.element();
        let items = self.nested(|parser| {
            parser.pos += 1;
            let mut items: Vec<Vec<Block>> = Vec::with_capacity(4);
            let mut item_id = Text::default();
            let mut after_block = false;
            while !parser.ends(list) {
                parser.step()?;
                match parser.peek() {
                    Some(Node::Open(Tag::Li, item_range)) => {
                        let start = parser.pos;
                        let item = parser.list_item(item_range)?;
                        parser.record_span(Some(weavon_core::NodeKind::Item), start);
                        identify_item(std::mem::take(&mut item_id), items.last_mut());
                        items.push(item);
                        item_id = parser.item_id(item_range);
                        after_block = false;
                    }
                    Some(Node::Text(text)) if !after_block && is_blank(text) => {
                        parser.pos += 1;
                    }
                    Some(Node::Comment) if !after_block => parser.pos += 1,
                    Some(Node::Close(_)) => return Err(Stop::Fail),
                    view => {
                        let mut blocks = Vec::new();
                        // Blank text after a block starts plain text, and
                        // that text also takes the stray close tags.
                        if matches!(view, Some(Node::Text(_))) {
                            parser.plain_or_raw(&mut blocks)?;
                        } else {
                            parser.block(&mut blocks)?;
                        }
                        match items.last_mut() {
                            Some(last) => last.append(&mut blocks),
                            None => items.push(blocks),
                        }
                        after_block = true;
                    }
                }
            }
            if parser.ended_at_eof {
                return Err(Stop::Fail);
            }
            identify_item(item_id, items.last_mut());
            Ok(items)
        })?;
        let items = items
            .into_iter()
            .map(|item| fix_plains(item, true))
            .collect();
        out.push(if ordered {
            Block::ordered_list(list_attr, items)
        } else {
            Block::BulletList(items)
        });
        Ok(())
    }

    fn list_item(&mut self, attr_range: AttrRange) -> Parse<Vec<Block>> {
        if attr_range.is_empty()
            && self.spans.is_none()
            && let Some(text) = self.only_text()
            && let Some((_, items, _)) = self.plain_words(text)
        {
            self.skip_text_element()?;
            return Ok(plain_block(items));
        }
        let was = std::mem::replace(&mut self.in_list_item, true);
        let content = self.blocks_in();
        self.in_list_item = was;
        content
    }

    pub(super) fn item_id(&self, attr_range: AttrRange) -> Text {
        if attr_range.is_empty() {
            return Text::default();
        }
        text_from(attribute(&self.clean_attrs(attr_range), "id").unwrap_or_default())
    }

    pub(super) fn definition_list(&mut self, out: &mut Vec<Block>) -> Parse<()> {
        let mut visited: Vec<usize> = Vec::new();
        let items = self.nested(|parser| parser.definition_items(&mut visited));
        if items == Err(Stop::Fail) {
            // The rest of a definition list does not depend on its open tag.
            // A later list that reaches one of these parts fails in the same way.
            let flag = self.block_flag(FAILED_DEFINITION_PART);
            for index in visited {
                if let Some(mark) = self.marks.get_mut(index) {
                    mark.failed |= flag;
                }
            }
        }
        out.push(Block::DefinitionList(items?));
        Ok(())
    }

    /// Returns true when an earlier definition list failed after it read
    /// the `dt` or `dd` element at the current token.
    fn definition_part_failed(&mut self, visited: &mut Vec<usize>) -> bool {
        visited.push(self.pos);
        let flag = self.block_flag(FAILED_DEFINITION_PART);
        self.marks
            .get(self.pos)
            .is_some_and(|mark| mark.failed & flag != 0)
    }

    fn definition_items(&mut self, visited: &mut Vec<usize>) -> Parse<Vec<DefinitionItem>> {
        self.pos += 1;
        let mut items: Vec<DefinitionItem> = Vec::new();
        loop {
            if self.ends_definition_list() {
                return Ok(items);
            }
            self.skip_to_definition_part();
            let mut term_exact: Option<Vec<Inline>> = None;
            let mut term: Option<Inlines> = None;
            let mut terms = 0usize;
            while self.at_open(Tag::Dt) {
                if let Err(stop) = self.step() {
                    if let Some(t) = term {
                        self.recycle_inlines(t);
                    }
                    return Err(stop);
                }
                if self.definition_part_failed(visited) {
                    if let Some(t) = term {
                        self.recycle_inlines(t);
                    }
                    return Err(Stop::Fail);
                }
                if terms == 0 {
                    term_exact = Some(self.inlines_in_trimmed_exact()?);
                } else {
                    let t =
                        term.get_or_insert_with(|| Inlines(term_exact.take().unwrap_or_default()));
                    let mut part = match self.inlines_in() {
                        Ok(part) => part,
                        Err(stop) => {
                            if let Some(t) = term {
                                self.recycle_inlines(t);
                            }
                            return Err(stop);
                        }
                    };
                    while matches!(part.0.last(), Some(Inline::Space | Inline::SoftBreak)) {
                        part.0.pop();
                    }
                    let lead = part
                        .0
                        .iter()
                        .take_while(|inline| matches!(inline, Inline::Space | Inline::SoftBreak))
                        .count();
                    if lead > 0 {
                        part.0.drain(..lead);
                    }
                    if !t.0.is_empty() {
                        t.0.push(Inline::LineBreak);
                    }
                    t.append_from(&mut part);
                    self.recycle_inlines(part);
                }
                terms += 1;
                self.skip_to_definition_part();
            }
            if terms == 0 {
                return Err(Stop::Fail);
            }
            let mut definitions = Vec::new();
            while self.at_open(Tag::Dd) {
                if let Err(stop) = self.step() {
                    if let Some(t) = term {
                        self.recycle_inlines(t);
                    }
                    return Err(stop);
                }
                if self.definition_part_failed(visited) {
                    if let Some(t) = term {
                        self.recycle_inlines(t);
                    }
                    return Err(Stop::Fail);
                }
                if self.spans.is_none()
                    && let Some(text) = self.only_text()
                    && let Some((_, items, _)) = self.plain_words(text)
                {
                    if let Err(stop) = self.skip_text_element() {
                        if let Some(t) = term {
                            self.recycle_inlines(t);
                        }
                        return Err(stop);
                    }
                    definitions.push(plain_block(items));
                } else {
                    let content = match self.blocks_in() {
                        Ok(content) => content,
                        Err(stop) => {
                            if let Some(t) = term {
                                self.recycle_inlines(t);
                            }
                            return Err(stop);
                        }
                    };
                    definitions.push(fix_plains(content, true));
                }
                self.skip_to_definition_part();
            }
            if definitions.is_empty() {
                if let Some(t) = term {
                    self.recycle_inlines(t);
                }
                return Err(Stop::Fail);
            }
            let exact_term = match term {
                Some(t) => self.finish_inlines(t),
                None => term_exact.unwrap_or_default(),
            };
            items.push((exact_term, definitions));
        }
    }

    /// Returns true at the end of the input or at the close tag of a
    /// definition list, which it consumes.
    fn ends_definition_list(&mut self) -> bool {
        match self.marks.get(self.pos) {
            Some(&Mark {
                kind: CompactKind::Close,
                tag: Tag::Dl,
                ..
            }) => {
                self.pos += 1;
                true
            }
            Some(&Mark {
                kind: CompactKind::Close,
                tag: Tag::Td | Tag::Th,
                ..
            }) => true,
            _ => false,
        }
    }

    /// Moves to the next `dt` or `dd` open tag or to the `dl` close tag.
    fn skip_to_definition_part(&mut self) {
        if self.next_definition_part.is_empty() {
            let len = self.marks.len();
            let scan_end = self.pos.saturating_add(16).min(len);
            let next = self
                .marks
                .get(self.pos..scan_end)
                .and_then(|slice| slice.iter().position(|&mark| is_definition_part_mark(mark)))
                .map(|rel| self.pos + rel);
            if next.is_some() || scan_end == len {
                self.pos = next.unwrap_or(len);
                return;
            }
            let mut parts = vec![len; len];
            let mut part = len;
            for (index, next) in parts.iter_mut().enumerate().rev() {
                if self
                    .marks
                    .get(index)
                    .is_some_and(|&mark| is_definition_part_mark(mark))
                {
                    part = index;
                }
                *next = part;
            }
            self.next_definition_part = parts;
        }
        if let Some(&next) = self.next_definition_part.get(self.pos) {
            self.pos = next;
        }
    }
}

/// Makes each `Plain` a `Para` when the list has a block that needs a
/// paragraph next to it, as Pandoc does for the document, a block quote, a
/// list item and a definition.
pub(crate) fn fix_plains(mut blocks: Vec<Block>, in_list: bool) -> Vec<Block> {
    let needs_paragraphs = blocks.iter().any(|block| match block {
        Block::Para(_) | Block::CodeBlock(..) | Block::Header(..) | Block::BlockQuote(_) => true,
        Block::BulletList(_) | Block::OrderedList(..) | Block::DefinitionList(_) => !in_list,
        _ => false,
    });
    if needs_paragraphs {
        for block in &mut blocks {
            if let Block::Plain(inlines) = block {
                *block = Block::Para(std::mem::take(inlines));
            }
        }
    }
    blocks
}

/// Puts the identifier of a list item on its first `Plain`, or on a `Div`
/// around the item. The item includes the blocks between it and the next one.
fn identify_item(id: Text, item: Option<&mut Vec<Block>>) {
    let Some(item) = item else { return };
    if id.is_empty() {
        return;
    }
    let attr = Attr::new(id, Vec::new(), Vec::new());
    if let Some(Block::Plain(inlines)) = item.first_mut() {
        let inner = std::mem::take(inlines);
        inlines.push(Inline::span(attr, inner));
    } else {
        *item = vec![Block::div(attr, std::mem::take(item))];
    }
}

/// The attributes of an ordered list: the start number and the number style.
fn list_attributes(clean: &[(&str, &str)]) -> ListAttributes {
    let start = attribute(clean, "start")
        .and_then(read_integer)
        .unwrap_or(1);
    let from_type = attribute(clean, "type").and_then(|kind| {
        weavon_ast::match_name! { kind,
            "1" => Some(ListNumberStyle::Decimal),
            "a" => Some(ListNumberStyle::LowerAlpha),
            "A" => Some(ListNumberStyle::UpperAlpha),
            "i" => Some(ListNumberStyle::LowerRoman),
            "I" => Some(ListNumberStyle::UpperRoman),
            _ => None,
        }
    });
    let from_class = || {
        attribute(clean, "class")
            .unwrap_or_default()
            .split_whitespace()
            .find_map(style_from_name)
    };
    let from_style = || {
        attribute(clean, "style")
            .and_then(|style| {
                style_property(style, "list-style-type")
                    .or_else(|| style_property(style, "list-style"))
            })
            .and_then(|name| style_from_name(&name))
    };
    ListAttributes {
        start,
        style: from_type
            .or_else(from_class)
            .or_else(from_style)
            .unwrap_or(ListNumberStyle::DefaultStyle),
        delim: ListNumberDelim::DefaultDelim,
    }
}

#[cold]
#[inline(never)]
fn push_figure_run(runs: &mut Vec<i32>, caption: bool, mut added: usize) {
    let cap = i32::MAX as usize;
    while added > 0 {
        let chunk = added.min(cap) as i32;
        let signed = if caption { -chunk } else { chunk };
        if let Some(last) = runs.last_mut()
            && (*last < 0) == caption
            && let Some(sum) = last.checked_add(signed)
        {
            *last = sum;
        } else {
            runs.push(signed);
        }
        added -= chunk as usize;
    }
}

fn style_from_name(name: &str) -> Option<ListNumberStyle> {
    weavon_ast::match_name! { name,
        "decimal" => Some(ListNumberStyle::Decimal),
        "lower-alpha" => Some(ListNumberStyle::LowerAlpha),
        "upper-alpha" => Some(ListNumberStyle::UpperAlpha),
        "lower-roman" => Some(ListNumberStyle::LowerRoman),
        "upper-roman" => Some(ListNumberStyle::UpperRoman),
        _ => None,
    }
}
