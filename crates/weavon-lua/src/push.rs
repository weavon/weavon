//! Conversion of values of the document model to Lua values.
//!
//! An element becomes a userdata value that holds a copy of the element. A
//! list becomes a Lua table with the metatable `List`, `Inlines` or
//! `Blocks`. Metadata becomes plain Lua values, as in `pandoc-lua-marshal`.

use mlua::{Function, Lua, MultiValue, Table, Value};
use weavon_ast::{
    Alignment, Attr, Block, CitationMode, ColSpec, ColWidth, Inline, ListAttributes,
    ListNumberDelim, ListNumberStyle, MathType, Meta, Pandoc, QuoteType,
};

use crate::object::Node;
use crate::peek::{Peek, PeekError};
use crate::tree::{
    SAttr, SBlock, SCaption, SCell, SCitation, SInline, SMeta, SMetaValue, SPandoc, SRow,
    STableBody, STableSection,
};
use crate::typed::new_object;

/// Returns the metatable with the given `__name` that the prelude made.
/// A script can add a `__gc` field to that table, so restricted and
/// sandboxed mode refuse it then (see `runtime::check_finalizer`).
pub(crate) fn metatable(lua: &Lua, name: &str) -> Peek<Table> {
    let metatable = crate::bridge::metatable(lua, name)?;
    crate::runtime::check_finalizer(lua, &metatable)?;
    Ok(metatable)
}

/// Makes a plain Lua sequence table from Lua values using one monomorphization.
#[inline(never)]
pub(crate) fn seq(lua: &Lua, items: Vec<Value>) -> Peek<Table> {
    Ok(lua.create_sequence_from(items)?)
}

/// Makes a list table with the metatable `name` from Lua values.
#[inline(never)]
pub(crate) fn list_of(lua: &Lua, name: &str, items: Vec<Value>) -> Peek<Value> {
    let table = seq(lua, items)?;
    table.set_metatable(Some(metatable(lua, name)?))?;
    Ok(Value::Table(table))
}

/// Sets a string key on `table` using a single `Table::set<&str, Value>` monomorphization.
#[inline(never)]
pub(crate) fn set_value(table: &Table, key: &str, value: Value) -> Peek<()> {
    Ok(table.set(key, value)?)
}

/// Sets a string key on `table` to a Lua string using shared monomorphizations.
#[inline(never)]
pub(crate) fn set_text(lua: &Lua, table: &Table, key: &str, value: &str) -> Peek<()> {
    Ok(table.set(key, text(lua, value)?)?)
}

/// Raw-sets a string key on `table` using a single `Table::raw_set<&str, Value>` monomorphization.
#[inline(never)]
pub(crate) fn raw_set_value(table: &Table, key: &str, value: Value) -> Peek<()> {
    Ok(table.raw_set(key, value)?)
}

/// Raw-sets a string key on `table` to a Lua string using shared monomorphizations.
#[inline(never)]
pub(crate) fn raw_set_text(lua: &Lua, table: &Table, key: &str, value: &str) -> Peek<()> {
    Ok(table.raw_set(key, text(lua, value)?)?)
}

/// Raw-sets an integer index on `table` using a single `Table::raw_set<usize, Value>` monomorphization.
#[inline(never)]
pub(crate) fn raw_set_index(table: &Table, index: usize, value: Value) -> Peek<()> {
    Ok(table.raw_set(index, value)?)
}

/// Gets a string key from `table` as a `Value` using one `Table::get<&str, Value>` monomorphization.
#[inline(never)]
pub(crate) fn get_value(table: &Table, key: &str) -> Peek<Value> {
    Ok(table.get(key)?)
}

#[cold]
fn wrong_type(value: &Value, expected: &str) -> PeekError {
    mlua::Error::FromLuaConversionError {
        from: value.type_name(),
        to: expected.to_string(),
        message: None,
    }
    .into()
}

