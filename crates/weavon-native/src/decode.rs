use weavon_ast::{
    Attr, Block, Caption, Cell, Citation, ColSpec, ColWidth, Format, Inline, ListAttributes, Meta,
    MetaValue, OrderedMap, Pandoc, Row, Table, TableBody, TableFoot, TableHead, Target, Text,
};

use crate::parse::{Lexer, ParseError, Parsed, Token};
use crate::value::{align_from, delim_from, math_from, mode_from, quote_from, style_from};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Expr,
    Arg,
}

pub(crate) struct Decoder<'a> {
    lexer: Lexer<'a>,
    token: Option<Token>,
    levels_left: usize,
    depth: usize,
    max_depth: usize,
}

pub(crate) fn read_part<'a, T>(
    text: &'a str,
    levels: usize,
    max_depth: usize,
    read: fn(&mut Decoder<'a>) -> Parsed<T>,
) -> Option<T> {
    let mut decoder = Decoder::new(text, levels, max_depth).ok()?;
    let part = read(&mut decoder).ok()?;
    decoder.token.is_none().then_some(part)
}

pub(crate) fn read_document(text: &str, levels: usize, max_depth: usize) -> Option<Pandoc> {
    let mut decoder = Decoder::new(text, levels, max_depth).ok()?;
    let parens = decoder.peel_parens().ok()?;
    let doc = match &decoder.token {
        Some(Token::Ident(name)) if name == "Pandoc" => {
            decoder.next().ok()?;
            let meta = decoder.meta().ok()?;
            let blocks = decoder.blocks().ok()?;
            Pandoc { meta, blocks }
        }
        Some(Token::Ident(name)) if is_block_con(name) => {
            let block = decoder.block_after_parens(0, Ctx::Expr).ok()?;
            Pandoc {
                meta: Meta::default(),
                blocks: vec![block],
            }
        }
        Some(Token::Ident(_)) => {
            decoder.levels_left = levels.saturating_sub(1);
            let inline = decoder.inline_after_parens(0, Ctx::Expr).ok()?;
            Pandoc {
                meta: Meta::default(),
                blocks: vec![Block::Plain(vec![inline])],
            }
        }
        Some(Token::OpenBracket) => {
            decoder.enter_depth().ok()?;
            decoder.next().ok()?;
            let blocks = if decoder.accept(&Token::CloseBracket).ok()? {
                decoder.depth -= 1;
                Vec::new()
            } else if decoder.peek_list_is_blocks() {
                decoder.list_tail(Decoder::block).ok()?
            } else {
                decoder.levels_left = levels.saturating_sub(1);
                vec![Block::Plain(decoder.list_tail(Decoder::inline).ok()?)]
            };
            Pandoc {
                meta: Meta::default(),
                blocks,
            }
        }
        _ => return None,
    };
    decoder.close_parens(parens).ok()?;
    decoder.token.is_none().then_some(doc)
}

fn is_block_con(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "Plain"
            | "Para"
            | "LineBlock"
            | "CodeBlock"
            | "RawBlock"
            | "BlockQuote"
            | "OrderedList"
            | "BulletList"
            | "DefinitionList"
            | "Header"
            | "HorizontalRule"
            | "Table"
            | "Figure"
            | "Div"
    )
}

impl<'a> Decoder<'a> {
    fn new(text: &'a str, levels_left: usize, max_depth: usize) -> Parsed<Self> {
        let mut lexer = Lexer::new(text);
        let token = lexer.token()?;
        Ok(Self {
            lexer,
            token,
            levels_left,
            depth: 0,
            max_depth,
        })
    }

    fn peek_list_is_blocks(&self) -> bool {
        let mut cur = self.token.clone();
        let mut lexer = self.lexer;
        let mut left = self.max_depth.saturating_sub(self.depth);
        while matches!(cur, Some(Token::Open)) && left > 0 {
            left -= 1;
            cur = match lexer.token() {
                Ok(tok) => tok,
                Err(_) => return false,
            };
        }
        matches!(cur, Some(Token::Ident(ref name)) if is_block_con(name))
    }

    fn next(&mut self) -> Parsed<Token> {
        let next = self.lexer.token()?;
        std::mem::replace(&mut self.token, next).ok_or(ParseError)
    }

    fn accept(&mut self, expected: &Token) -> Parsed<bool> {
        let found = self.token.as_ref() == Some(expected);
        if found {
            self.next()?;
        }
        Ok(found)
    }

