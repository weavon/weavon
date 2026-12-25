use std::collections::BTreeMap;

use super::Decoder;
use crate::json::swar::{starts_with_5, starts_with_16, starts_with_17};
use crate::{
    API_VERSION, Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, ListAttributes,
    ListNumberDelim, ListNumberStyle, MetaValue, OrderedMap, Pandoc, Row, Table, TableBody, Text,
};

const PARA: &[u8; 16] = br#"{"t":"Para","c":"#;
const PLAIN: &[u8; 17] = br#"{"t":"Plain","c":"#;

impl<'a> Decoder<'a> {
    pub(super) fn blocks(&mut self, out: &mut Vec<Block>) -> Option<()> {
        if !self.start()? {
            return Some(());
        }
        let base = self.blocks.len();
        let fits = self.depth < self.limit;
        loop {
            let next = &self.bytes[self.pos..];
            let is_para = starts_with_16(next, PARA);
            if fits && (is_para || starts_with_17(next, PLAIN)) {
                self.pos += if is_para { PARA.len() } else { PLAIN.len() };
                self.depth += 1;
                let inlines = self.inline_list()?;
                self.end()?;
                let block = if is_para {
                    Block::Para(inlines)
                } else {
                    Block::Plain(inlines)
                };
                if self.blocks.len() == base && self.peek() == Some(b']') {
                    *out = vec![block];
                    return self.close(b']');
                }
                self.blocks.push(block);
            } else {
                self.block()?;
            }
            if !self.more(b']')? {
                break;
            }
        }
        *out = self.blocks.split_off(base);
        Some(())
    }

    /// Reads a block and puts it on the stack.
    #[inline(never)]
    fn block(&mut self) -> Option<()> {
        let name = self.tag()?;
        let content = self.has_content()?;
        let mut block = match name {
            "Plain" => Block::Plain(Vec::new()),
            "Para" => Block::Para(Vec::new()),
            "LineBlock" => Block::LineBlock(Vec::new()),
            "CodeBlock" => Block::CodeBlock(Box::default()),
            "RawBlock" => Block::RawBlock(Box::default()),
            "BlockQuote" => Block::BlockQuote(Vec::new()),
            "OrderedList" => Block::OrderedList(Box::default()),
            "BulletList" => Block::BulletList(Vec::new()),
            "DefinitionList" => Block::DefinitionList(Vec::new()),
            "Header" => Block::Header(Box::default()),
            "HorizontalRule" => Block::HorizontalRule,
            "Table" => Block::Table(Box::default()),
            "Figure" => Block::Figure(Box::default()),
            "Div" => Block::Div(Box::default()),
            _ => return None,
        };
        if content == matches!(block, Block::HorizontalRule) {
            return None;
        }
        match &mut block {
            Block::Plain(inlines) | Block::Para(inlines) => self.inlines(inlines)?,
            Block::LineBlock(lines) => self.list(lines, Self::inlines)?,
            Block::CodeBlock(code) => self.attr_text(code)?,
            Block::RawBlock(raw) => self.texts(&mut raw.0.0, &mut raw.1)?,
            Block::BlockQuote(blocks) => self.blocks(blocks)?,
            Block::OrderedList(list) => {
                self.open(b'[')?;
                self.list_attributes(&mut list.0)?;
                self.comma()?;
                self.list(&mut list.1, Self::blocks)?;
                self.close(b']')?;
            }
            Block::BulletList(items) => self.list(items, Self::blocks)?,
            Block::DefinitionList(items) => self.list(items, Self::definition)?,
            Block::Header(header) => {
                self.open(b'[')?;
                self.int(&mut header.0)?;
                self.comma()?;
                self.attr(&mut header.1)?;
                self.comma()?;
                self.inlines(&mut header.2)?;
                self.close(b']')?;
            }
            Block::HorizontalRule => {}
            Block::Table(table) => self.table(table)?,
            Block::Figure(figure) => {
                self.open_attr(&mut figure.0)?;
                self.caption(&mut figure.1)?;
                self.comma()?;
                self.blocks(&mut figure.2)?;
                self.close(b']')?;
            }
            Block::Div(div) => self.attr_blocks(div)?,
        }
        if content {
            self.end()?;
        }
        self.blocks.push(block);
        Some(())
    }