#[inline(never)]
pub(crate) fn expect_table(value: Value) -> Peek<Table> {
    match value {
        Value::Table(t) => Ok(t),
        other => Err(wrong_type(&other, "Table")),
    }
}

#[inline(never)]
pub(crate) fn expect_function(value: Value) -> Peek<Function> {
    match value {
        Value::Function(f) => Ok(f),
        other => Err(wrong_type(&other, "Function")),
    }
}

#[inline(never)]
pub(crate) fn get_table(table: &Table, key: &str) -> Peek<Table> {
    expect_table(get_value(table, key)?)
}

/// Raw-gets a string key from `table` as a `Value` using one `Table::raw_get<&str, Value>` monomorphization.
#[inline(never)]
pub(crate) fn raw_get_value(table: &Table, key: &str) -> Peek<Value> {
    Ok(table.raw_get(key)?)
}

/// Raw-gets a string key from `table` as a `Table`, reusing `raw_get_value`.
#[inline(never)]
pub(crate) fn raw_get_table(table: &Table, key: &str) -> Peek<Table> {
    expect_table(raw_get_value(table, key)?)
}

/// Raw-gets an integer index from `table` as a `Value` using one `Table::raw_get<usize, Value>` monomorphization.
#[inline(never)]
pub(crate) fn raw_get_index(table: &Table, index: usize) -> Peek<Value> {
    Ok(table.raw_get(index)?)
}

/// Gets a `Value` key from `table` as a `Value` using one `Table::get<Value, Value>` monomorphization.
#[inline(never)]
pub(crate) fn get_value_key(table: &Table, key: Value) -> Peek<Value> {
    Ok(table.get(key)?)
}

/// Raw-gets a `Value` key from `table` as a `Value` using one `Table::raw_get<Value, Value>` monomorphization.
#[inline(never)]
pub(crate) fn raw_get_value_key(table: &Table, key: Value) -> Peek<Value> {
    Ok(table.raw_get(key)?)
}

/// Raw-sets a `Value` key on `table` using one `Table::raw_set<Value, Value>` monomorphization.
#[inline(never)]
pub(crate) fn raw_set_value_key(table: &Table, key: Value, value: Value) -> Peek<()> {
    Ok(table.raw_set(key, value)?)
}

/// Gets a string key from `table` as a `Function`, reusing `get_value`.
#[inline(never)]
pub(crate) fn get_function(table: &Table, key: &str) -> Peek<Function> {
    expect_function(get_value(table, key)?)
}

/// Loads a Lua chunk of this crate. `name` is the chunk name in the messages.
pub(crate) fn load(lua: &Lua, source: &str, name: &str) -> Peek<Function> {
    let mode = crate::runtime::Mode::Full;
    let chunk = crate::runtime::load_code(lua, mode, source.as_bytes(), name)?;
    Ok(chunk)
}

/// Returns the table with the registry name `name`.
#[inline(never)]
pub(crate) fn registry_table(lua: &Lua, name: &str) -> Peek<Table> {
    expect_table(lua.named_registry_value(name)?)
}

/// Returns the function with the registry name `name`.
#[inline(never)]
pub(crate) fn registry_function(lua: &Lua, name: &str) -> Peek<Function> {
    expect_function(lua.named_registry_value(name)?)
}

#[inline(never)]
pub(crate) fn call_all(function: &Function, args: Vec<Value>) -> mlua::Result<MultiValue> {
    function.call(MultiValue::from_vec(args))
}

#[inline(never)]
pub(crate) fn call(function: &Function, args: Vec<Value>) -> Peek<Value> {
    let mut results = call_all(function, args)?;
    Ok(results.pop_front().unwrap_or(Value::Nil))
}

#[inline(never)]
pub(crate) fn nth(values: &[Value], index: usize) -> Value {
    values.get(index).cloned().unwrap_or(Value::Nil)
}

#[inline(never)]
pub(crate) fn call_void(table: &Table, key: &str, args: Vec<Value>) -> Peek<()> {
    call(&get_function(table, key)?, args)?;
    Ok(())
}