    fn expect(&mut self, expected: &Token) -> Parsed<()> {
        if self.accept(expected)? {
            Ok(())
        } else {
            Err(ParseError)
        }
    }

    fn ident(&mut self) -> Parsed<Text> {
        match self.next()? {
            Token::Ident(name) => Ok(name),
            _ => Err(ParseError),
        }
    }

    fn expect_ident(&mut self, expected: &str) -> Parsed<()> {
        let name = self.ident()?;
        if name == expected {
            Ok(())
        } else {
            Err(ParseError)
        }
    }

    fn enter_depth(&mut self) -> Parsed<()> {
        self.depth += 1;
        if self.depth > self.max_depth {
            Err(ParseError)
        } else {
            Ok(())
        }
    }

    fn peel_parens(&mut self) -> Parsed<usize> {
        let mut count = 0;
        while self.token == Some(Token::Open) {
            self.enter_depth()?;
            self.next()?;
            count += 1;
        }
        Ok(count)
    }

    fn close_parens(&mut self, count: usize) -> Parsed<()> {
        for _ in 0..count {
            self.expect(&Token::Close)?;
            self.depth -= 1;
        }
        Ok(())
    }

    fn tuple_open(&mut self) -> Parsed<usize> {
        let opens = self.peel_parens()?;
        if opens == 0 {
            return Err(ParseError);
        }
        Ok(opens)
    }

    fn tuple_after_first(&mut self, opens: usize) -> Parsed<usize> {
        let mut closed = 0;
        while closed < opens && self.token == Some(Token::Close) {
            self.next()?;
            self.depth -= 1;
            closed += 1;
        }
        let outer = opens - closed;
        if outer == 0 {
            return Err(ParseError);
        }
        self.expect(&Token::Comma)?;
        Ok(outer)
    }

    fn open_con(&mut self, expected: &str, ctx: Ctx) -> Parsed<usize> {
        let parens = self.peel_parens()?;
        if ctx == Ctx::Arg && parens == 0 {
            return Err(ParseError);
        }
        self.expect_ident(expected)?;
        Ok(parens)
    }

    fn open_record(&mut self, expected: &str) -> Parsed<usize> {
        let parens = self.peel_parens()?;
        self.expect_ident(expected)?;
        self.enter_depth()?;
        self.expect(&Token::OpenBrace)?;
        Ok(parens)
    }

    fn close_record(&mut self, parens: usize) -> Parsed<()> {
        self.expect(&Token::CloseBrace)?;
        self.depth -= 1;
        self.close_parens(parens)
    }

    fn field(&mut self, expected: &str, comma: bool) -> Parsed<()> {
        if comma {
            self.expect(&Token::Comma)?;
        }
        self.expect_ident(expected)?;
        self.expect(&Token::Equals)
    }

    #[inline(never)]
    fn list_begin(&mut self, raw: bool) -> Parsed<Option<usize>> {
        let parens = if raw { 0 } else { self.peel_parens()? };
        self.enter_depth()?;
        self.expect(&Token::OpenBracket)?;
        if self.accept(&Token::CloseBracket)? {
            self.depth -= 1;
            self.close_parens(parens)?;
            return Ok(None);
        }
        Ok(Some(parens))
    }

    #[inline(never)]
    fn list_more(&mut self, parens: usize) -> Parsed<bool> {
        if self.accept(&Token::Comma)? {
            return Ok(true);
        }
        self.expect(&Token::CloseBracket)?;
        self.depth -= 1;
        self.close_parens(parens)?;
        Ok(false)
    }

    fn list<T>(&mut self, elem: fn(&mut Self) -> Parsed<T>) -> Parsed<Vec<T>> {
        self.list_mode(elem, false)
    }

    fn list_raw<T>(&mut self, elem: fn(&mut Self) -> Parsed<T>) -> Parsed<Vec<T>> {
        self.list_mode(elem, true)
    }

    fn list_mode<T>(&mut self, elem: fn(&mut Self) -> Parsed<T>, raw: bool) -> Parsed<Vec<T>> {
        let Some(parens) = self.list_begin(raw)? else {
            return Ok(Vec::new());
        };
        let mut items = Vec::new();
        loop {
            items.push(elem(self)?);
            if !self.list_more(parens)? {
                return Ok(items);
            }
        }
    }

