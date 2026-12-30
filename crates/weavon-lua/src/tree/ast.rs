//! The conversions between nodes and the types of `weavon_ast`.

use mlua::Lua;
use weavon_ast::{
    Attr, Block, Caption, Cell, Citation, ColSpec, Format, Inline, ListAttributes, Meta, MetaValue,
    OrderedMap, Pandoc, Row, Table, TableBody, TableFoot, TableHead, Target, Text,
};

use super::{Constructor, Definition, Field, Kind, Map, Node};
use crate::peek::Peek;

fn text(text: &Text) -> Field {
    Field::Text(text.clone())
}

/// Converts each item of a list and stops at the first error.
fn each<T, U>(items: &[T], mut convert: impl FnMut(&T) -> Peek<U>) -> Peek<Vec<U>> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(convert(item)?);
    }
    Ok(out)
}

pub(crate) fn attr_from_ast(lua: &Lua, attr: &Attr) -> Peek<Field> {
    if attr.id.is_empty() && attr.classes.is_empty() && attr.attributes.is_empty() {
        return Ok(Field::Attr(None));
    }
    let fields = [
        text(&attr.id),
        Field::Texts(attr.classes.clone()),
        Field::Pairs(attr.attributes.clone()),
    ];
    Ok(Field::Attr(Some(Node::trusted(lua, Kind::Attr, fields)?)))
}

pub(crate) fn inlines_from_ast(lua: &Lua, items: &[Inline]) -> Peek<Vec<Node>> {
    crate::bridge::ensure_stack(0)?;
    each(items, |item| inline_from_ast(lua, item))
}

pub(crate) fn blocks_from_ast(lua: &Lua, items: &[Block]) -> Peek<Vec<Node>> {
    crate::bridge::ensure_stack(0)?;
    each(items, |item| block_from_ast(lua, item))
}

fn inlines(lua: &Lua, items: &[Inline]) -> Peek<Field> {
    inlines_from_ast(lua, items).map(Field::Inlines)
}

fn blocks(lua: &Lua, items: &[Block]) -> Peek<Field> {
    blocks_from_ast(lua, items).map(Field::Blocks)
}

pub(crate) fn inline_from_ast(lua: &Lua, inline: &Inline) -> Peek<Node> {
    let empty = |kind| Node::trusted(lua, kind, []);
    let content = |kind, items| Node::trusted(lua, kind, [inlines(lua, items)?]);
    let target = |kind, (attr, content, target): &(Attr, Vec<Inline>, Target)| {
        let fields = [
            inlines(lua, content)?,
            text(&target.url),
            text(&target.title),
            attr_from_ast(lua, attr)?,
        ];
        Node::trusted(lua, kind, fields)
    };
    let pair = |kind, first, second| Node::trusted(lua, kind, [first, second]);
    match inline {
        Inline::Str(string) => Node::trusted(lua, Kind::Str, [text(string)]),
        Inline::Emph(items) => content(Kind::Emph, items),
        Inline::Underline(items) => content(Kind::Underline, items),
        Inline::Strong(items) => content(Kind::Strong, items),
        Inline::Strikeout(items) => content(Kind::Strikeout, items),
        Inline::Superscript(items) => content(Kind::Superscript, items),
        Inline::Subscript(items) => content(Kind::Subscript, items),
        Inline::SmallCaps(items) => content(Kind::SmallCaps, items),
        Inline::Quoted(quote, items) => {
            let quote = Field::Constructor(Constructor::Quote(*quote));
            pair(Kind::Quoted, quote, inlines(lua, items)?)
        }
        Inline::Cite(cite) => {
            let citations = each(&cite.0, |citation| citation_from_ast(lua, citation))?;
            pair(Kind::Cite, inlines(lua, &cite.1)?, Field::Nodes(citations))
        }
        Inline::Code(code) => pair(Kind::Code, text(&code.1), attr_from_ast(lua, &code.0)?),
        Inline::Space => empty(Kind::Space),
        Inline::SoftBreak => empty(Kind::SoftBreak),
        Inline::LineBreak => empty(Kind::LineBreak),
        Inline::Math(math, string) => {
            let math = Field::Constructor(Constructor::Math(*math));
            pair(Kind::Math, math, text(string))
        }
        Inline::RawInline(raw) => pair(Kind::RawInline, Field::Format(raw.0.clone()), text(&raw.1)),
        Inline::Link(link) => target(Kind::Link, link),
        Inline::Image(image) => target(Kind::Image, image),
        Inline::Note(items) => Node::trusted(lua, Kind::Note, [blocks(lua, items)?]),
        Inline::Span(span) => pair(
            Kind::Span,
            inlines(lua, &span.1)?,
            attr_from_ast(lua, &span.0)?,
        ),
    }
}