/// Returns a Lua closure `function() return value end` without a Rust `create_function` monomorphization.
#[inline(never)]
pub(crate) fn const_fn(lua: &Lua, value: Value) -> Peek<Function> {
    let make = lua
        .load("local v=... return function() return v end")
        .into_function()?;
    expect_function(call(&make, vec![value])?)
}

/// Makes a `List` from the items of a slice.
pub(crate) fn list<T>(
    lua: &Lua,
    items: &[T],
    push: impl Fn(&Lua, &T) -> Peek<Value>,
) -> Peek<Value> {
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        values.push(push(lua, item)?);
    }
    list_of(lua, "List", values)
}

/// Makes a Lua string.
pub(crate) fn text(lua: &Lua, text: &str) -> Peek<Value> {
    bytes(lua, text.as_bytes())
}

#[inline(never)]
pub(crate) fn bytes(lua: &Lua, bytes: &[u8]) -> Peek<Value> {
    Ok(Value::String(lua.create_string(bytes)?))
}

#[inline(never)]
pub(crate) fn one(value: Value) -> Peek<Vec<Value>> {
    Ok(vec![value])
}

/// Makes a plain table of two items.
#[inline(never)]
fn pair(lua: &Lua, first: Value, second: Value) -> Peek<Value> {
    seq(lua, vec![first, second]).map(Value::Table)
}

/// Makes an `Inline` object from a shared CoW inline (`O(1)` `Rc::clone`).
pub(crate) fn sinline(lua: &Lua, inline: &SInline) -> Peek<Value> {
    new_object(lua, Node::Inline(inline.clone()))
}

/// Makes a `Block` object from a shared CoW block (`O(1)` `Rc::clone`).
pub(crate) fn sblock(lua: &Lua, block: &SBlock) -> Peek<Value> {
    new_object(lua, Node::Block(block.clone()))
}

/// Makes an `Inlines` list from shared CoW inlines (`O(len)` shallow `Rc::clone`).
#[inline(never)]
pub(crate) fn sinlines(lua: &Lua, items: &[SInline]) -> Peek<Value> {
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        values.push(sinline(lua, item)?);
    }
    list_of(lua, "Inlines", values)
}

/// Makes a `Blocks` list from shared CoW blocks (`O(len)` shallow `Rc::clone`).
#[inline(never)]
pub(crate) fn sblocks(lua: &Lua, items: &[SBlock]) -> Peek<Value> {
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        values.push(sblock(lua, item)?);
    }
    list_of(lua, "Blocks", values)
}

/// Makes an `Inline` object from `weavon_ast::Inline`.
pub(crate) fn inline(lua: &Lua, inline: &Inline) -> Peek<Value> {
    sinline(lua, &SInline::from_ast(lua, inline)?)
}

/// Makes a `Block` object from `weavon_ast::Block`.
pub(crate) fn block(lua: &Lua, block: &Block) -> Peek<Value> {
    sblock(lua, &SBlock::from_ast(lua, block)?)
}

/// Makes an `Inlines` list from `weavon_ast::Inline`.
#[inline(never)]
pub(crate) fn inlines(lua: &Lua, items: &[Inline]) -> Peek<Value> {
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        values.push(inline(lua, item)?);
    }
    list_of(lua, "Inlines", values)
}

/// Makes a `Blocks` list from `weavon_ast::Block`.
#[inline(never)]
pub(crate) fn blocks(lua: &Lua, items: &[Block]) -> Peek<Value> {
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        values.push(block(lua, item)?);
    }
    list_of(lua, "Blocks", values)
}

/// Makes an `Attr` object.
pub(crate) fn attr(lua: &Lua, attr: &Attr) -> Peek<Value> {
    new_object(lua, Node::Attr(SAttr::new_lua(lua, attr.clone())?))
}