    fn list_tail<T>(&mut self, elem: fn(&mut Self) -> Parsed<T>) -> Parsed<Vec<T>> {
        let mut items = Vec::new();
        loop {
            items.push(elem(self)?);
            if !self.list_more(0)? {
                return Ok(items);
            }
        }
    }

    fn text(&mut self) -> Parsed<Text> {
        let parens = self.peel_parens()?;
        let text = self.text_raw()?;
        self.close_parens(parens)?;
        Ok(text)
    }

    fn text_raw(&mut self) -> Parsed<Text> {
        match self.next()? {
            Token::Str(text) => Ok(text),
            Token::OpenBracket => {
                self.enter_depth()?;
                let mut out = Text::default();
                if !self.accept(&Token::CloseBracket)? {
                    loop {
                        let p = self.peel_parens()?;
                        let Token::Char(c) = self.next()? else {
                            return Err(ParseError);
                        };
                        self.close_parens(p)?;
                        out.push(c);
                        if !self.accept(&Token::Comma)? {
                            break;
                        }
                    }
                    self.expect(&Token::CloseBracket)?;
                }
                self.depth -= 1;
                Ok(out)
            }
            _ => Err(ParseError),
        }
    }

    fn text_pair(&mut self) -> Parsed<(Text, Text)> {
        let opens = self.tuple_open()?;
        let a = self.text_raw()?;
        let outer = self.tuple_after_first(opens)?;
        let b = self.text()?;
        self.close_parens(outer)?;
        Ok((a, b))
    }

    fn int(&mut self) -> Parsed<i64> {
        let parens = self.peel_parens()?;
        let value = self.int_raw()?;
        self.close_parens(parens)?;
        Ok(value)
    }

    fn int_raw(&mut self) -> Parsed<i64> {
        let negative = self.accept(&Token::Minus)?;
        let Token::Num(digits) = self.next()? else {
            return Err(ParseError);
        };
        parse_int(negative, &digits).ok_or(ParseError)
    }

    fn double(&mut self) -> Parsed<f64> {
        let parens = self.peel_parens()?;
        let negative = self.accept(&Token::Minus)?;
        let magnitude = match self.next()? {
            Token::Num(digits) => digits,
            Token::Ident(name) => name,
            _ => return Err(ParseError),
        };
        let value = parse_double(negative, &magnitude).ok_or(ParseError)?;
        self.close_parens(parens)?;
        Ok(value)
    }

    fn ident_in_parens(&mut self) -> Parsed<Text> {
        let parens = self.peel_parens()?;
        let name = self.ident()?;
        self.close_parens(parens)?;
        Ok(name)
    }

    fn variant<T>(&mut self, from: fn(&str) -> Option<T>) -> Parsed<T> {
        from(&self.ident_in_parens()?).ok_or(ParseError)
    }

    fn variant_raw<T>(&mut self, from: fn(&str) -> Option<T>) -> Parsed<T> {
        from(&self.ident()?).ok_or(ParseError)
    }

    fn con_int(&mut self, expected: &str) -> Parsed<i64> {
        let p = self.open_con(expected, Ctx::Arg)?;
        let n = self.int()?;
        self.close_parens(p)?;
        Ok(n)
    }

    fn table_section(&mut self, expected: &str) -> Parsed<(Attr, Vec<Row>)> {
        let p = self.open_con(expected, Ctx::Arg)?;
        let attr = self.attr()?;
        let rows = self.rows()?;
        self.close_parens(p)?;
        Ok((attr, rows))
    }

    fn attr(&mut self) -> Parsed<Attr> {
        let opens = self.tuple_open()?;
        let id = self.text_raw()?;
        let outer = self.tuple_after_first(opens)?;
        let classes = self.list(Self::text)?;
        self.expect(&Token::Comma)?;
        let attributes = self.list(Self::text_pair)?;
        self.close_parens(outer)?;
        Ok(Attr {
            id,
            classes,
            attributes,
        })
    }

    fn target(&mut self) -> Parsed<Target> {
        let (url, title) = self.text_pair()?;
        Ok(Target { url, title })
    }

    fn format(&mut self) -> Parsed<Format> {
        let parens = self.open_con("Format", Ctx::Arg)?;
        let name = self.text()?;
        self.close_parens(parens)?;
        Ok(Format(name))
    }

    fn meta(&mut self) -> Parsed<Meta> {
        let parens = self.open_record("Meta")?;
        self.field("unMeta", false)?;
        let map = self.meta_map(Ctx::Expr)?;
        self.close_record(parens)?;
        Ok(Meta(map))
    }