fn citation_from_ast(lua: &Lua, citation: &Citation) -> Peek<Node> {
    let fields = [
        text(&citation.id),
        Field::Constructor(Constructor::Mode(citation.mode)),
        inlines(lua, &citation.prefix)?,
        inlines(lua, &citation.suffix)?,
        Field::Int(citation.note_num),
        Field::Int(citation.hash),
    ];
    Node::trusted(lua, Kind::Citation, fields)
}

pub(crate) fn block_from_ast(lua: &Lua, block: &Block) -> Peek<Node> {
    let one = |kind, field| Node::trusted(lua, kind, [field]);
    let pair = |kind, first, second| Node::trusted(lua, kind, [first, second]);
    let items = |items: &[Vec<Block>]| each(items, |item| blocks_from_ast(lua, item));
    match block {
        Block::Plain(content) => one(Kind::Plain, inlines(lua, content)?),
        Block::Para(content) => one(Kind::Para, inlines(lua, content)?),
        Block::LineBlock(lines) => {
            let lines = each(lines, |line| inlines_from_ast(lua, line))?;
            one(Kind::LineBlock, Field::Lines(lines))
        }
        Block::CodeBlock(code) => {
            pair(Kind::CodeBlock, text(&code.1), attr_from_ast(lua, &code.0)?)
        }
        Block::RawBlock(raw) => pair(Kind::RawBlock, Field::Format(raw.0.clone()), text(&raw.1)),
        Block::BlockQuote(content) => one(Kind::BlockQuote, blocks(lua, content)?),
        Block::OrderedList(list) => {
            let ListAttributes {
                start,
                style,
                delim,
            } = list.0;
            let attributes = [
                Field::Int(start),
                Field::Constructor(Constructor::Style(style)),
                Field::Constructor(Constructor::Delim(delim)),
            ];
            let attributes = Node::trusted(lua, Kind::ListAttributes, attributes)?;
            let items = Field::Items(items(&list.1)?);
            pair(Kind::OrderedList, items, Field::Node(attributes))
        }
        Block::BulletList(list) => one(Kind::BulletList, Field::Items(items(list)?)),
        Block::DefinitionList(list) => {
            let definitions = each(list, |(term, definitions)| -> Peek<Definition> {
                Ok((inlines_from_ast(lua, term)?, items(definitions)?))
            })?;
            one(Kind::DefinitionList, Field::Definitions(definitions))
        }
        Block::Header(header) => {
            let fields = [
                Field::Int(header.0),
                inlines(lua, &header.2)?,
                attr_from_ast(lua, &header.1)?,
            ];
            Node::trusted(lua, Kind::Header, fields)
        }
        Block::HorizontalRule => Node::trusted(lua, Kind::HorizontalRule, []),
        Block::Table(table) => {
            let section = |kind, rows: &[Row], attr| {
                pair(kind, rows_from_ast(lua, rows)?, attr_from_ast(lua, attr)?)
            };
            let bodies = each(&table.bodies, |body| {
                let fields = [
                    rows_from_ast(lua, &body.body)?,
                    rows_from_ast(lua, &body.head)?,
                    Field::Int(body.row_head_columns),
                    attr_from_ast(lua, &body.attr)?,
                ];
                Node::trusted(lua, Kind::TableBody, fields)
            })?;
            let fields = [
                Field::Node(caption_from_ast(lua, &table.caption)?),
                Field::ColSpecs(table.col_specs.clone()),
                Field::Node(section(
                    Kind::TableHead,
                    &table.head.rows,
                    &table.head.attr,
                )?),
                Field::Nodes(bodies),
                Field::Node(section(
                    Kind::TableFoot,
                    &table.foot.rows,
                    &table.foot.attr,
                )?),
                attr_from_ast(lua, &table.attr)?,
            ];
            Node::trusted(lua, Kind::Table, fields)
        }
        Block::Figure(figure) => {
            let fields = [
                blocks(lua, &figure.2)?,
                Field::Node(caption_from_ast(lua, &figure.1)?),
                attr_from_ast(lua, &figure.0)?,
            ];
            Node::trusted(lua, Kind::Figure, fields)
        }
        Block::Div(div) => pair(Kind::Div, blocks(lua, &div.1)?, attr_from_ast(lua, &div.0)?),
    }
}

fn caption_from_ast(lua: &Lua, caption: &Caption) -> Peek<Node> {
    let short = match &caption.short {
        Some(short) => inlines(lua, short)?,
        None => Field::Nil,
    };
    Node::trusted(lua, Kind::Caption, [blocks(lua, &caption.long)?, short])
}

