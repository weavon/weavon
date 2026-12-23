use std::collections::BTreeMap;

use crate::CrateResult as Result;
use weavon_archive::xml::{escape_xml_attr, escape_xml_text_quot};
use weavon_ast::*;
use weavon_core::{Context, WriterOptions};

struct XmlWriter {
    output: String,
    limit: u64,
    over_limit: bool,
    open: Vec<&'static str>,
    in_tag: bool,
    level: usize,
}

pub(crate) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<String> {
    let mut writer = XmlWriter {
        output: String::new(),
        limit: context.limits.max_input_size,
        over_limit: false,
        open: Vec::new(),
        in_tag: false,
        level: 0,
    };
    if options.template.is_some() {
        writer.push("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        writer.start("Pandoc");
        writer.attr("api-version", "1,23,1,2");
        writer.level = 1;
        writer.newline();
        writer.start("meta");
        writer.end_with_entries(&doc.meta.0);
        writer.newline();
        writer.start("blocks");
        writer.end_with_blocks(&doc.blocks);
        writer.end_lines();
    } else {
        for block in &doc.blocks {
            writer.block(block);
        }
    }
    if writer.over_limit {
        return Err(crate::BoxError::from(crate::app_err(
            "The XML output exceeds the size limit.",
        )));
    }
    Ok(writer.output)
}

impl XmlWriter {
    fn fits(&mut self, bytes: usize) -> bool {
        self.over_limit |= self.output.len().saturating_add(bytes) as u64 > self.limit;
        !self.over_limit
    }

    fn push(&mut self, text: &str) {
        if self.fits(text.len()) {
            self.output.push_str(text);
        }
    }

    fn escaped(&mut self, value: &str, attr: bool) {
        for part in value.split_inclusive(['&', '<', '>', '"', '\'']) {
            if !self.fits(part.len()) {
                return;
            }
            let text = part.strip_suffix('\'').unwrap_or(part);
            if attr {
                escape_xml_attr(text, &mut self.output);
            } else {
                escape_xml_text_quot(text, &mut self.output);
            }
            self.push(if text.len() < part.len() { "&#39;" } else { "" });
        }
    }

    fn close_start_tag(&mut self) {
        if std::mem::take(&mut self.in_tag) {
            self.push(">");
        }
    }

    fn newline(&mut self) {
        self.close_start_tag();
        self.push("\n");
        let spaces = self.level.saturating_mul(2);
        if self.fits(spaces) {
            self.output.extend(std::iter::repeat_n(' ', spaces));
        }
    }

    fn start(&mut self, name: &'static str) {
        self.close_start_tag();
        self.push("<");
        self.push(name);
        self.open.push(name);
        self.in_tag = true;
    }

    fn end(&mut self) {
        let name = self.open.pop().unwrap_or_default();
        if std::mem::take(&mut self.in_tag) {
            self.push(" />");
        } else {
            self.push("</");
            self.push(name);
            self.push(">");
        }
    }

    fn end_lines(&mut self) {
        self.level = self.level.saturating_sub(1);
        if !self.in_tag {
            self.newline();
        }
        self.end();
    }

    fn attr(&mut self, key: &str, value: &str) {
        self.push(" ");
        self.push(key);
        self.push("=\"");
        self.escaped(value, true);
        self.push("\"");
    }

    fn number(&mut self, key: &str, value: i64) {
        self.attr(key, &value.to_string());
    }

    fn identity(&mut self, attr: &Attr) {
        if !attr.id.is_empty() {
            self.attr("id", &attr.id);
        }
        if !attr.classes.is_empty() {
            self.attr("class", &attr.classes.join(" "));
        }
    }

    fn pairs(&mut self, attr: &Attr) {
        for (key, value) in &attr.attributes {
            self.attr(key, value);
        }
    }

    fn start_with(&mut self, name: &'static str, attr: &Attr) {
        self.start(name);
        self.identity(attr);
        self.pairs(attr);
    }

    fn end_with_text(&mut self, text: &str) {
        self.close_start_tag();
        self.escaped(text, false);
        self.end();
    }

    fn mixed(&mut self, name: &'static str, items: &[Inline]) {
        self.start(name);
        self.end_with_inlines(items);
    }

    fn block_lines(&mut self, blocks: &[Block]) {
        for block in blocks {
            self.newline();
            self.block(block);
        }
    }

    fn end_with_blocks(&mut self, blocks: &[Block]) {
        self.level += 1;
        self.block_lines(blocks);
        self.end_lines();
    }

    fn items(&mut self, name: &'static str, items: &[Vec<Block>]) {
        for item in items {
            self.newline();
            self.start(name);
            self.end_with_blocks(item);
        }
    }

    fn end_with_metas(&mut self, values: &[MetaValue]) {
        self.level += 1;
        for value in values {
            self.newline();
            self.meta(value);
        }
        self.end_lines();
    }

    fn end_with_entries(&mut self, entries: &BTreeMap<Text, MetaValue>) {
        self.level += 1;
        for (key, value) in entries {
            self.newline();
            self.start("entry");
            self.attr("key", key);
            self.end_with_metas(std::slice::from_ref(value));
        }
        self.end_lines();
    }

    fn meta(&mut self, value: &MetaValue) {
        match value {
            MetaValue::MetaString(text) => {
                self.start("MetaString");
                self.end_with_text(text);
            }
            MetaValue::MetaBool(value) => {
                self.start("MetaBool");
                self.attr("value", if *value { "true" } else { "false" });
                self.end();
            }
            MetaValue::MetaInlines(items) => self.mixed("MetaInlines", items),
            MetaValue::MetaBlocks(blocks) => {
                self.start("MetaBlocks");
                self.end_with_blocks(blocks);
            }
            MetaValue::MetaList(items) => {
                self.start("MetaList");
                self.end_with_metas(items);
            }
            MetaValue::MetaMap(entries) => {
                self.start("MetaMap");
                self.end_with_entries(entries);
            }
        }
    }

    fn caption(&mut self, caption: &Caption) {
        self.newline();
        self.start("Caption");
        self.level += 1;
        if let Some(short) = &caption.short {
            self.newline();
            self.mixed("ShortCaption", short);
        }
        self.block_lines(&caption.long);
        self.end_lines();
    }

    fn table(&mut self, table: &Table) {
        self.start_with("Table", &table.attr);
        self.level += 1;
        self.caption(&table.caption);
        self.newline();
        self.start("colspecs");
        self.level += 1;
        for col in &table.col_specs {
            self.newline();
            self.start("ColSpec");
            self.attr("alignment", align_name(col.align));
            let width = match col.width {
                ColWidth::ColWidth(width) => weavon_ast::json::show_double(width),
                ColWidth::ColWidthDefault => "0".into(),
            };
            self.attr("col-width", &width);
            self.end();
        }
        self.end_lines();
        self.rows("TableHead", &table.head.attr, &table.head.rows);
        for body in &table.bodies {
            self.newline();
            self.start("TableBody");
            self.identity(&body.attr);
            self.number("row-head-columns", body.row_head_columns);
            self.pairs(&body.attr);
            self.level += 1;
            self.rows("header", &Attr::default(), &body.head);
            self.rows("body", &Attr::default(), &body.body);
            self.end_lines();
        }
        self.rows("TableFoot", &table.foot.attr, &table.foot.rows);
        self.end_lines();
    }

    fn rows(&mut self, name: &'static str, attr: &Attr, rows: &[Row]) {
        self.newline();
        self.start_with(name, attr);
        self.level += 1;
        for row in rows {
            self.newline();
            self.start_with("Row", &row.attr);
            self.level += 1;
            for cell in &row.cells {
                self.newline();
                self.cell(cell);
            }
            self.end_lines();
        }
        self.end_lines();
    }

    fn cell(&mut self, cell: &Cell) {
        self.start("Cell");
        self.identity(&cell.attr);
        for (key, span) in [("col-span", cell.col_span), ("row-span", cell.row_span)] {
            if span != 1 {
                self.number(key, span);
            }
        }
        self.attr("alignment", align_name(cell.align));
        self.pairs(&cell.attr);
        self.end_with_blocks(&cell.content);
    }

    fn definitions(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)]) {
        for (term, definitions) in items {
            self.newline();
            self.start("item");
            self.level += 1;
            self.newline();
            self.mixed("term", term);
            self.items("def", definitions);
            self.end_lines();
        }
    }

    fn citations(&mut self, citations: &[Citation]) {
        self.start("citations");
        self.level += 1;
        for citation in citations {
            self.newline();
            self.start("Citation");
            self.attr("id", &citation.id);
            self.attr("mode", citation_mode_name(citation.mode));
            self.number("note-num", citation.note_num);
            self.number("hash", citation.hash);
            self.level += 1;
            for (name, items) in [("prefix", &citation.prefix), ("suffix", &citation.suffix)] {
                if !items.is_empty() {
                    self.newline();
                    self.mixed(name, items);
                }
            }
            self.end_lines();
        }
        self.end_lines();
    }

    fn block(&mut self, block: &Block) {
        match block {
            Block::Plain(items) => self.mixed("Plain", items),
            Block::Para(items) => self.mixed("Para", items),
            Block::Header(b) => {
                self.start_with("Header", &b.1);
                self.number("level", b.0);
                self.end_with_inlines(&b.2);
            }
            Block::LineBlock(lines) => {
                self.start("LineBlock");
                self.level += 1;
                for line in lines {
                    self.newline();
                    self.mixed("line", line);
                }
                self.end_lines();
            }
            Block::CodeBlock(b) => {
                self.start_with("CodeBlock", &b.0);
                self.end_with_text(&b.1);
            }
            Block::RawBlock(b) => {
                self.start("RawBlock");
                self.attr("format", &b.0.0);
                self.end_with_text(&b.1);
            }
            Block::BlockQuote(blocks) => {
                self.start("BlockQuote");
                self.end_with_blocks(blocks);
            }
            Block::Div(b) => {
                self.start_with("Div", &b.0);
                self.end_with_blocks(&b.1);
            }
            Block::BulletList(items) => {
                self.start("BulletList");
                self.level += 1;
                self.items("item", items);
                self.end_lines();
            }
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                self.start("OrderedList");
                self.number("start", attr.start);
                self.attr("number-style", list_style_name(attr.style));
                self.attr("number-delim", list_delim_name(attr.delim));
                self.level += 1;
                self.items("item", items);
                self.end_lines();
            }
            Block::DefinitionList(items) => {
                self.start("DefinitionList");
                self.level += 1;
                self.definitions(items);
                self.end_lines();
            }
            Block::HorizontalRule => {
                self.start("HorizontalRule");
                self.end();
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                self.start_with("Figure", attr);
                self.level += 1;
                self.caption(caption);
                self.block_lines(blocks);
                self.end_lines();
            }
            Block::Table(table) => self.table(table),
        }
    }

    fn end_with_inlines(&mut self, items: &[Inline]) {
        let is_space = |index| matches!(items.get(index), Some(Inline::Space));
        let text_whitespace = |index: usize| match items.get(index) {
            Some(Inline::SoftBreak) => true,
            Some(Inline::Space) => {
                index > 0 && index + 1 < items.len() && !is_space(index - 1) && !is_space(index + 1)
            }
            _ => false,
        };
        let mut i = 0;
        while let Some(item) = items.get(i) {
            let start = i;
            i += 1;
            while is_space(start) && is_space(i) {
                i += 1;
            }
            let adjacent = text_whitespace(i) || start.checked_sub(1).is_some_and(text_whitespace);
            let name = match item {
                Inline::Space if !text_whitespace(start) || adjacent => "Space",
                Inline::SoftBreak if adjacent => "SoftBreak",
                _ => {
                    self.inline(item);
                    continue;
                }
            };
            self.start(name);
            if i - start > 1 {
                self.attr("count", &(i - start).to_string());
            }
            self.end();
        }
        self.end();
    }

    fn inline(&mut self, inline: &Inline) {
        match inline {
            Inline::Str(text) if text.is_empty() || text.contains(' ') => {
                self.start("Str");
                if !text.is_empty() {
                    self.attr("content", text);
                }
                self.end();
            }
            Inline::Str(text) => {
                self.close_start_tag();
                self.escaped(text, false);
            }
            Inline::Space => {
                self.close_start_tag();
                self.push(" ");
            }
            Inline::SoftBreak => self.newline(),
            Inline::LineBreak => {
                self.start("LineBreak");
                self.end();
            }
            Inline::Emph(items) => self.mixed("Emph", items),
            Inline::Strong(items) => self.mixed("Strong", items),
            Inline::Underline(items) => self.mixed("Underline", items),
            Inline::Strikeout(items) => self.mixed("Strikeout", items),
            Inline::Superscript(items) => self.mixed("Superscript", items),
            Inline::Subscript(items) => self.mixed("Subscript", items),
            Inline::SmallCaps(items) => self.mixed("SmallCaps", items),
            Inline::Quoted(kind, items) => {
                self.start("Quoted");
                self.attr("quote-type", quote_name(*kind));
                self.end_with_inlines(items);
            }
            Inline::Code(b) => {
                self.start_with("Code", &b.0);
                self.end_with_text(&b.1);
            }
            Inline::Math(kind, text) => {
                self.start("Math");
                self.attr("math-type", math_name(*kind));
                self.end_with_text(text);
            }
            Inline::RawInline(b) => {
                self.start("RawInline");
                self.attr("format", &b.0.0);
                self.end_with_text(&b.1);
            }
            Inline::Link(b) | Inline::Image(b) => {
                let (attr, items, target) = &**b;
                let (name, key) = if matches!(inline, Inline::Link(..)) {
                    ("Link", "href")
                } else {
                    ("Image", "src")
                };
                self.start_with(name, attr);
                for (key, value) in [(key, &target.url), ("title", &target.title)] {
                    if !value.is_empty() {
                        self.attr(key, value);
                    }
                }
                self.end_with_inlines(items);
            }
            Inline::Span(b) => {
                self.start_with("Span", &b.0);
                self.end_with_inlines(&b.1);
            }
            Inline::Note(blocks) => {
                self.start("Note");
                self.end_with_blocks(blocks);
            }
            Inline::Cite(b) => {
                self.start("Cite");
                self.citations(&b.0);
                self.end_with_inlines(&b.1);
            }
        }
    }
}