    fn meta_map(&mut self, ctx: Ctx) -> Parsed<OrderedMap<MetaValue>> {
        let parens = self.open_con("fromList", ctx)?;
        let pairs = self.list(Self::meta_entry)?;
        self.close_parens(parens)?;
        let mut map = OrderedMap::new();
        for (key, value) in pairs {
            map.insert(key, value);
        }
        Ok(map)
    }

    fn meta_entry(&mut self) -> Parsed<(Text, MetaValue)> {
        let opens = self.tuple_open()?;
        let key = self.text_raw()?;
        let outer = self.tuple_after_first(opens)?;
        let value = self.meta_value()?;
        self.close_parens(outer)?;
        Ok((key, value))
    }

    fn meta_value(&mut self) -> Parsed<MetaValue> {
        if self.levels_left == 0 {
            return Err(ParseError);
        }
        self.levels_left -= 1;
        let parens = self.peel_parens()?;
        let name = self.ident()?;
        let value = weavon_ast::match_name! { name.as_str(),
            "MetaMap" => MetaValue::MetaMap(self.meta_map(Ctx::Arg)?),
            "MetaList" => MetaValue::MetaList(self.list(Self::meta_value)?),
            "MetaBool" => MetaValue::MetaBool(self.variant(bool_from)?),
            "MetaString" => MetaValue::MetaString(self.text()?),
            "MetaInlines" => MetaValue::MetaInlines(self.inlines()?),
            "MetaBlocks" => MetaValue::MetaBlocks(self.blocks()?),
            _ => return Err(ParseError),
        };
        self.close_parens(parens)?;
        self.levels_left += 1;
        Ok(value)
    }

    fn blocks(&mut self) -> Parsed<Vec<Block>> {
        self.list(Self::block)
    }

    fn block_lists(&mut self) -> Parsed<Vec<Vec<Block>>> {
        self.list(Self::blocks)
    }

    pub(crate) fn block(&mut self) -> Parsed<Block> {
        let parens = self.peel_parens()?;
        self.block_after_parens(parens, Ctx::Expr)
    }

    fn block_after_parens(&mut self, parens: usize, ctx: Ctx) -> Parsed<Block> {
        if self.levels_left == 0 {
            return Err(ParseError);
        }
        self.levels_left -= 1;
        let name = self.ident()?;
        if ctx == Ctx::Arg && parens == 0 && name != "HorizontalRule" {
            return Err(ParseError);
        }
        let block = weavon_ast::match_name! { name.as_str(),
            "Plain" | "Para" => {
                let items = self.inlines()?;
                if name == "Plain" { Block::Plain(items) } else { Block::Para(items) }
            },
            "LineBlock" => Block::LineBlock(self.list(Self::inlines)?),
            "CodeBlock" => Block::code_block(self.attr()?, self.text()?),
            "RawBlock" => Block::raw_block(self.format()?, self.text()?),
            "BlockQuote" => Block::BlockQuote(self.blocks()?),
            "OrderedList" => Block::ordered_list(self.list_attributes()?, self.block_lists()?),
            "BulletList" => Block::BulletList(self.block_lists()?),
            "DefinitionList" => Block::DefinitionList(self.list(Self::definition_item)?),
            "Header" => Block::header(self.int()?, self.attr()?, self.inlines()?),
            "HorizontalRule" => Block::HorizontalRule,
            "Table" => Block::Table(Box::new(self.table()?)),
            "Figure" => Block::figure(self.attr()?, self.caption()?, self.blocks()?),
            "Div" => Block::div(self.attr()?, self.blocks()?),
            _ => return Err(ParseError),
        };
        self.close_parens(parens)?;
        self.levels_left += 1;
        Ok(block)
    }

    fn list_attributes(&mut self) -> Parsed<ListAttributes> {
        let opens = self.tuple_open()?;
        let start = self.int_raw()?;
        let outer = self.tuple_after_first(opens)?;
        let style = self.variant(style_from)?;
        self.expect(&Token::Comma)?;
        let delim = self.variant(delim_from)?;
        self.close_parens(outer)?;
        Ok(ListAttributes {
            start,
            style,
            delim,
        })
    }

    fn definition_item(&mut self) -> Parsed<(Vec<Inline>, Vec<Vec<Block>>)> {
        let opens = self.tuple_open()?;
        let term = self.list_raw(Self::inline)?;
        let outer = self.tuple_after_first(opens)?;
        let defs = self.block_lists()?;
        self.close_parens(outer)?;
        Ok((term, defs))
    }