fn rows_from_ast(lua: &Lua, rows: &[Row]) -> Peek<Field> {
    let cell = |cell: &Cell| {
        let fields = [
            blocks(lua, &cell.content)?,
            Field::Constructor(Constructor::Align(cell.align)),
            Field::Int(cell.row_span),
            Field::Int(cell.col_span),
            attr_from_ast(lua, &cell.attr)?,
        ];
        Node::trusted(lua, Kind::Cell, fields)
    };
    let rows = each(rows, |row| {
        let fields = [
            Field::Nodes(each(&row.cells, cell)?),
            attr_from_ast(lua, &row.attr)?,
        ];
        Node::trusted(lua, Kind::Row, fields)
    })?;
    Ok(Field::Nodes(rows))
}

pub(crate) fn meta_from_ast(lua: &Lua, map: &OrderedMap<MetaValue>) -> Peek<Box<Map>> {
    let mut out = Map::new();
    for (key, value) in map {
        out.insert(key.clone(), value_from_ast(lua, value)?);
    }
    Ok(Box::new(out))
}

fn value_from_ast(lua: &Lua, value: &MetaValue) -> Peek<Field> {
    crate::bridge::ensure_stack(0)?;
    Ok(match value {
        MetaValue::MetaMap(map) => Field::Map(meta_from_ast(lua, map)?),
        MetaValue::MetaList(items) => Field::List(each(items, |item| value_from_ast(lua, item))?),
        MetaValue::MetaBool(flag) => Field::Bool(*flag),
        MetaValue::MetaString(string) => text(string),
        MetaValue::MetaInlines(items) => inlines(lua, items)?,
        MetaValue::MetaBlocks(items) => blocks(lua, items)?,
    })
}

pub(crate) fn pandoc_from_ast(lua: &Lua, doc: &Pandoc) -> Peek<Node> {
    let meta = Field::Meta(meta_from_ast(lua, &doc.meta.0)?);
    Node::trusted(lua, Kind::Pandoc, [blocks(lua, &doc.blocks)?, meta])
}

/// Converts the nodes of a list. The caller knows that they have the type `T`.
pub(crate) fn to_ast<'a, T: From<&'a Node>>(items: &'a [Node]) -> Vec<T> {
    items.iter().map(T::from).collect()
}

fn lists_to_ast<'a, T: From<&'a Node>>(lists: &'a [Vec<Node>]) -> Vec<Vec<T>> {
    lists.iter().map(|list| to_ast(list)).collect()
}

fn map_to_ast(map: &Map) -> OrderedMap<MetaValue> {
    (map.iter().map(|(key, value)| (key.clone(), value.into()))).collect()
}

impl Node {
    /// The value of the field at `index` as a type of `weavon_ast`. A field of
    /// another form gives the empty value.
    fn get<'a, T: From<&'a Field>>(&'a self, index: usize) -> T {
        T::from(self.fields().get(index).unwrap_or(&Field::Nil))
    }

    fn target(&self) -> (Attr, Vec<Inline>, Target) {
        let target = Target::new(self.get::<Text>(1), self.get::<Text>(2));
        (self.get(3), self.get(0), target)
    }
}

macro_rules! read_field {
    ($($type:ty: $pattern:pat => $value:expr;)*) => {$(
        impl From<&Field> for $type {
            fn from(field: &Field) -> Self {
                match field {
                    $pattern => $value,
                    _ => Self::default(),
                }
            }
        }
    )*};
}

read_field! {
    Text: Field::Text(text) => text.clone();
    Format: Field::Format(format) => format.clone();
    Vec<Text>: Field::Texts(texts) => texts.clone();
    Vec<(Text, Text)>: Field::Pairs(pairs) => pairs.clone();
    Vec<ColSpec>: Field::ColSpecs(specs) => specs.clone();
    Attr: Field::Attr(Some(node)) => node.into();
    ListAttributes: Field::Node(node) => node.into();
    Caption: Field::Node(node) => node.into();
    TableHead: Field::Node(node) => node.into();
    TableFoot: Field::Node(node) => node.into();
    Vec<Inline>: Field::Inlines(items) => to_ast(items);
    Vec<Block>: Field::Blocks(items) => to_ast(items);
    Vec<Citation>: Field::Nodes(items) => to_ast(items);
    Vec<Cell>: Field::Nodes(items) => to_ast(items);
    Vec<Row>: Field::Nodes(items) => to_ast(items);
    Vec<TableBody>: Field::Nodes(items) => to_ast(items);
    Vec<Vec<Inline>>: Field::Lines(lines) => lists_to_ast(lines);
    Vec<Vec<Block>>: Field::Items(items) => lists_to_ast(items);
    Vec<(Vec<Inline>, Vec<Vec<Block>>)>: Field::Definitions(items) => {
        (items.iter())
            .map(|(term, definitions)| (to_ast(term), lists_to_ast(definitions)))
            .collect()
    };
    Meta: Field::Meta(map) => Meta(map_to_ast(map));
}