/// Makes a `Citation` object from a shared CoW citation (`O(1)`).
pub(crate) fn scitation(lua: &Lua, citation: &SCitation) -> Peek<Value> {
    new_object(lua, Node::Citation(citation.clone()))
}

/// Makes a `ListAttributes` object.
pub(crate) fn list_attributes(lua: &Lua, attributes: &ListAttributes) -> Peek<Value> {
    new_object(lua, Node::ListAttributes(*attributes))
}

/// Makes a `Caption` object from a shared CoW caption (`O(1)`).
pub(crate) fn scaption(lua: &Lua, caption: &SCaption) -> Peek<Value> {
    new_object(lua, Node::Caption(caption.clone()))
}

/// Makes a `Cell` object from a shared CoW cell (`O(1)`).
pub(crate) fn scell(lua: &Lua, cell: &SCell) -> Peek<Value> {
    new_object(lua, Node::Cell(cell.clone()))
}

/// Makes a `Row` object from a shared CoW row (`O(1)`).
pub(crate) fn srow(lua: &Lua, row: &SRow) -> Peek<Value> {
    new_object(lua, Node::Row(row.clone()))
}

/// Makes a `TableHead` object from a shared CoW table head (`O(1)`).
pub(crate) fn stable_head(lua: &Lua, head: &STableSection) -> Peek<Value> {
    new_object(lua, Node::TableHead(head.clone()))
}

/// Makes a `TableFoot` object from a shared CoW table foot (`O(1)`).
pub(crate) fn stable_foot(lua: &Lua, foot: &STableSection) -> Peek<Value> {
    new_object(lua, Node::TableFoot(foot.clone()))
}

/// Makes a `TableBody` object from a shared CoW table body (`O(1)`).
pub(crate) fn stable_body(lua: &Lua, body: &STableBody) -> Peek<Value> {
    new_object(lua, Node::TableBody(body.clone()))
}

/// Makes a `Pandoc` object from a shared CoW document (`O(1)`).
pub(crate) fn spandoc(lua: &Lua, doc: &SPandoc) -> Peek<Value> {
    new_object(lua, Node::Pandoc(doc.clone()))
}

/// Makes a `Pandoc` object from `weavon_ast::Pandoc`.
pub(crate) fn pandoc(lua: &Lua, doc: &Pandoc) -> Peek<Value> {
    spandoc(lua, &SPandoc::from_ast(lua, doc)?)
}

/// Makes the pair of an alignment and a width. The default width is `nil`.
pub(crate) fn col_spec(lua: &Lua, spec: &ColSpec) -> Peek<Value> {
    let width = match spec.width {
        ColWidth::ColWidth(width) => Value::Number(width),
        ColWidth::ColWidthDefault => Value::Nil,
    };
    pair(lua, text(lua, alignment_name(spec.align))?, width)
}

/// Makes the pair of a term and its definitions (shared CoW form).
pub(crate) fn sdefinition_item(lua: &Lua, item: &(Vec<SInline>, Vec<Vec<SBlock>>)) -> Peek<Value> {
    let definitions = list(lua, &item.1, |lua, definition| sblocks(lua, definition))?;
    pair(lua, sinlines(lua, &item.0)?, definitions)
}

/// The registry name of the key positions of each metadata table.
pub(crate) const KEY_POSITIONS: &str = "weavon.key_positions";

/// Puts the entries of a metadata map in `table` and keeps their order.
///
/// A Lua table has no key order. A registry table with weak keys holds the
/// positions of the keys, and [`crate::peek::Cx::ordered_pairs`] reads them.
#[inline(never)]
pub(crate) fn set_ordered<K: AsRef<str>, V>(
    lua: &Lua,
    table: &Table,
    entries: impl ExactSizeIterator<Item = (K, V)>,
    mut value: impl FnMut(V) -> Peek<Value>,
) -> Peek<()> {
    if entries.len() == 0 {
        return Ok(());
    }
    let positions = lua.create_table_with_capacity(0, entries.len())?;
    for (position, (key, item)) in entries.enumerate() {
        let key = lua.create_string(key.as_ref())?;
        table.raw_set(&key, value(item)?)?;
        positions.raw_set(key, position)?;
    }
    registry_table(lua, KEY_POSITIONS)?.raw_set(table, positions)?;
    Ok(())
}

