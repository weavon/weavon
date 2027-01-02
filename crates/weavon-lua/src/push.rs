//! Conversion of values of the document model to Lua values.
//!
//! An element becomes a userdata value that holds a copy of the element. A
//! list becomes a Lua table with the metatable `List`, `Inlines` or
//! `Blocks`. Metadata becomes plain Lua values, as in `pandoc-lua-marshal`.

use mlua::{Function, Lua, MultiValue, Table, Value};
use weavon_ast::{Alignment, Block, ColSpec, ColWidth, Inline, Meta, Pandoc};

use crate::peek::{Peek, PeekError};
use crate::tree::{
    Constructor, Definition, Field, Kind, Map, Node, block_from_ast, blocks_from_ast,
    inlines_from_ast, meta_from_ast, pandoc_from_ast,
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
#[cfg_attr(weavon_dist, optimize(speed))]
pub(crate) fn list_of(lua: &Lua, name: &str, items: Vec<Value>) -> Peek<Value> {
    let table = seq(lua, items)?;
    table.set_metatable(Some(metatable(lua, name)?))?;
    Ok(Value::Table(table))
}

/// Formats `<name>: 0x...` for userdata `__tostring` without repeating `format!`.
#[cold]
#[inline(never)]
pub(crate) fn pointer_label(name: &str, ptr: *const std::ffi::c_void) -> String {
    format!("{name}: {ptr:p}")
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
pub(crate) fn raw_get_value_key(table: &Table, key: &Value) -> Peek<Value> {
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
    let chunk = crate::runtime::load_code(lua, mode, source.as_bytes(), name, None)?;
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
        .load(cold!("local v=... return function() return v end"))
        .into_function()?;
    expect_function(call(&make, vec![value])?)
}

/// Makes a `List` from the items of a slice.
pub(crate) fn list<T>(
    lua: &Lua,
    items: &[T],
    push: impl Fn(&Lua, &T) -> Peek<Value>,
) -> Peek<Value> {
    let mut item = |index| items.get(index).map(|item| push(lua, item));
    list_with(lua, items.len(), &mut item)
}

#[inline(never)]
fn list_with(
    lua: &Lua,
    length: usize,
    item: &mut dyn FnMut(usize) -> Option<Peek<Value>>,
) -> Peek<Value> {
    let mut values = Vec::with_capacity(length);
    while let Some(value) = item(values.len()) {
        values.push(value?);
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

/// Makes an object from a shared node (`O(1)` `Rc::clone`).
pub(crate) fn node(lua: &Lua, node: &Node) -> Peek<Value> {
    new_object(lua, node.clone())
}

/// Makes a list with the metatable `name` from shared nodes (`O(len)`).
#[inline(never)]
pub(crate) fn nodes(lua: &Lua, name: &str, items: &[Node]) -> Peek<Value> {
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        values.push(node(lua, item)?);
    }
    list_of(lua, name, values)
}

/// Makes a `Block` object from `weavon_ast::Block`.
pub(crate) fn block(lua: &Lua, block: &Block) -> Peek<Value> {
    new_object(lua, block_from_ast(lua, block)?)
}

/// Makes an `Inlines` list from `weavon_ast::Inline`.
pub(crate) fn inlines(lua: &Lua, items: &[Inline]) -> Peek<Value> {
    nodes(lua, "Inlines", &inlines_from_ast(lua, items)?)
}

/// Makes a `Blocks` list from `weavon_ast::Block`.
pub(crate) fn blocks(lua: &Lua, items: &[Block]) -> Peek<Value> {
    nodes(lua, "Blocks", &blocks_from_ast(lua, items)?)
}

/// Makes a `Pandoc` object from `weavon_ast::Pandoc`.
pub(crate) fn pandoc(lua: &Lua, doc: &Pandoc) -> Peek<Value> {
    new_object(lua, pandoc_from_ast(lua, doc)?)
}

/// Makes the pair of an alignment and a width. The default width is `nil`.
fn col_spec(lua: &Lua, spec: &ColSpec) -> Peek<Value> {
    let width = match spec.width {
        ColWidth::ColWidth(width) => Value::Number(width),
        ColWidth::ColWidthDefault => Value::Nil,
    };
    pair(lua, text(lua, alignment_name(spec.align))?, width)
}

/// Makes the pair of a term and its definitions.
fn definition(lua: &Lua, item: &Definition) -> Peek<Value> {
    let definitions = list(lua, &item.1, |lua, item| nodes(lua, "Blocks", item))?;
    pair(lua, nodes(lua, "Inlines", &item.0)?, definitions)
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

fn map(lua: &Lua, map: &Map) -> Peek<Table> {
    let table = lua.create_table_with_capacity(0, map.len())?;
    set_ordered(lua, &table, map.iter(), |item| field(lua, item))?;
    Ok(table)
}

/// Makes the Lua value of a field or of a metadata value.
pub(crate) fn field(lua: &Lua, value: &Field) -> Peek<Value> {
    match value {
        Field::Nil | Field::Parts(_) => Ok(Value::Nil),
        Field::Bool(flag) => Ok(Value::Boolean(*flag)),
        Field::Int(number) => Ok(Value::Integer(*number)),
        Field::Constructor(constructor) => text(lua, constructor.name()),
        Field::Text(string) => text(lua, string),
        Field::Format(format) => text(lua, &format.0),
        Field::Attr(Some(attr)) => node(lua, attr),
        Field::Attr(None) => {
            let fields = [
                Field::Text(weavon_ast::Text::default()),
                Field::Texts(Vec::new()),
                Field::Pairs(Vec::new()),
            ];
            new_object(lua, Node::trusted(lua, Kind::Attr, fields)?)
        }
        Field::Node(item) => node(lua, item),
        Field::Nodes(items) => nodes(lua, "List", items),
        Field::Inlines(items) => nodes(lua, "Inlines", items),
        Field::Blocks(items) => nodes(lua, "Blocks", items),
        Field::Lines(lines) => list(lua, lines, |lua, line| nodes(lua, "Inlines", line)),
        Field::Items(items) => list(lua, items, |lua, item| nodes(lua, "Blocks", item)),
        Field::Definitions(items) => list(lua, items, definition),
        Field::Texts(texts) => list(lua, texts, |lua, item| text(lua, item)),
        Field::Pairs(_) => {
            let list = Node::trusted(lua, Kind::AttributeList, [value.clone()])?;
            new_object(lua, list)
        }
        Field::ColSpecs(specs) => list(lua, specs, col_spec),
        Field::List(values) => list(lua, values, field),
        Field::Map(values) => map(lua, values).map(Value::Table),
        Field::Meta(values) => {
            let table = map(lua, values)?;
            table.set_metatable(Some(metatable(lua, "Meta")?))?;
            Ok(Value::Table(table))
        }
    }
}

/// Makes the table of `weavon_ast::Meta`, with the metatable `Meta`.
pub(crate) fn meta(lua: &Lua, meta: &Meta) -> Peek<Value> {
    field(lua, &Field::Meta(meta_from_ast(lua, &meta.0)?))
}

/// Returns the constructor name of an alignment.
pub(crate) fn alignment_name(alignment: Alignment) -> &'static str {
    Constructor::Align(alignment).name()
}