    fn definition(
        &mut self,
        (term, definitions): &mut (Vec<Inline>, Vec<Vec<Block>>),
    ) -> Option<()> {
        self.open(b'[')?;
        self.inlines(term)?;
        self.comma()?;
        self.list(definitions, Self::blocks)?;
        self.close(b']')
    }

    fn list_attributes(&mut self, out: &mut ListAttributes) -> Option<()> {
        self.open(b'[')?;
        self.int(&mut out.start)?;
        self.comma()?;
        out.style = match self.bare()? {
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
        out.delim = match self.bare()? {
            "DefaultDelim" => ListNumberDelim::DefaultDelim,
            "Period" => ListNumberDelim::Period,
            "OneParen" => ListNumberDelim::OneParen,
            "TwoParens" => ListNumberDelim::TwoParens,
            _ => return None,
        };
        self.close(b']')
    }

    fn caption(&mut self, out: &mut Caption) -> Option<()> {
        self.open(b'[')?;
        self.skip_space();
        if !self.eat(b"null") {
            self.inlines(out.short.insert(Vec::new()))?;
        }
        self.comma()?;
        self.blocks(&mut out.long)?;
        self.close(b']')
    }

    fn alignment(&mut self, out: &mut Alignment) -> Option<()> {
        *out = match self.bare()? {
            "AlignLeft" => Alignment::AlignLeft,
            "AlignRight" => Alignment::AlignRight,
            "AlignCenter" => Alignment::AlignCenter,
            "AlignDefault" => Alignment::AlignDefault,
            _ => return None,
        };
        Some(())
    }

    fn col_spec(&mut self, out: &mut ColSpec) -> Option<()> {
        self.open(b'[')?;
        self.alignment(&mut out.align)?;
        self.comma()?;
        match (self.tag()?, self.has_content()?) {
            ("ColWidthDefault", false) => {}
            ("ColWidth", true) => {
                out.width = ColWidth::ColWidth(self.double()?);
                self.end()?;
            }
            _ => return None,
        }
        self.close(b']')
    }

    fn table(&mut self, table: &mut Table) -> Option<()> {
        self.open_attr(&mut table.attr)?;
        self.caption(&mut table.caption)?;
        self.comma()?;
        self.list(&mut table.col_specs, Self::col_spec)?;
        self.comma()?;
        self.attr_rows(&mut table.head.attr, &mut table.head.rows)?;
        self.comma()?;
        self.list(&mut table.bodies, Self::table_body)?;
        self.comma()?;
        self.attr_rows(&mut table.foot.attr, &mut table.foot.rows)?;
        self.close(b']')
    }

    /// Reads a table head or a table foot: an attribute and rows.
    fn attr_rows(&mut self, attr: &mut Attr, rows: &mut Vec<Row>) -> Option<()> {
        self.open_attr(attr)?;
        self.list(rows, Self::row)?;
        self.close(b']')
    }

    fn table_body(&mut self, out: &mut TableBody) -> Option<()> {
        self.open_attr(&mut out.attr)?;
        self.int(&mut out.row_head_columns)?;
        self.comma()?;
        self.list(&mut out.head, Self::row)?;
        self.comma()?;
        self.list(&mut out.body, Self::row)?;
        self.close(b']')
    }

    fn row(&mut self, out: &mut Row) -> Option<()> {
        self.open_attr(&mut out.attr)?;
        self.list(&mut out.cells, Self::cell)?;
        self.close(b']')
    }

    fn cell(&mut self, out: &mut Cell) -> Option<()> {
        let next = &self.bytes[self.pos..];
        if self.depth + 3 <= self.limit
            && starts_with_16(next, br#"[["",[],[]],{"t""#)
            && starts_with_16(&next[16..], br#":"AlignDefault"}"#)
            && starts_with_5(&next[32..], b",1,1,")
        {
            self.pos += 37;
            self.depth += 1;
        } else {
            self.open_attr(&mut out.attr)?;
            self.alignment(&mut out.align)?;
            self.comma()?;
            self.int(&mut out.row_span)?;
            self.comma()?;
            self.int(&mut out.col_span)?;
            self.comma()?;
        }
        self.blocks(&mut out.content)?;
        self.close(b']')
    }

    fn meta_value(&mut self, out: &mut MetaValue) -> Option<()> {
        let (name, true) = (self.tag()?, self.has_content()?) else {
            return None;
        };
        *out = match name {
            "MetaMap" => MetaValue::MetaMap(BTreeMap::new()),
            "MetaList" => MetaValue::MetaList(Vec::new()),
            "MetaBool" => MetaValue::MetaBool(false),
            "MetaString" => MetaValue::MetaString(Text::default()),
            "MetaInlines" => MetaValue::MetaInlines(Vec::new()),
            "MetaBlocks" => MetaValue::MetaBlocks(Vec::new()),
            _ => return None,
        };
        match out {
            MetaValue::MetaMap(map) => self.meta_map(map)?,
            MetaValue::MetaList(values) => self.items(&mut |decoder| {
                values.push(MetaValue::MetaBool(false));
                decoder.meta_value(values.last_mut()?)
            })?,
            MetaValue::MetaBool(value) => *value = self.bool()?,
            MetaValue::MetaString(text) => self.text(text)?,
            MetaValue::MetaInlines(inlines) => self.inlines(inlines)?,
            MetaValue::MetaBlocks(blocks) => self.blocks(blocks)?,
        }
        self.end()
    }

    /// Reads a map of metadata. Two equal keys go to the tape path, where the first one wins.
    fn meta_map(&mut self, out: &mut BTreeMap<Text, MetaValue>) -> Option<()> {
        self.meta_entries(&mut |key, value| out.insert(key, value).is_none())
    }

    pub(super) fn ordered_meta_map(&mut self, out: &mut OrderedMap<MetaValue>) -> Option<()> {
        self.meta_entries(&mut |key, value| {
            out.insert(key, value);
            true
        })
    }

    /// Reads the entries of a map of metadata, and stops when `add` returns `false`.
    fn meta_entries(&mut self, add: &mut dyn FnMut(Text, MetaValue) -> bool) -> Option<()> {
        self.open(b'{')?;
        self.skip_space();
        if self.peek() == Some(b'}') {
            return self.end();
        }
        loop {
            let (mut key, mut value) = (Text::default(), MetaValue::MetaBool(false));
            self.text(&mut key)?;
            self.byte(b':')?;
            self.meta_value(&mut value)?;
            if !add(key, value) {
                return None;
            }
            if !self.more(b'}')? {
                return Some(());
            }
        }
    }

    /// Reads the document object: each of the three keys one time, in any order.
    pub(super) fn pandoc(&mut self, out: &mut Pandoc) -> Option<()> {
        let mut keys = 0;
        self.open(b'{')?;
        loop {
            let key = match self.key()? {
                "pandoc-api-version" => {
                    let mut numbers = Vec::new();
                    self.list(&mut numbers, Self::int)?;
                    if numbers.get(..2)? != &API_VERSION[..2] {
                        return None;
                    }
                    1
                }
                "meta" => {
                    self.meta_map(&mut out.meta.0)?;
                    2
                }
                "blocks" => {
                    self.blocks(&mut out.blocks)?;
                    4
                }
                _ => return None,
            };
            if keys & key != 0 {
                return None;
            }
            keys |= key;
            if !self.more(b'}')? {
                return (keys == 7).then_some(());
            }
        }
    }
}