fn align_name(align: weavon_ast::Alignment) -> &'static str {
    use weavon_ast::Alignment::*;
    match align {
        AlignLeft => "AlignLeft",
        AlignRight => "AlignRight",
        AlignCenter => "AlignCenter",
        AlignDefault => "AlignDefault",
    }
}

fn citation_mode_name(mode: weavon_ast::CitationMode) -> &'static str {
    use weavon_ast::CitationMode::*;
    match mode {
        AuthorInText => "AuthorInText",
        SuppressAuthor => "SuppressAuthor",
        NormalCitation => "NormalCitation",
    }
}

fn list_style_name(style: weavon_ast::ListNumberStyle) -> &'static str {
    use weavon_ast::ListNumberStyle::*;
    match style {
        DefaultStyle => "DefaultStyle",
        Example => "Example",
        Decimal => "Decimal",
        LowerRoman => "LowerRoman",
        UpperRoman => "UpperRoman",
        LowerAlpha => "LowerAlpha",
        UpperAlpha => "UpperAlpha",
    }
}

fn list_delim_name(delim: weavon_ast::ListNumberDelim) -> &'static str {
    use weavon_ast::ListNumberDelim::*;
    match delim {
        DefaultDelim => "DefaultDelim",
        Period => "Period",
        OneParen => "OneParen",
        TwoParens => "TwoParens",
    }
}

fn quote_name(kind: weavon_ast::QuoteType) -> &'static str {
    match kind {
        weavon_ast::QuoteType::SingleQuote => "SingleQuote",
        weavon_ast::QuoteType::DoubleQuote => "DoubleQuote",
    }
}

fn math_name(kind: weavon_ast::MathType) -> &'static str {
    match kind {
        weavon_ast::MathType::DisplayMath => "DisplayMath",
        weavon_ast::MathType::InlineMath => "InlineMath",
    }
}