    fn table(&mut self) -> Parsed<Table> {
        let attr = self.attr()?;
        let caption = self.caption()?;
        let col_specs = self.list(Self::col_spec)?;
        let (h_attr, h_rows) = self.table_section("TableHead")?;
        let bodies = self.list(Self::table_body)?;
        let (f_attr, f_rows) = self.table_section("TableFoot")?;
        Ok(Table {
            attr,
            caption,
            col_specs,
            head: TableHead {
                attr: h_attr,
                rows: h_rows,
            },
            bodies,
            foot: TableFoot {
                attr: f_attr,
                rows: f_rows,
            },
        })
    }

    fn caption(&mut self) -> Parsed<Caption> {
        let parens = self.open_con("Caption", Ctx::Arg)?;
        let short_parens = self.peel_parens()?;
        let short = match self.ident()?.as_str() {
            "Just" if short_parens > 0 => Some(self.inlines()?),
            "Nothing" => None,
            _ => return Err(ParseError),
        };
        self.close_parens(short_parens)?;
        let long = self.blocks()?;
        self.close_parens(parens)?;
        Ok(Caption { short, long })
    }

    fn col_spec(&mut self) -> Parsed<ColSpec> {
        let opens = self.tuple_open()?;
        let align = self.variant_raw(align_from)?;
        let outer = self.tuple_after_first(opens)?;
        let wp = self.peel_parens()?;
        let width = match self.ident()?.as_str() {
            "ColWidth" => ColWidth::ColWidth(self.double()?),
            "ColWidthDefault" => ColWidth::ColWidthDefault,
            _ => return Err(ParseError),
        };
        self.close_parens(wp)?;
        self.close_parens(outer)?;
        Ok(ColSpec { align, width })
    }

    fn table_body(&mut self) -> Parsed<TableBody> {
        let parens = self.open_con("TableBody", Ctx::Expr)?;
        let attr = self.attr()?;
        let row_head_columns = self.con_int("RowHeadColumns")?;
        let head = self.rows()?;
        let body = self.rows()?;
        self.close_parens(parens)?;
        Ok(TableBody {
            attr,
            row_head_columns,
            head,
            body,
        })
    }

    fn rows(&mut self) -> Parsed<Vec<Row>> {
        self.list(Self::row)
    }

    fn row(&mut self) -> Parsed<Row> {
        let parens = self.open_con("Row", Ctx::Expr)?;
        let attr = self.attr()?;
        let cells = self.list(Self::cell)?;
        self.close_parens(parens)?;
        Ok(Row { attr, cells })
    }

    fn cell(&mut self) -> Parsed<Cell> {
        let parens = self.open_con("Cell", Ctx::Expr)?;
        let attr = self.attr()?;
        let align = self.variant(align_from)?;
        let row_span = self.con_int("RowSpan")?;
        let col_span = self.con_int("ColSpan")?;
        let content = self.blocks()?;
        self.close_parens(parens)?;
        Ok(Cell {
            attr,
            align,
            row_span,
            col_span,
            content,
        })
    }

    fn inlines(&mut self) -> Parsed<Vec<Inline>> {
        self.list(Self::inline)
    }

    pub(crate) fn inline(&mut self) -> Parsed<Inline> {
        let parens = self.peel_parens()?;
        self.inline_after_parens(parens, Ctx::Expr)
    }