impl From<&Field> for i64 {
    fn from(field: &Field) -> Self {
        match field {
            Field::Int(number) => *number,
            _ => 0,
        }
    }
}

impl From<&Field> for MetaValue {
    fn from(field: &Field) -> Self {
        match field {
            Field::Map(map) | Field::Meta(map) => MetaValue::MetaMap(map_to_ast(map)),
            Field::List(items) => MetaValue::MetaList(items.iter().map(Self::from).collect()),
            Field::Bool(flag) => MetaValue::MetaBool(*flag),
            Field::Inlines(items) => MetaValue::MetaInlines(to_ast(items)),
            Field::Blocks(items) => MetaValue::MetaBlocks(to_ast(items)),
            other => MetaValue::MetaString(other.into()),
        }
    }
}

impl From<&Node> for Inline {
    fn from(node: &Node) -> Self {
        // Most inlines are words, and no other inline has only a text.
        if let [Field::Text(text)] = node.fields() {
            return Inline::Str(text.clone());
        }
        match node.kind() {
            Kind::Emph => Inline::Emph(node.get(0)),
            Kind::Underline => Inline::Underline(node.get(0)),
            Kind::Strong => Inline::Strong(node.get(0)),
            Kind::Strikeout => Inline::Strikeout(node.get(0)),
            Kind::Superscript => Inline::Superscript(node.get(0)),
            Kind::Subscript => Inline::Subscript(node.get(0)),
            Kind::SmallCaps => Inline::SmallCaps(node.get(0)),
            Kind::Quoted => Inline::Quoted(node.get(0), node.get(1)),
            Kind::Cite => Inline::cite(node.get(1), node.get(0)),
            Kind::Code => Inline::code(node.get(1), node.get(0)),
            Kind::Space => Inline::Space,
            Kind::SoftBreak => Inline::SoftBreak,
            Kind::LineBreak => Inline::LineBreak,
            Kind::Math => Inline::Math(node.get(0), node.get(1)),
            Kind::RawInline => Inline::raw_inline(node.get(0), node.get(1)),
            Kind::Link => Inline::Link(Box::new(node.target())),
            Kind::Image => Inline::Image(Box::new(node.target())),
            Kind::Note => Inline::Note(node.get(0)),
            Kind::Span => Inline::span(node.get(1), node.get(0)),
            _ => Inline::Str(node.get(0)),
        }
    }
}

impl From<&Node> for Block {
    fn from(node: &Node) -> Self {
        match node.kind() {
            Kind::Plain => Block::Plain(node.get(0)),
            Kind::Para => Block::Para(node.get(0)),
            Kind::LineBlock => Block::LineBlock(node.get(0)),
            Kind::CodeBlock => Block::code_block(node.get(1), node.get(0)),
            Kind::RawBlock => Block::raw_block(node.get(0), node.get(1)),
            Kind::BlockQuote => Block::BlockQuote(node.get(0)),
            Kind::OrderedList => Block::ordered_list(node.get(1), node.get(0)),
            Kind::BulletList => Block::BulletList(node.get(0)),
            Kind::DefinitionList => Block::DefinitionList(node.get(0)),
            Kind::Header => Block::header(node.get(0), node.get(2), node.get(1)),
            Kind::Table => Block::Table(Box::new(Table {
                caption: node.get(0),
                col_specs: node.get(1),
                head: node.get(2),
                bodies: node.get(3),
                foot: node.get(4),
                attr: node.get(5),
            })),
            Kind::Figure => Block::figure(node.get(2), node.get(1), node.get(0)),
            Kind::Div => Block::div(node.get(1), node.get(0)),
            _ => Block::HorizontalRule,
        }
    }
}

macro_rules! read_node {
    ($($type:ident { $($field:ident: $index:literal),* })*) => {$(
        impl From<&Node> for $type {
            fn from(node: &Node) -> Self {
                $type { $($field: node.get($index)),* }
            }
        }
    )*};
}

read_node! {
    Attr { id: 0, classes: 1, attributes: 2 }
    ListAttributes { start: 0, style: 1, delim: 2 }
    Citation { id: 0, mode: 1, prefix: 2, suffix: 3, note_num: 4, hash: 5 }
    Cell { content: 0, align: 1, row_span: 2, col_span: 3, attr: 4 }
    Row { cells: 0, attr: 1 }
    TableHead { rows: 0, attr: 1 }
    TableFoot { rows: 0, attr: 1 }
    TableBody { body: 0, head: 1, row_head_columns: 2, attr: 3 }
    Pandoc { blocks: 0, meta: 1 }
}

impl From<&Node> for Caption {
    fn from(node: &Node) -> Self {
        let short = match node.fields().get(1) {
            Some(Field::Inlines(short)) => Some(to_ast(short)),
            _ => None,
        };
        Caption {
            short,
            long: node.get(0),
        }
    }
}
