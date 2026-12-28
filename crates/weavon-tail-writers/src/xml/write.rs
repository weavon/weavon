use crate::CrateResult as Result;
use weavon_archive::xml::{escape_xml_attr, escape_xml_text_quot};
use weavon_ast::OrderedMap;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::*;
use weavon_core::{Context, WriterOptions};

enum Next<'a> {
    End(&'static str),
    EndLines(&'static str),
    Line(&'static str, &'a [Inline]),
    Lines(&'a [Vec<Inline>]),
    Inlines(&'a [Inline], usize),
    Blocks(&'a [Block]),
    Items(&'static str, &'a [Vec<Block>]),
    Definitions(&'a [(Vec<Inline>, Vec<Vec<Block>>)]),
    Citations(&'a [Citation]),
    Caption(&'a Caption),
    Columns(&'a [ColSpec]),
    Bodies(&'a [TableBody]),
    Section(&'static str, Option<&'a Attr>, &'a [Row]),
    Rows(&'a [Row]),
    Cells(&'a [Cell]),
    Metas(&'a [MetaValue]),
    Entries(Box<ordered_map::Iter<'a, MetaValue>>),
}

struct XmlWriter<'a> {
    output: String,
    limit: u64,
    over_limit: bool,
    stack: Vec<Next<'a>>,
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
        limit: crate::output_limit(context),
        over_limit: false,
        stack: Vec::new(),
        in_tag: false,
        level: 0,
    };
    if options.template.is_some() {
        writer.push("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        writer.start("Pandoc");
        let mut api_version = String::new();
        for (index, part) in PANDOC_API_VERSION.iter().enumerate() {
            if index > 0 {
                api_version.push(',');
            }
            api_version.push_str(&weavon_data::i64_str(*part));
        }
        writer.attr("api-version", &api_version);
        writer.level = 1;
        writer.newline();
        writer.start("meta");
        writer.entries("meta", &doc.meta.0);
        let blocks = std::slice::from_ref(&doc.blocks);
        writer.stack.push(Next::Items("blocks", blocks));
        writer.stack.push(Next::EndLines("Pandoc"));
        writer.run();
    } else {
        for block in &doc.blocks {
            writer.block(block);
            writer.run();
            if writer.over_limit {
                break;
            }
        }
    }
    if writer.over_limit {
        return Err(crate::BoxError::from(crate::app_err(
            "The XML output exceeds the size limit.",
        )));
    }
    Ok(writer.output)
}

impl<'a> XmlWriter<'a> {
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
        if self.over_limit {
            return;
        }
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
        self.in_tag = true;
    }

    fn end(&mut self, name: &str) {
        if std::mem::take(&mut self.in_tag) {
            self.push(" />");
        } else {
            self.push("</");
            self.push(name);
            self.push(">");
        }
    }

    fn end_lines(&mut self, name: &str) {
        self.level = self.level.saturating_sub(1);
        if !self.in_tag {
            self.newline();
        }
        self.end(name);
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
            if self.over_limit {
                break;
            }
            if key.is_empty() {
                continue;
            }
            let escaped = escape_attr_name(key);
            self.attr(&escaped, value);
        }
    }

    fn start_with(&mut self, name: &'static str, attr: &Attr) {
        self.start(name);
        self.identity(attr);
        self.pairs(attr);
    }

    fn text(&mut self, name: &str, text: &str) {
        self.close_start_tag();
        self.escaped(text, false);
        self.end(name);
    }

    fn mixed(&mut self, name: &'static str, items: &'a [Inline]) {
        self.start(name);
        self.inlines(name, items);
    }

    fn inlines(&mut self, name: &'static str, items: &'a [Inline]) {
        self.stack.push(Next::Inlines(items, 0));
        self.stack.push(Next::End(name));
    }

    fn lines(&mut self, name: &'static str, content: Next<'a>) {
        self.level += 1;
        self.stack.push(content);
        self.stack.push(Next::EndLines(name));
    }

    fn entries(&mut self, name: &'static str, entries: &'a OrderedMap<MetaValue>) {
        self.lines(name, Next::Entries(Box::new(entries.iter())));
    }

    fn run(&mut self) {
        self.stack.reverse();
        while !self.over_limit
            && let Some(next) = self.stack.pop()
        {
            let rest = self.stack.len();
            self.write(next);
            self.stack.at_mut(rest..).reverse();
        }
    }

    fn write(&mut self, next: Next<'a>) {
        match next {
            Next::End(name) => self.end(name),
            Next::EndLines(name) => self.end_lines(name),
            Next::Line(name, items) => {
                self.newline();
                self.mixed(name, items);
            }
            Next::Lines([line, rest @ ..]) => {
                self.newline();
                self.mixed("line", line);
                self.stack.push(Next::Lines(rest));
            }
            Next::Inlines(items, from) => self.inlines_until_nested(items, from),
            Next::Blocks([block, rest @ ..]) => {
                self.newline();
                self.block(block);
                self.stack.push(Next::Blocks(rest));
            }
            Next::Items(name, [item, rest @ ..]) => {
                self.newline();
                self.start(name);
                self.lines(name, Next::Blocks(item));
                self.stack.push(Next::Items(name, rest));
            }
            Next::Definitions([(term, definitions), rest @ ..]) => {
                self.newline();
                self.start("item");
                self.level += 1;
                self.stack.extend([
                    Next::Line("term", term),
                    Next::Items("def", definitions),
                    Next::EndLines("item"),
                    Next::Definitions(rest),
                ]);
            }
            Next::Citations([citation, rest @ ..]) => {
                self.newline();
                self.start("Citation");
                self.attr("id", &citation.id);
                self.attr("mode", citation_mode_name(citation.mode));
                self.number("note-num", citation.note_num);
                self.number("hash", citation.hash);
                self.level += 1;
                for (name, items) in [("prefix", &citation.prefix), ("suffix", &citation.suffix)] {
                    if !items.is_empty() {
                        self.stack.push(Next::Line(name, items));
                    }
                }
                self.stack.push(Next::EndLines("Citation"));
                self.stack.push(Next::Citations(rest));
            }
            Next::Caption(caption) => {
                self.newline();
                self.start("Caption");
                if let Some(short) = &caption.short {
                    self.stack.push(Next::Line("ShortCaption", short));
                }
                self.lines("Caption", Next::Blocks(&caption.long));
            }
            Next::Columns(columns) => self.columns(columns),
            Next::Bodies([body, rest @ ..]) => {
                self.newline();
                self.start("TableBody");
                self.identity(&body.attr);
                self.number("row-head-columns", body.row_head_columns);
                self.pairs(&body.attr);
                self.level += 1;
                self.stack.extend([
                    Next::Section("header", None, &body.head),
                    Next::Section("body", None, &body.body),
                    Next::EndLines("TableBody"),
                    Next::Bodies(rest),
                ]);
            }
            Next::Section(name, attr, rows) => {
                self.newline();
                self.start(name);
                if let Some(attr) = attr {
                    self.identity(attr);
                    self.pairs(attr);
                }
                self.lines(name, Next::Rows(rows));
            }
            Next::Rows([row, rest @ ..]) => {
                self.newline();
                self.start_with("Row", &row.attr);
                self.lines("Row", Next::Cells(&row.cells));
                self.stack.push(Next::Rows(rest));
            }
            Next::Cells([cell, rest @ ..]) => {
                self.newline();
                self.cell(cell);
                self.stack.push(Next::Cells(rest));
            }
            Next::Metas([value, rest @ ..]) => {
                self.newline();
                self.meta(value);
                self.stack.push(Next::Metas(rest));
            }
            Next::Entries(mut entries) => {
                if let Some((key, value)) = entries.next() {
                    self.newline();
                    self.start("entry");
                    self.attr("key", key);
                    self.lines("entry", Next::Metas(std::slice::from_ref(value)));
                    self.stack.push(Next::Entries(entries));
                }
            }
            Next::Lines([])
            | Next::Blocks([])
            | Next::Items(_, [])
            | Next::Definitions([])
            | Next::Citations([])
            | Next::Bodies([])
            | Next::Rows([])
            | Next::Cells([])
            | Next::Metas([]) => {}
        }
    }

    fn meta(&mut self, value: &'a MetaValue) {
        match value {
            MetaValue::MetaString(text) => {
                self.start("MetaString");
                self.text("MetaString", text);
            }
            MetaValue::MetaBool(value) => {
                self.start("MetaBool");
                self.attr("value", if *value { "true" } else { "false" });
                self.end("MetaBool");
            }
            MetaValue::MetaInlines(items) => self.mixed("MetaInlines", items),
            MetaValue::MetaBlocks(blocks) => {
                self.start("MetaBlocks");
                self.lines("MetaBlocks", Next::Blocks(blocks));
            }
            MetaValue::MetaList(items) => {
                self.start("MetaList");
                self.lines("MetaList", Next::Metas(items));
            }
            MetaValue::MetaMap(entries) => {
                self.start("MetaMap");
                self.entries("MetaMap", entries);
            }
        }
    }

    fn columns(&mut self, columns: &[ColSpec]) {
        self.newline();
        self.start("colspecs");
        self.level += 1;
        for col in columns {
            if self.over_limit {
                return;
            }
            self.newline();
            self.start("ColSpec");
            self.attr("alignment", align_name(col.align));
            let width = match col.width {
                ColWidth::ColWidth(width) => weavon_ast::json::show_double(width),
                ColWidth::ColWidthDefault => "0".into(),
            };
            self.attr("col-width", &width);
            self.end("ColSpec");
        }
        self.end_lines("colspecs");
    }

    fn cell(&mut self, cell: &'a Cell) {
        self.start("Cell");
        self.identity(&cell.attr);
        for (key, span) in [("col-span", cell.col_span), ("row-span", cell.row_span)] {
            if span != 1 {
                self.number(key, span);
            }
        }
        self.attr("alignment", align_name(cell.align));
        self.pairs(&cell.attr);
        self.lines("Cell", Next::Blocks(&cell.content));
    }

    fn block(&mut self, block: &'a Block) {
        match block {
            Block::Plain(items) => self.mixed("Plain", items),
            Block::Para(items) => self.mixed("Para", items),
            Block::Header(b) => {
                self.start_with("Header", &b.1);
                self.number("level", b.0);
                self.inlines("Header", &b.2);
            }
            Block::LineBlock(lines) => {
                self.start("LineBlock");
                self.lines("LineBlock", Next::Lines(lines));
            }
            Block::CodeBlock(b) => {
                self.start_with("CodeBlock", &b.0);
                self.text("CodeBlock", &b.1);
            }
            Block::RawBlock(b) => {
                self.start("RawBlock");
                self.attr("format", &b.0.0);
                self.text("RawBlock", &b.1);
            }
            Block::BlockQuote(blocks) => {
                self.start("BlockQuote");
                self.lines("BlockQuote", Next::Blocks(blocks));
            }
            Block::Div(b) => {
                self.start_with("Div", &b.0);
                self.lines("Div", Next::Blocks(&b.1));
            }
            Block::BulletList(items) => {
                self.start("BulletList");
                self.lines("BulletList", Next::Items("item", items));
            }
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                self.start("OrderedList");
                self.number("start", attr.start);
                self.attr("number-style", list_style_name(attr.style));
                self.attr("number-delim", list_delim_name(attr.delim));
                self.lines("OrderedList", Next::Items("item", items));
            }
            Block::DefinitionList(items) => {
                self.start("DefinitionList");
                self.lines("DefinitionList", Next::Definitions(items));
            }
            Block::HorizontalRule => {
                self.start("HorizontalRule");
                self.end("HorizontalRule");
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                self.start_with("Figure", attr);
                self.stack.push(Next::Caption(caption));
                self.lines("Figure", Next::Blocks(blocks));
            }
            Block::Table(table) => {
                self.start_with("Table", &table.attr);
                self.level += 1;
                let (head, foot) = (&table.head, &table.foot);
                self.stack.extend([
                    Next::Caption(&table.caption),
                    Next::Columns(&table.col_specs),
                    Next::Section("TableHead", Some(&head.attr), &head.rows),
                    Next::Bodies(&table.bodies),
                    Next::Section("TableFoot", Some(&foot.attr), &foot.rows),
                    Next::EndLines("Table"),
                ]);
            }
        }
    }

    fn inlines_until_nested(&mut self, items: &'a [Inline], from: usize) {
        let open = self.stack.len();
        let is_space = |index| matches!(items.get(index), Some(Inline::Space));
        let text_whitespace = |index: usize| match items.get(index) {
            Some(Inline::SoftBreak) => true,
            Some(Inline::Space) => {
                index > 0 && index + 1 < items.len() && !is_space(index - 1) && !is_space(index + 1)
            }
            _ => false,
        };
        let mut i = from;
        let mut after_text = false;
        while !self.over_limit
            && let Some(item) = items.get(i)
        {
            let start = i;
            let string_after_text = std::mem::take(&mut after_text);
            i += 1;
            while is_space(start) && is_space(i) {
                i += 1;
            }
            let adjacent = text_whitespace(i) || start.checked_sub(1).is_some_and(text_whitespace);
            let name = match item {
                Inline::Space if !text_whitespace(start) || adjacent => "Space",
                Inline::SoftBreak if adjacent => "SoftBreak",
                Inline::Str(text)
                    if !(string_after_text || text.is_empty() || text.contains(' ')) =>
                {
                    self.close_start_tag();
                    self.escaped(text, false);
                    after_text = true;
                    continue;
                }
                _ => {
                    self.inline(item);
                    if self.stack.len() > open {
                        self.stack.push(Next::Inlines(items, i));
                        return;
                    }
                    continue;
                }
            };
            self.start(name);
            if i - start > 1 {
                self.attr("count", &(i - start).to_string());
            }
            self.end(name);
        }
    }

    fn inline(&mut self, inline: &'a Inline) {
        match inline {
            Inline::Str(text) => {
                self.start("Str");
                if !text.is_empty() {
                    self.attr("content", text);
                }
                self.end("Str");
            }
            Inline::Space => {
                self.close_start_tag();
                self.push(" ");
            }
            Inline::SoftBreak => self.newline(),
            Inline::LineBreak => {
                self.start("LineBreak");
                self.end("LineBreak");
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
                self.inlines("Quoted", items);
            }
            Inline::Code(b) => {
                self.start_with("Code", &b.0);
                self.text("Code", &b.1);
            }
            Inline::Math(kind, text) => {
                self.start("Math");
                self.attr("math-type", math_name(*kind));
                self.text("Math", text);
            }
            Inline::RawInline(b) => {
                self.start("RawInline");
                self.attr("format", &b.0.0);
                self.text("RawInline", &b.1);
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
                self.inlines(name, items);
            }
            Inline::Span(b) => {
                self.start_with("Span", &b.0);
                self.inlines("Span", &b.1);
            }
            Inline::Note(blocks) => {
                self.start("Note");
                self.lines("Note", Next::Blocks(blocks));
            }
            Inline::Cite(b) => {
                self.start("Cite");
                self.start("citations");
                self.lines("citations", Next::Citations(&b.0));
                self.inlines("Cite", &b.1);
            }
        }
    }
}

fn is_xml_name_start(ch: char) -> bool {
    matches!(
        ch,
        'A'..='Z'
            | '_'
            | 'a'..='z'
            | '\u{C0}'..='\u{D6}'
            | '\u{D8}'..='\u{F6}'
            | '\u{F8}'..='\u{2FF}'
            | '\u{370}'..='\u{37D}'
            | '\u{37F}'..='\u{1FFF}'
            | '\u{200C}'..='\u{200D}'
            | '\u{2070}'..='\u{218F}'
            | '\u{2C00}'..='\u{2FEF}'
            | '\u{3001}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FDCF}'
            | '\u{FDF0}'..='\u{FFFD}'
            | '\u{10000}'..='\u{EFFFF}'
    )
}

fn is_xml_name_char(ch: char) -> bool {
    is_xml_name_start(ch)
        || matches!(
            ch,
            '-' | '.' | '0'..='9' | '\u{B7}' | '\u{0300}'..='\u{036F}' | '\u{203F}'..='\u{2040}'
        )
}

fn escape_attr_name(key: &str) -> std::borrow::Cow<'_, str> {
    let mut chars = key.chars().peekable();
    let mut index = 0usize;
    let mut needs_escape = false;
    while let Some(ch) = chars.next() {
        let valid = if index == 0 {
            is_xml_name_start(ch)
        } else {
            is_xml_name_char(ch)
        };
        if !valid || (ch == '_' && chars.peek() == Some(&'x')) {
            needs_escape = true;
            break;
        }
        index += 1;
    }
    if !needs_escape {
        return std::borrow::Cow::Borrowed(key);
    }
    let mut out = String::with_capacity(key.len() + 8);
    let mut chars = key.chars().peekable();
    let mut index = 0usize;
    while let Some(ch) = chars.next() {
        let valid = if index == 0 {
            is_xml_name_start(ch)
        } else {
            is_xml_name_char(ch)
        };
        if valid && !(ch == '_' && chars.peek() == Some(&'x')) {
            out.push(ch);
        } else {
            out.push_str("_x");
            let code = u64::from(u32::from(ch));
            let width = if code > 0xF_FFFF {
                6
            } else if code > 0xFFFF {
                5
            } else {
                4
            };
            weavon_data::push_hex(&mut out, code, width, true);
            out.push('_');
        }
        index += 1;
    }
    std::borrow::Cow::Owned(out)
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

#[cfg(test)]
#[allow(clippy::expect_used, reason = "test setup failure stops the test")]
mod tests {
    use super::*;
    use weavon_templates::Template;

    #[test]
    fn standalone_xml_writes_current_api_version() {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(vec![Inline::Str("hi".into())])],
        };
        let mut options = WriterOptions::default();
        let mut load = |_: &str| Err::<String, &str>("");
        options.template = Some(Template::compile("$body$", "", 16, &mut load).expect("template"));
        let out = write(&doc, &options, &mut Context::pure()).expect("write standalone xml");
        assert!(
            out.starts_with(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Pandoc api-version=\"1,24\">\n"
            ),
            "unexpected xml header: {out}"
        );
    }

    #[test]
    fn attribute_names_escape_each_character_that_cannot_stay_at_its_position() {
        for (key, expected) in [
            ("a:b", "a_x003A_b"),
            ("a\u{b7}\u{300}\u{203f}9", "a\u{b7}\u{300}\u{203f}9"),
            ("\u{b7}a", "_x00B7_a"),
            ("\u{300}a", "_x0300_a"),
            ("\u{203f}a", "_x203F_a"),
            ("a\u{d7}\u{f7}", "a_x00D7__x00F7_"),
            ("\u{37d}\u{37e}\u{37f}", "\u{37d}_x037E_\u{37f}"),
            ("\u{fffd}\u{fffe}", "\u{fffd}_xFFFE_"),
            ("\u{effff}\u{f0000}", "\u{effff}_xF0000_"),
        ] {
            assert_eq!(escape_attr_name(key), expected, "{key:?}");
        }
    }

    #[test]
    fn xml_escapes_invalid_attribute_names_and_round_trips() {
        let attrs = vec![
            ("@click".into(), "f".into()),
            (":class".into(), "g".into()),
            ("a b".into(), "1".into()),
            ("1a".into(), "2".into()),
            ("".into(), "drop".into()),
            ("xml:lang".into(), "en".into()),
            ("-a".into(), "3".into()),
            (".a".into(), "4".into()),
            ("_x0040_a".into(), "5".into()),
            ("_x0000041_".into(), "10".into()),
            ("a_b".into(), "6".into()),
            ("\u{00E9}".into(), "7".into()),
            ("\u{1F600}".into(), "8".into()),
            ("\u{F0000}".into(), "9".into()),
        ];
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(vec![Inline::span(
                Attr::new("", Vec::new(), attrs.clone()),
                vec![Inline::Str("x".into())],
            )])],
        };
        let out = write(&doc, &WriterOptions::default(), &mut Context::pure()).expect("write xml");
        assert!(
            out.contains(
                r#"<Span _x0040_click="f" _x003A_class="g" a_x0020_b="1" _x0031_a="2" xml_x003A_lang="en" _x002D_a="3" _x002E_a="4" _x005F_x0040_a="5" _x005F_x0000041_="10" a_b="6" é="7" 😀="8" _xF0000_="9">x</Span>"#
            ),
            "unexpected xml output: {out}"
        );
        let wrapped = format!("<Pandoc><meta /><blocks>{out}</blocks></Pandoc>");
        let parsed = super::super::read(
            &weavon_core::Sources::from_text(wrapped),
            &weavon_core::ReaderOptions::default(),
            &mut Context::pure(),
        )
        .expect("parse xml");
        let expected_attrs: Vec<(Text, Text)> =
            attrs.into_iter().filter(|(k, _)| !k.is_empty()).collect();
        assert_eq!(
            parsed.blocks,
            vec![Block::Para(vec![Inline::span(
                Attr::new("", Vec::new(), expected_attrs),
                vec![Inline::Str("x".into())],
            )])]
        );
    }
}