    fn inline_after_parens(&mut self, parens: usize, ctx: Ctx) -> Parsed<Inline> {
        if self.levels_left == 0 {
            return Err(ParseError);
        }
        self.levels_left -= 1;
        let name = self.ident()?;
        if ctx == Ctx::Arg
            && parens == 0
            && !matches!(name.as_str(), "Space" | "SoftBreak" | "LineBreak")
        {
            return Err(ParseError);
        }
        let inline = weavon_ast::match_name! { name.as_str(),
            "Str" => Inline::Str(self.text()?),
            "Emph" | "Underline" | "Strong" | "Strikeout" | "Superscript" | "Subscript" | "SmallCaps" => {
                let items = self.inlines()?;
                match name.as_bytes()[0] {
                    b'E' => Inline::Emph(items),
                    b'U' => Inline::Underline(items),
                    b'S' if name == "Strong" => Inline::Strong(items),
                    b'S' if name == "Strikeout" => Inline::Strikeout(items),
                    b'S' if name == "Superscript" => Inline::Superscript(items),
                    b'S' if name == "Subscript" => Inline::Subscript(items),
                    _ => Inline::SmallCaps(items),
                }
            },
            "Quoted" => Inline::Quoted(self.variant(quote_from)?, self.inlines()?),
            "Cite" => Inline::cite(self.list(Self::citation)?, self.inlines()?),
            "Code" => Inline::code(self.attr()?, self.text()?),
            "Space" => Inline::Space,
            "SoftBreak" => Inline::SoftBreak,
            "LineBreak" => Inline::LineBreak,
            "Math" => Inline::Math(self.variant(math_from)?, self.text()?),
            "RawInline" => Inline::raw_inline(self.format()?, self.text()?),
            "Link" | "Image" => {
                let (attr, label, target) = (self.attr()?, self.inlines()?, self.target()?);
                if name == "Link" { Inline::link(attr, label, target) } else { Inline::image(attr, label, target) }
            },
            "Note" => Inline::Note(self.blocks()?),
            "Span" => Inline::span(self.attr()?, self.inlines()?),
            _ => return Err(ParseError),
        };
        self.close_parens(parens)?;
        self.levels_left += 1;
        Ok(inline)
    }

    fn citation(&mut self) -> Parsed<Citation> {
        let parens = self.open_record("Citation")?;
        self.field("citationId", false)?;
        let id = self.text()?;
        self.field("citationPrefix", true)?;
        let prefix = self.inlines()?;
        self.field("citationSuffix", true)?;
        let suffix = self.inlines()?;
        self.field("citationMode", true)?;
        let mode = self.variant(mode_from)?;
        self.field("citationNoteNum", true)?;
        let note_num = self.int()?;
        self.field("citationHash", true)?;
        let hash = self.int()?;
        self.close_record(parens)?;
        Ok(Citation {
            id,
            prefix,
            suffix,
            mode,
            note_num,
            hash,
        })
    }
}

fn bool_from(name: &str) -> Option<bool> {
    match name {
        "True" => Some(true),
        "False" => Some(false),
        _ => None,
    }
}

/// Reads an `Int` as `Read Int` does: an integer that is too large wraps.
fn parse_int(negative: bool, digits: &str) -> Option<i64> {
    let (radix, body) = match digits.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, &digits[2..]),
        [b'0', b'o' | b'O', ..] => (8, &digits[2..]),
        _ => (10, digits),
    };
    let mut result: i64 = 0;
    for c in body.chars() {
        let digit = c.to_digit(radix)?;
        result = result
            .wrapping_mul(i64::from(radix))
            .wrapping_add(i64::from(digit));
    }
    Some(if negative {
        result.wrapping_neg()
    } else {
        result
    })
}

/// Reads a `Double` as `Read Double` does.
fn parse_double(negative: bool, magnitude: &str) -> Option<f64> {
    let number = match magnitude {
        "Infinity" => f64::INFINITY,
        "NaN" => f64::NAN,
        _ if is_radix_literal(magnitude) => radix_double(magnitude)?,
        _ if magnitude.starts_with(|c: char| c.is_ascii_digit()) => magnitude.parse().ok()?,
        _ => return None,
    };
    Some(if negative { -number } else { number })
}

/// Converts a hexadecimal or octal literal to the nearest `Double`, as
/// `fromRational` does.
fn radix_double(literal: &str) -> Option<f64> {
    let (radix, body) = match literal.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16_u32, &literal[2..]),
        [b'0', b'o' | b'O', ..] => (8, &literal[2..]),
        _ => return None,
    };
    if body.is_empty() {
        return None;
    }
    let bits = radix.trailing_zeros();
    let mut top: u128 = 0;
    let mut dropped: i32 = 0;
    let mut sticky = false;
    for c in body.chars() {
        let digit = c.to_digit(radix)?;
        if dropped == 0 && top.leading_zeros() >= bits {
            top = (top << bits) | u128::from(digit);
        } else {
            dropped = dropped.saturating_add(bits as i32);
            sticky |= digit != 0;
        }
    }
    Some((top | u128::from(sticky)) as f64 * 2f64.powi(dropped))
}

fn is_radix_literal(digits: &str) -> bool {
    matches!(digits.as_bytes(), [b'0', b'x' | b'X' | b'o' | b'O', ..])
}
