use std::collections::BTreeMap;

use super::{
    BLOCK_PARA, BLOCK_PLAIN, CELL_FAST_P1, CELL_FAST_P2, CELL_FAST_P3, CELL_PLAIN_OPEN,
    COMPACT_TAG_CONTENT, COMPACT_TAG_OPEN, Decoder, ROW_FAST_OPEN,
};
use crate::json::swar::{
    starts_with_6, starts_with_10, starts_with_13, starts_with_16, starts_with_17, starts_with_18,
};
use crate::{
    API_VERSION, Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, ListAttributes,
    ListNumberDelim, ListNumberStyle, Meta, MetaValue, OrderedMap, Pandoc, Row, Table, TableBody,
    TableFoot, TableHead, Text,
};

impl<'a> Decoder<'a> {
    pub(super) fn blocks(&mut self) -> Option<Vec<Block>> {
        if !self.start()? {
            return Some(Vec::new());
        }
        let mut buffer = self.block_buffers.pop().unwrap_or_default();
        let can_fast = self.depth < self.limit;
        loop {
            let mut matched = false;
            if can_fast {
                let tail = self.bytes.get(self.pos..)?;
                let is_para = starts_with_16(tail, BLOCK_PARA);
                if is_para || starts_with_17(tail, BLOCK_PLAIN) {
                    self.pos += if is_para { 16 } else { 17 };
                    self.depth += 1;
                    let inlines = self.inlines()?;
                    self.end()?;
                    buffer.push(if is_para {
                        Block::Para(inlines)
                    } else {
                        Block::Plain(inlines)
                    });
                    matched = true;
                }
            }
            if !matched {
                self.block(&mut buffer)?;
            }
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    self.depth -= 1;
                    break;
                }
                _ => {
                    if !self.more(b']')? {
                        break;
                    }
                }
            }
        }
        let mut out = Vec::with_capacity(buffer.len());
        out.append(&mut buffer);
        self.block_buffers.push(buffer);
        Some(out)
    }

    /// Reads a block and puts it at the end of `out`, as `inline` does.
    fn block(&mut self, out: &mut Vec<Block>) -> Option<()> {
        if self.depth < self.limit
            && let Some(tail) = self.bytes.get(self.pos..)
            && starts_with_6(tail, COMPACT_TAG_OPEN)
        {
            let rest = &tail[6..];
            match rest.first().copied() {
                Some(b'H')
                    if rest.len() >= 12
                        && starts_with_6(rest, b"Header")
                        && starts_with_6(&rest[6..], COMPACT_TAG_CONTENT) =>
                {
                    self.pos += 18;
                    self.depth += 1;
                    self.open(b'[')?;
                    let level = self.int()?;
                    self.comma()?;
                    let attr = self.attr()?;
                    self.comma()?;
                    let inlines = self.inlines()?;
                    self.close(b']')?;
                    out.push(Block::header(level, attr, inlines));
                    return self.end();
                }
                Some(b'B') if starts_with_16(rest, br#"BulletList","c":"#) => {
                    self.pos += 22;
                    self.depth += 1;
                    out.push(Block::BulletList(self.list(Self::blocks)?));
                    return self.end();
                }
                Some(b'D')
                    if rest.len() >= 9
                        && &rest[..3] == b"Div"
                        && starts_with_6(&rest[3..], COMPACT_TAG_CONTENT) =>
                {
                    self.pos += 15;
                    self.depth += 1;
                    let (attr, blocks) = self.attr_blocks()?;
                    out.push(Block::div(attr, blocks));
                    return self.end();
                }
                Some(b'T')
                    if rest.len() >= 11
                        && &rest[..5] == b"Table"
                        && starts_with_6(&rest[5..], COMPACT_TAG_CONTENT) =>
                {
                    self.pos += 17;
                    self.depth += 1;
                    out.push(Block::Table(self.table()?));
                    return self.end();
                }
                Some(b'C')
                    if rest.len() >= 15
                        && starts_with_10(rest, br#"CodeBlock""#)
                        && starts_with_6(&rest[9..], COMPACT_TAG_CONTENT) =>
                {
                    self.pos += 21;
                    self.depth += 1;
                    let (attr, text) = self.attr_text()?;
                    out.push(Block::code_block(attr, text));
                    return self.end();
                }
                _ => {}
            }
        }
        let (name, content) = self.tag()?;
        if !content {
            if name != "HorizontalRule" {
                return None;
            }
            out.push(Block::HorizontalRule);
            return Some(());
        }
        match name.as_bytes() {
            b"Plain" => out.push(Block::Plain(self.inlines()?)),
            b"Para" => out.push(Block::Para(self.inlines()?)),
            b"LineBlock" => out.push(Block::LineBlock(self.list(Self::inlines)?)),
            b"CodeBlock" => {
                let (attr, text) = self.attr_text()?;
                out.push(Block::code_block(attr, text));
            }
            b"RawBlock" => {
                let (format, text) = self.format_text()?;
                out.push(Block::raw_block(format, text));
            }
            b"BlockQuote" => out.push(Block::BlockQuote(self.blocks()?)),
            b"OrderedList" => {
                self.open(b'[')?;
                let attributes = self.list_attributes()?;
                self.comma()?;
                let items = self.list(Self::blocks)?;
                self.close(b']')?;
                out.push(Block::ordered_list(attributes, items));
            }
            b"BulletList" => out.push(Block::BulletList(self.list(Self::blocks)?)),
            b"DefinitionList" => out.push(Block::DefinitionList(self.list(Self::definition)?)),
            b"Header" => {
                self.open(b'[')?;
                let level = self.int()?;
                self.comma()?;
                let attr = self.attr()?;
                self.comma()?;
                let inlines = self.inlines()?;
                self.close(b']')?;
                out.push(Block::header(level, attr, inlines));
            }
            b"Table" => out.push(Block::Table(self.table()?)),
            b"Figure" => {
                self.open(b'[')?;
                let attr = self.attr()?;
                self.comma()?;
                let caption = self.caption()?;
                self.comma()?;
                let blocks = self.blocks()?;
                self.close(b']')?;
                out.push(Block::figure(attr, caption, blocks));
            }
            b"Div" => {
                let (attr, blocks) = self.attr_blocks()?;
                out.push(Block::div(attr, blocks));
            }
            _ => return None,
        }
        self.end()
    }

    fn definition(&mut self) -> Option<(Vec<Inline>, Vec<Vec<Block>>)> {
        self.open(b'[')?;
        let term = self.inlines()?;
        self.comma()?;
        let definitions = self.list(Self::blocks)?;
        self.close(b']')?;
        Some((term, definitions))
    }

    fn list_attributes(&mut self) -> Option<ListAttributes> {
        self.open(b'[')?;
        let start = self.int()?;
        self.comma()?;
        let style = match &*self.bare()? {
            "DefaultStyle" => ListNumberStyle::DefaultStyle,
            "Example" => ListNumberStyle::Example,
            "Decimal" => ListNumberStyle::Decimal,
            "LowerRoman" => ListNumberStyle::LowerRoman,
            "UpperRoman" => ListNumberStyle::UpperRoman,
            "LowerAlpha" => ListNumberStyle::LowerAlpha,
            "UpperAlpha" => ListNumberStyle::UpperAlpha,
            _ => return None,
        };
        self.comma()?;
        let delim = match &*self.bare()? {
            "DefaultDelim" => ListNumberDelim::DefaultDelim,
            "Period" => ListNumberDelim::Period,
            "OneParen" => ListNumberDelim::OneParen,
            "TwoParens" => ListNumberDelim::TwoParens,
            _ => return None,
        };
        self.close(b']')?;
        Some(ListAttributes {
            start,
            style,
            delim,
        })
    }

    fn caption(&mut self) -> Option<Caption> {
        self.open(b'[')?;
        self.skip_space();
        let short = if self.peek() == Some(b'n') {
            self.word(b"null")?;
            None
        } else {
            Some(self.inlines()?)
        };
        self.comma()?;
        let long = self.blocks()?;
        self.close(b']')?;
        Some(Caption { short, long })
    }

    fn alignment(&mut self) -> Option<Alignment> {
        if self.depth < self.limit
            && let Some(tail) = self.bytes.get(self.pos..)
        {
            if starts_with_16(tail, br#"{"t":"AlignDefau"#) && tail.get(16..20) == Some(b"lt\"}") {
                self.pos += 20;
                return Some(Alignment::AlignDefault);
            }
            if starts_with_17(tail, br#"{"t":"AlignLeft"}"#) {
                self.pos += 17;
                return Some(Alignment::AlignLeft);
            }
            if starts_with_18(tail, br#"{"t":"AlignRight"}"#) {
                self.pos += 18;
                return Some(Alignment::AlignRight);
            }
            if starts_with_16(tail, br#"{"t":"AlignCente"#) && tail.get(16..19) == Some(b"r\"}") {
                self.pos += 19;
                return Some(Alignment::AlignCenter);
            }
        }
        Some(match &*self.bare()? {
            "AlignLeft" => Alignment::AlignLeft,
            "AlignRight" => Alignment::AlignRight,
            "AlignCenter" => Alignment::AlignCenter,
            "AlignDefault" => Alignment::AlignDefault,
            _ => return None,
        })
    }

    fn col_spec(&mut self) -> Option<ColSpec> {
        self.open(b'[')?;
        let align = self.alignment()?;
        self.comma()?;
        let width = if self.depth < self.limit
            && let Some(tail) = self.bytes.get(self.pos..)
            && starts_with_16(tail, br#"{"t":"ColWidthDe"#)
            && tail.get(16..23) == Some(b"fault\"}")
        {
            self.pos += 23;
            ColWidth::ColWidthDefault
        } else {
            match self.tag()? {
                (name, false) if name == "ColWidthDefault" => ColWidth::ColWidthDefault,
                (name, true) if name == "ColWidth" => {
                    let width = self.double()?;
                    self.end()?;
                    ColWidth::ColWidth(width)
                }
                _ => return None,
            }
        };
        self.close(b']')?;
        Some(ColSpec { align, width })
    }

    /// Reads the content of the constructor `Table` into a box, as the typed decoder does.
    fn table(&mut self) -> Option<Box<Table>> {
        self.open(b'[')?;
        let mut table = Box::<Table>::default();
        table.attr = self.attr()?;
        self.comma()?;
        table.caption = self.caption()?;
        self.comma()?;
        table.col_specs = self.list(Self::col_spec)?;
        self.comma()?;
        let (attr, rows) = self.attr_rows()?;
        table.head = TableHead { attr, rows };
        self.comma()?;
        table.bodies = self.list(Self::table_body)?;
        self.comma()?;
        let (attr, rows) = self.attr_rows()?;
        table.foot = TableFoot { attr, rows };
        self.close(b']')?;
        Some(table)
    }

    /// Reads a table head or a table foot: an attribute and rows.
    fn attr_rows(&mut self) -> Option<(Attr, Vec<Row>)> {
        self.open(b'[')?;
        let attr = self.attr()?;
        self.comma()?;
        let rows = self.list(Self::row)?;
        self.close(b']')?;
        Some((attr, rows))
    }

    fn table_body(&mut self) -> Option<TableBody> {
        self.open(b'[')?;
        let attr = self.attr()?;
        self.comma()?;
        let row_head_columns = self.int()?;
        self.comma()?;
        let head = self.list(Self::row)?;
        self.comma()?;
        let body = self.list(Self::row)?;
        self.close(b']')?;
        Some(TableBody {
            attr,
            row_head_columns,
            head,
            body,
        })
    }

    fn row(&mut self) -> Option<Row> {
        if self.depth + 3 <= self.limit
            && self
                .bytes
                .get(self.pos..)
                .is_some_and(|tail| starts_with_13(tail, ROW_FAST_OPEN))
        {
            self.pos += 13;
            self.depth += 2;
            let cells = if self.bytes.get(self.pos) == Some(&b']') {
                self.pos += 1;
                self.depth -= 1;
                Vec::new()
            } else {
                let mut cells = Vec::with_capacity(4);
                loop {
                    cells.push(self.cell()?);
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            self.depth -= 1;
                            break;
                        }
                        _ => {
                            if !self.more(b']')? {
                                break;
                            }
                        }
                    }
                }
                cells
            };
            self.close(b']')?;
            return Some(Row {
                attr: Attr::default(),
                cells,
            });
        }
        self.open(b'[')?;
        let attr = self.attr()?;
        self.comma()?;
        let cells = self.list(Self::cell)?;
        self.close(b']')?;
        Some(Row { attr, cells })
    }

    fn cell(&mut self) -> Option<Cell> {
        if self.depth + 3 <= self.limit
            && let Some(tail) = self.bytes.get(self.pos..)
            && starts_with_16(tail, CELL_FAST_P1)
            && starts_with_16(&tail[16..], CELL_FAST_P2)
            && starts_with_6(&tail[31..], CELL_FAST_P3)
        {
            self.pos += 37;
            self.depth += 1;
            if self.depth + 2 <= self.limit
                && let Some(btail) = self.bytes.get(self.pos..)
                && starts_with_18(btail, CELL_PLAIN_OPEN)
            {
                self.pos += 18;
                self.depth += 2;
                let inlines = self.inlines()?;
                if self.bytes.get(self.pos..self.pos + 3) == Some(b"}]]") {
                    self.pos += 3;
                    self.depth -= 3;
                    return Some(Cell {
                        attr: Attr::default(),
                        align: Alignment::AlignDefault,
                        row_span: 1,
                        col_span: 1,
                        content: vec![Block::Plain(inlines)],
                    });
                }
                self.end()?;
                let mut content = vec![Block::Plain(inlines)];
                while self.more(b']')? {
                    self.block(&mut content)?;
                }
                self.close(b']')?;
                return Some(Cell {
                    attr: Attr::default(),
                    align: Alignment::AlignDefault,
                    row_span: 1,
                    col_span: 1,
                    content,
                });
            }
            let content = self.blocks()?;
            self.close(b']')?;
            return Some(Cell {
                attr: Attr::default(),
                align: Alignment::AlignDefault,
                row_span: 1,
                col_span: 1,
                content,
            });
        }
        self.open(b'[')?;
        let attr = self.attr()?;
        self.comma()?;
        let align = self.alignment()?;
        self.comma()?;
        let row_span = self.int()?;
        self.comma()?;
        let col_span = self.int()?;
        self.comma()?;
        let content = self.blocks()?;
        self.close(b']')?;
        Some(Cell {
            attr,
            align,
            row_span,
            col_span,
            content,
        })
    }

    fn meta_value(&mut self) -> Option<MetaValue> {
        let (name, true) = self.tag()? else {
            return None;
        };
        let value = match &*name {
            "MetaMap" => MetaValue::MetaMap(self.meta_map()?),
            "MetaList" => MetaValue::MetaList(self.list(Self::meta_value)?),
            "MetaBool" => MetaValue::MetaBool(self.bool()?),
            "MetaString" => MetaValue::MetaString(self.text()?),
            "MetaInlines" => MetaValue::MetaInlines(self.inlines()?),
            "MetaBlocks" => MetaValue::MetaBlocks(self.blocks()?),
            _ => return None,
        };
        self.end()?;
        Some(value)
    }

    /// Reads a map of metadata. Two equal keys go to the tape path, where the first one wins.
    fn meta_map(&mut self) -> Option<BTreeMap<Text, MetaValue>> {
        let mut map = BTreeMap::new();
        self.meta_entries(&mut |key, value| map.insert(key, value).is_none())?;
        Some(map)
    }

    pub(super) fn ordered_meta_map(&mut self) -> Option<OrderedMap<MetaValue>> {
        let mut map = OrderedMap::new();
        self.meta_entries(&mut |key, value| {
            map.insert(key, value);
            true
        })?;
        Some(map)
    }

    /// Reads the entries of a map of metadata, and stops when `add` returns `false`.
    fn meta_entries(&mut self, add: &mut dyn FnMut(Text, MetaValue) -> bool) -> Option<()> {
        self.open(b'{')?;
        self.skip_space();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Some(());
        }
        loop {
            let key = self.text()?;
            self.byte(b':')?;
            let value = self.meta_value()?;
            if !add(key, value) {
                return None;
            }
            if !self.more(b'}')? {
                return Some(());
            }
        }
    }

    /// Reads the document object: each of the three keys one time, in any order.
    pub(super) fn pandoc(&mut self) -> Option<Pandoc> {
        self.open(b'{')?;
        let (mut version, mut meta, mut blocks) = (false, None, None);
        loop {
            let key = self.string()?;
            self.byte(b':')?;
            match &*key {
                "pandoc-api-version" if !version => {
                    let numbers = self.list(Self::int)?;
                    if numbers.get(..2)? != &API_VERSION[..2] {
                        return None;
                    }
                    version = true;
                }
                "meta" if meta.is_none() => meta = Some(Meta(self.meta_map()?)),
                "blocks" if blocks.is_none() => blocks = Some(self.blocks()?),
                _ => return None,
            }
            if !self.more(b'}')? {
                break;
            }
        }
        if !version {
            return None;
        }
        Some(Pandoc {
            meta: meta?,
            blocks: blocks?,
        })
    }
}