/// Makes the Lua value of a shared metadata value.
pub(crate) fn smeta_value(lua: &Lua, value: &SMetaValue) -> Peek<Value> {
    match value {
        SMetaValue::MetaBlocks(items) => sblocks(lua, items),
        SMetaValue::MetaBool(flag) => Ok(Value::Boolean(*flag)),
        SMetaValue::MetaInlines(items) => sinlines(lua, items),
        SMetaValue::MetaList(items) => list(lua, items, smeta_value),
        SMetaValue::MetaMap(map) => {
            let table = lua.create_table_with_capacity(0, map.len())?;
            set_ordered(lua, &table, map.iter(), |item| smeta_value(lua, item))?;
            Ok(Value::Table(table))
        }
        SMetaValue::MetaString(string) => text(lua, string),
    }
}

/// Makes the table of shared document metadata, with the metatable `Meta`.
pub(crate) fn smeta(lua: &Lua, meta: &SMeta) -> Peek<Value> {
    let table = lua.create_table_with_capacity(0, meta.0.len())?;
    set_ordered(lua, &table, meta.0.iter(), |item| smeta_value(lua, item))?;
    table.set_metatable(Some(metatable(lua, "Meta")?))?;
    Ok(Value::Table(table))
}

/// Makes the table of `weavon_ast::Meta`, with the metatable `Meta`.
pub(crate) fn meta(lua: &Lua, meta: &Meta) -> Peek<Value> {
    smeta(lua, &SMeta::from_ast(lua, meta)?)
}

/// Returns the constructor name of an alignment.
pub(crate) fn alignment_name(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::AlignLeft => "AlignLeft",
        Alignment::AlignRight => "AlignRight",
        Alignment::AlignCenter => "AlignCenter",
        Alignment::AlignDefault => "AlignDefault",
    }
}

/// Returns the constructor name of a citation mode.
pub(crate) fn citation_mode_name(mode: CitationMode) -> &'static str {
    match mode {
        CitationMode::AuthorInText => "AuthorInText",
        CitationMode::SuppressAuthor => "SuppressAuthor",
        CitationMode::NormalCitation => "NormalCitation",
    }
}

/// Returns the constructor name of a math type.
pub(crate) fn math_type_name(math_type: MathType) -> &'static str {
    match math_type {
        MathType::DisplayMath => "DisplayMath",
        MathType::InlineMath => "InlineMath",
    }
}

/// Returns the constructor name of a quote type.
pub(crate) fn quote_type_name(quote_type: QuoteType) -> &'static str {
    match quote_type {
        QuoteType::SingleQuote => "SingleQuote",
        QuoteType::DoubleQuote => "DoubleQuote",
    }
}

/// Returns the constructor name of a number style.
pub(crate) fn number_style_name(style: ListNumberStyle) -> &'static str {
    match style {
        ListNumberStyle::DefaultStyle => "DefaultStyle",
        ListNumberStyle::Example => "Example",
        ListNumberStyle::Decimal => "Decimal",
        ListNumberStyle::LowerRoman => "LowerRoman",
        ListNumberStyle::UpperRoman => "UpperRoman",
        ListNumberStyle::LowerAlpha => "LowerAlpha",
        ListNumberStyle::UpperAlpha => "UpperAlpha",
    }
}

/// Returns the constructor name of a number delimiter.
pub(crate) fn number_delim_name(delim: ListNumberDelim) -> &'static str {
    match delim {
        ListNumberDelim::DefaultDelim => "DefaultDelim",
        ListNumberDelim::Period => "Period",
        ListNumberDelim::OneParen => "OneParen",
        ListNumberDelim::TwoParens => "TwoParens",
    }
}
