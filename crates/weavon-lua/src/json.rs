//! The module `pandoc.json`.
//!
//! The rules come from the oracle matrix `tests/replay/modules.txt`: Pandoc
//! converts a Lua value to an `aeson` value, so each number goes through a
//! `Double`, the keys of an object are in order, and the document types use
//! the JSON form of `pandoc-types`.

use mlua::{ObjectLike as _, Table, Value};
use weavon_ast::SortCold as _;
use weavon_ast::json::{
    JsonKind, JsonValue, parse_value, value_from_json_with_limit, value_to_json,
};
use weavon_ast::{Block, Inline, Pandoc};

use crate::construct::Call;
use crate::object::Node;
use crate::peek::{
    Cx, LuaText, Peek, PeekError, depth_message, is_none_or_nil, lua_type_name, mismatch, none,
    retrieving,
};
use crate::push;
use crate::runtime;
use crate::typed::{metatable, node_type_name, type_name};
pub(crate) use weavon_core::shared::meta_context::write_string;

mod decode;

use decode::{LuaParseErr, LuaParser};

/// A JSON value with the keys of each object in order.
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
    UnexpandedNumber(String),
}

/// Runs the function `name` of `pandoc.json`.
pub(crate) fn call(call: &Call, name: &str) -> Peek<Vec<Value>> {
    let cx = call.cx;
    let lua = cx.lua;
    match name {
        "encode" => {
            let mut tracker = EncodeTracker::default();
            // `pandoc.json.null` is a null light userdata, the value that
            // stands for a missing argument elsewhere.
            let json = match call.arguments.first() {
                Some(value) => {
                    preflight_encode(cx, value)?;
                    to_json(cx, value, 0, &mut tracker)
                }
                None => Err(no_tojson()),
            }
            .map_err(|error| error.with_argument("object", call.name))?;
            let out = write(cx, &json, &tracker)?;
            drop(json);
            crate::tree::check_can_alloc_lua(cx.lua, out.capacity().saturating_add(out.len()))?;
            push::one(push::text(lua, &out)?)
        }
        "decode" => {
            let arg0 = call.argument(0);
            let owned_text;
            let utf8_borrow;
            let text: &str = if let Value::String(ref lua_str) = arg0 {
                utf8_borrow = lua_str.as_bytes();
                if let Ok(valid) = std::str::from_utf8(&utf8_borrow) {
                    valid
                } else {
                    owned_text = call.text(0, "str")?;
                    owned_text.as_str()
                }
            } else {
                owned_text = call.text(0, "str")?;
                owned_text.as_str()
            };
            let typed = call.argument(1);
            let typed = is_none_or_nil(&typed) || !matches!(typed, Value::Boolean(false));
            if typed && may_be_typed_json(text) {
                crate::runtime::charge_host_work(lua, (text.len() as u64).min(100_000_000))?;
                let values = max_json_values(text);
                let tape = max_tape_bytes(text, values);
                crate::tree::check_can_alloc_lua(
                    cx.lua,
                    tape.saturating_add(values.saturating_mul(64)),
                )?;
                if let Some(value) = decode_typed(cx, text)? {
                    return push::one(value);
                }
            }
            match LuaParser::new(lua, text, cx.max_depth).document() {
                Ok(value) => push::one(value),
                Err(LuaParseErr::Syntax) => push::one(Value::Nil),
                Err(LuaParseErr::Error(err)) => Err(err),
            }
        }
        "list_tojson" => {
            // The metamethod gives the JSON text of `pandoc-types` as it
            // is, without the key order of `encode`.
            let kind = call.text(0, "kind")?;
            let list = call.argument(1);
            let text = if kind == "Inlines" {
                let items = cx
                    .sinlines_fuzzy(&list)
                    .map_err(PeekError::thrown_if_failure)?;
                let stats = crate::tree::inlines_stats(&items);
                check_ast_json_text_alloc(lua, stats.expanded_nodes, stats.expanded_bytes)?;
                value_to_json(&crate::tree::inlines_to_ast(&items))
            } else {
                let items = cx
                    .sblocks_fuzzy(&list)
                    .map_err(PeekError::thrown_if_failure)?;
                let stats = crate::tree::blocks_stats(&items);
                check_ast_json_text_alloc(lua, stats.expanded_nodes, stats.expanded_bytes)?;
                value_to_json(&crate::tree::blocks_to_ast(&items))
            };
            crate::tree::check_can_alloc_lua(lua, text.len().saturating_mul(2))?;
            push::one(push::text(lua, &text)?)
        }
        other => Err(PeekError::throw(weavon_ast::join_text!(
            "internal error: unknown function ",
            other
        ))),
    }
}

/// The value of `pandoc.json.null`.
pub(crate) fn null() -> Value {
    none()
}

/// Encodes a Lua value as a JSON string, returning a decoding error if the
/// value cannot be converted to JSON.
pub(crate) fn encode_to_string(cx: &Cx, value: &Value) -> Peek<String> {
    preflight_encode(cx, value)?;
    let mut tracker = EncodeTracker::default();
    let json = to_json(cx, value, 0, &mut tracker).map_err(|error| {
        let message = match error.failure_message() {
            Some(NO_TOJSON) => "invalid JSON value",
            Some(message) => message,
            None => return error,
        };
        PeekError::throw(weavon_ast::join_text!("failed to decode: ", message))
    })?;
    write(cx, &json, &tracker)
}

const NO_TOJSON: &str = "Object does not have a `__tojson` metamethod.";

fn no_tojson() -> PeekError {
    PeekError::failure(NO_TOJSON)
}

#[derive(Default)]
struct EncodeTracker {
    steps: usize,
    bytes: usize,
}

impl EncodeTracker {
    fn account(&mut self, cx: &Cx, add_bytes: usize) -> Peek<()> {
        self.steps = self.steps.saturating_add(1);
        self.bytes = self.bytes.saturating_add(add_bytes);
        if self.steps.is_multiple_of(1024) || add_bytes >= 4096 {
            crate::runtime::charge_host_work(cx.lua, 1024)?;
            crate::tree::check_can_alloc_lua(cx.lua, self.bytes)?;
        }
        Ok(())
    }
}

/// In the JSON form of a document, a table body puts a block nine levels
/// below its table.
fn json_depth(max_depth: usize) -> usize {
    max_depth.saturating_mul(9).saturating_add(2)
}

const JSON_TREE_BYTES_PER_AST_NODE: usize = 256;
const JSON_ENCODE_TEMP_BYTES_PER_AST_NODE: usize = 160;

fn ast_json_tree_bytes(expanded_nodes: usize, expanded_bytes: usize) -> usize {
    expanded_nodes
        .saturating_mul(JSON_TREE_BYTES_PER_AST_NODE)
        .saturating_add(expanded_bytes.saturating_mul(2))
}

fn ast_json_temp_bytes(expanded_nodes: usize, expanded_bytes: usize) -> usize {
    expanded_nodes
        .saturating_mul(JSON_ENCODE_TEMP_BYTES_PER_AST_NODE)
        .saturating_add(expanded_bytes.saturating_mul(3))
}

fn check_ast_json_alloc(
    cx: &Cx,
    tracker: &EncodeTracker,
    expanded_nodes: usize,
    expanded_bytes: usize,
) -> Peek<usize> {
    let est_tree = ast_json_tree_bytes(expanded_nodes, expanded_bytes);
    let est_temp = ast_json_temp_bytes(expanded_nodes, expanded_bytes);
    crate::tree::check_can_alloc_lua(
        cx.lua,
        tracker
            .bytes
            .saturating_add(est_tree)
            .saturating_add(est_temp),
    )?;
    runtime::charge_host_work(
        cx.lua,
        (expanded_nodes as u64)
            .saturating_mul(32)
            .saturating_add(expanded_bytes as u64)
            .max(1),
    )?;
    Ok(est_tree)
}

fn check_ast_json_text_alloc(
    lua: &mlua::Lua,
    expanded_nodes: usize,
    expanded_bytes: usize,
) -> Peek<()> {
    crate::tree::check_can_alloc_lua(
        lua,
        expanded_nodes
            .saturating_mul(96)
            .saturating_add(expanded_bytes.saturating_mul(4)),
    )?;
    runtime::charge_host_work(
        lua,
        (expanded_nodes as u64)
            .saturating_mul(32)
            .saturating_add(expanded_bytes as u64)
            .max(1),
    )
}

struct EncodeEstimate {
    steps: usize,
    bytes: usize,
    peak_temp: usize,
}

impl EncodeEstimate {
    fn add(&mut self, cx: &Cx, bytes: usize, temp: usize) -> Peek<()> {
        self.steps = self.steps.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
        self.peak_temp = self.peak_temp.max(temp);
        if self.steps.is_multiple_of(1024) || bytes >= 4096 || temp >= 4096 {
            crate::tree::check_can_alloc_lua(cx.lua, self.bytes.saturating_add(self.peak_temp))?;
            runtime::charge_host_work(cx.lua, 1024)?;
        }
        Ok(())
    }
}

fn preflight_encode(cx: &Cx, value: &Value) -> Peek<()> {
    if crate::tree::remaining_memory(cx.lua).is_none() {
        return Ok(());
    }
    let mut est = EncodeEstimate {
        steps: 0,
        bytes: 0,
        peak_temp: 0,
    };
    preflight_value(cx, value, 0, &mut est)?;
    crate::tree::check_can_alloc_lua(cx.lua, est.bytes.saturating_add(est.peak_temp))
}

fn preflight_value(cx: &Cx, value: &Value, depth: usize, est: &mut EncodeEstimate) -> Peek<bool> {
    if depth > cx.max_depth {
        return Ok(false);
    }
    crate::bridge::ensure_stack(0)?;
    match value {
        Value::Nil | Value::Boolean(_) | Value::Integer(_) | Value::Number(_) => {
            est.add(cx, JSON_VALUE_BYTES, 0)?;
            Ok(true)
        }
        Value::LightUserData(data) if data.0.is_null() => {
            est.add(cx, JSON_VALUE_BYTES, 0)?;
            Ok(true)
        }
        Value::String(text) => {
            est.add(
                cx,
                JSON_VALUE_BYTES.saturating_add(text.as_bytes().len()),
                0,
            )?;
            Ok(true)
        }
        Value::UserData(_) => {
            let Some(name) = type_name(cx.lua, value) else {
                return Ok(false);
            };
            if matches!(
                push::raw_get_value(&metatable(cx.lua, name)?, "__tojson")?,
                Value::Function(_)
            ) {
                return Ok(true);
            }
            let Some(tn) = node_type_name(cx.lua, value) else {
                return Ok(false);
            };
            let Ok(node) = cx.object(tn, value) else {
                return Ok(false);
            };
            let stats = node.stats();
            est.add(
                cx,
                ast_json_tree_bytes(stats.expanded_nodes, stats.expanded_bytes),
                ast_json_temp_bytes(stats.expanded_nodes, stats.expanded_bytes),
            )?;
            Ok(true)
        }
        Value::Table(table) => {
            let mut is_list = false;
            if let Some(mt) = table.metatable() {
                let name = push::raw_get_value(&mt, "__name")?;
                let is_ast_list = matches!(
                    &name,
                    Value::String(name) if matches!(name.text().as_str(), "Inlines" | "Blocks")
                );
                if !is_ast_list && !matches!(push::raw_get_value(&mt, "__tojson")?, Value::Nil) {
                    return Ok(true);
                }
                is_list = push::metatable(cx.lua, "List").is_ok_and(|list| list == mt);
            }
            est.add(cx, JSON_VALUE_BYTES, 0)?;
            let length = table.raw_len();
            if length > 0 || is_list {
                for index in 1..=length {
                    let item = push::raw_get_index(table, index)?;
                    if !preflight_value(cx, &item, depth + 1, est)? {
                        return Ok(false);
                    }
                }
            } else {
                for entry in table.pairs::<Value, Value>() {
                    let (key, item) = entry?;
                    let key_bytes = match &key {
                        Value::String(text) => text.as_bytes().len(),
                        Value::Integer(_) | Value::Number(_) => 24,
                        _ => return Ok(false),
                    };
                    est.add(
                        cx,
                        key_bytes.saturating_add(std::mem::size_of::<(String, Json)>()),
                        0,
                    )?;
                    if !preflight_value(cx, &item, depth + 1, est)? {
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn element_json(
    cx: &Cx,
    levels: usize,
    to_text: &(dyn Fn() -> String + Sync),
) -> Peek<(usize, Json)> {
    let limit = json_depth(cx.max_depth);
    let (bytes, json) = crate::bridge::on_enough_stack(levels, || {
        let text = to_text();
        let values = max_json_values(&text);
        let json_bytes = values
            .saturating_mul(JSON_VALUE_BYTES)
            .saturating_add(text.len());
        let json = parse_value(&text, limit).map(|tape| {
            parsed_json(tape.root(), |number| {
                Json::Number(number.parse().unwrap_or_default())
            })
        });
        (json_bytes, json)
    })?;
    match json {
        Ok(json) => Ok((bytes, json)),
        Err(_) => Err(PeekError::throw("internal error: bad JSON".into())),
    }
}

fn to_json(cx: &Cx, value: &Value, depth: usize, tracker: &mut EncodeTracker) -> Peek<Json> {
    if depth > cx.max_depth {
        return Err(PeekError::throw(depth_message(cx.max_depth)));
    }
    crate::bridge::ensure_stack(0)?;
    tracker.account(cx, std::mem::size_of::<Json>())?;
    Ok(match value {
        Value::Nil => Json::Null,
        Value::LightUserData(data) if data.0.is_null() => Json::Null,
        Value::Boolean(flag) => Json::Bool(*flag),
        Value::Integer(number) => Json::Number(*number as f64),
        Value::Number(number) => Json::Number(*number),
        Value::String(text) => {
            let s = text.text().into_string();
            tracker.account(cx, s.len())?;
            Json::String(s)
        }
        Value::UserData(_) => {
            let Some(name) = type_name(cx.lua, value) else {
                return Err(no_tojson());
            };
            if let tojson @ Value::Function(_) =
                push::raw_get_value(&metatable(cx.lua, name)?, "__tojson")?
            {
                return custom_json(cx, value, &tojson, tracker)?.ok_or_else(no_tojson);
            }
            let Some(type_name) = node_type_name(cx.lua, value) else {
                return Err(no_tojson());
            };
            let node = cx
                .object(type_name, value)
                .map_err(PeekError::thrown_if_failure)?;
            let stats = node.stats();
            let est_tree =
                check_ast_json_alloc(cx, tracker, stats.expanded_nodes, stats.expanded_bytes)?;
            let levels = stats.child_height as usize;
            let (bytes, json) = match &node {
                Node::ListAttributes(attributes) => {
                    element_json(cx, levels, &|| value_to_json(attributes))?
                }
                node => {
                    let element = crate::show::element(node).ok_or_else(no_tojson)?;
                    element_json(cx, levels, &|| element.json())?
                }
            };
            tracker.account(cx, bytes.max(est_tree))?;
            json
        }
        Value::Table(table) => table_json(cx, table, depth, tracker)?,
        _ => return Err(no_tojson()),
    })
}

fn has_call(table: &Table) -> Peek<bool> {
    Ok(match table.metatable() {
        Some(metatable) => !matches!(push::raw_get_value(&metatable, "__call")?, Value::Nil),
        None => false,
    })
}

/// The smallest block that the heap gives, also for a text of one byte.
const SMALLEST_HEAP_BLOCK: usize = 16;

const JSON_VALUE_BYTES: usize = std::mem::size_of::<Json>() + SMALLEST_HEAP_BLOCK;

/// The most bytes that `parse_value` reserves for text with `max_values`
/// values. It starts with room for as many values as a quarter of the text
/// length. While its vector grows, the old and the new room are 3 times the
/// values.
fn max_tape_bytes(text: &str, max_values: usize) -> usize {
    const TAPE_VALUE_BYTES: usize = 24;
    let room = (text.len() / 4).max(max_values.saturating_mul(3));
    room.saturating_mul(TAPE_VALUE_BYTES)
}

/// An upper limit of the number of values in JSON text, keys included. A
/// string with an escape counts as three values, because `parse_value` keeps
/// one more record for it.
fn max_json_values(text: &str) -> usize {
    let mut values = 1;
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b',' | b':' | b'[' | b'{' => values += 1,
            b'"' => {
                let mut escaped = false;
                while let Some(byte) = bytes.next() {
                    match byte {
                        b'"' => break,
                        b'\\' => {
                            escaped = true;
                            bytes.next();
                        }
                        _ => {}
                    }
                }
                values += 2 * usize::from(escaped);
            }
            _ => {}
        }
    }
    values
}

fn custom_json(
    cx: &Cx,
    value: &Value,
    tojson: &Value,
    tracker: &mut EncodeTracker,
) -> Peek<Option<Json>> {
    let result = match tojson {
        Value::Function(function) => push::call(function, vec![value.clone()]),
        Value::Table(table) if has_call(table)? => table.call(value).map_err(PeekError::from),
        other => {
            return Err(PeekError::throw(weavon_ast::join_text!(
                "attempt to call a ",
                lua_type_name(other),
                " value"
            )));
        }
    }
    .map_err(|error| {
        // Pandoc gives the message of the error without a traceback.
        let message = error.text();
        let message = match message.split_once("\nstack traceback:") {
            Some((head, _)) => head.to_string(),
            None => message,
        };
        PeekError::throw(message)
    })?;
    let number;
    let bytes;
    let text = match &result {
        Value::String(text) => {
            bytes = text.as_bytes();
            match std::str::from_utf8(&bytes) {
                Ok(text) => text,
                Err(_) => return Ok(None),
            }
        }
        Value::Integer(_) | Value::Number(_) => {
            number = result.to_string()?;
            number.as_str()
        }
        _ => return Ok(None),
    };
    runtime::charge_host_work(cx.lua, text.len() as u64)?;
    let values = max_json_values(text);
    tracker.account(
        cx,
        values
            .saturating_mul(JSON_VALUE_BYTES)
            .saturating_add(text.len()),
    )?;
    let tape = max_tape_bytes(text, values);
    if tape >= 4096 {
        crate::tree::check_can_alloc_lua(cx.lua, tracker.bytes.saturating_add(tape))?;
    }
    let limit = json_depth(cx.max_depth);
    let json = crate::bridge::on_enough_stack(cx.max_depth, || {
        parse_value(text, limit)
            .map(|tape| parsed_json(tape.root(), |number| Json::UnexpandedNumber(number.into())))
    })?;
    match json {
        Ok(json) => Ok(Some(json)),
        Err(error) if error.is_too_deep() => Err(PeekError::throw(depth_message(cx.max_depth))),
        Err(_) => Ok(None),
    }
}

fn table_json(cx: &Cx, table: &Table, depth: usize, tracker: &mut EncodeTracker) -> Peek<Json> {
    let mut is_object = false;
    if let Some(metatable) = table.metatable() {
        let name = push::raw_get_value(&metatable, "__name")?;
        let list_name = match &name {
            Value::String(name) => Some(name.text()),
            _ => None,
        };
        let value = Value::Table(table.clone());
        let elements = match list_name.as_deref() {
            Some("Inlines") => {
                let items = cx
                    .sinlines_fuzzy(&value)
                    .map_err(PeekError::thrown_if_failure)?;
                let stats = crate::tree::inlines_stats(&items);
                let est_tree =
                    check_ast_json_alloc(cx, tracker, stats.expanded_nodes, stats.expanded_bytes)?;
                let ast = crate::tree::inlines_to_ast(&items);
                let (bytes, json) = element_json(cx, cx.max_depth, &|| value_to_json(&ast))?;
                Some((bytes.max(est_tree), json))
            }
            Some("Blocks") => {
                let items = cx
                    .sblocks_fuzzy(&value)
                    .map_err(PeekError::thrown_if_failure)?;
                let stats = crate::tree::blocks_stats(&items);
                let est_tree =
                    check_ast_json_alloc(cx, tracker, stats.expanded_nodes, stats.expanded_bytes)?;
                let ast = crate::tree::blocks_to_ast(&items);
                let (bytes, json) = element_json(cx, cx.max_depth, &|| value_to_json(&ast))?;
                Some((bytes.max(est_tree), json))
            }
            _ => None,
        };
        if let Some((bytes, json)) = elements {
            tracker.account(cx, bytes)?;
            return Ok(json);
        }
        let tojson = push::raw_get_value(&metatable, "__tojson")?;
        if !matches!(tojson, Value::Nil) {
            if let Some(json) = custom_json(cx, &value, &tojson, tracker)? {
                return Ok(json);
            }
            is_object = true;
        }
    }
    let length = table.raw_len();
    // A `List` is an array also when it is empty.
    let is_list = table.metatable().is_some_and(|metatable| {
        push::metatable(cx.lua, "List").is_ok_and(|list| list == metatable)
    });
    if !is_object && (length > 0 || is_list) {
        let mut items = Vec::with_capacity(length.min(1024));
        for index in 1..=length {
            let item = push::raw_get_index(table, index)?;
            items.push(to_json(cx, &item, depth + 1, tracker).map_err(|error| {
                error
                    .with_index(index)
                    .with_retrieving("list")
                    .with_retrieving("vector")
            })?);
        }
        return Ok(Json::Array(items));
    }
    fn pair<T>(part: &str, result: Peek<T>) -> Peek<T> {
        retrieving("key-value pair", retrieving(part, result))
    }
    let mut entries: Vec<(String, Json)> = Vec::new();
    for entry in table.pairs::<Value, Value>() {
        let (key, item) = entry?;
        let key = match &key {
            Value::String(text) => text.text().into_string(),
            Value::Integer(_) | Value::Number(_) => key.to_string()?,
            other => return pair("key", Err(mismatch(cx.lua, "string", other))),
        };
        tracker.account(cx, key.len())?;
        let item = pair("value", to_json(cx, &item, depth + 1, tracker))?;
        entries.push((key, item));
    }
    entries.sort_cold_by(|a, b| a.0.cmp(&b.0));
    entries.dedup_by(|later, earlier| {
        if later.0 == earlier.0 {
            earlier.1 = std::mem::replace(&mut later.1, Json::Null);
            true
        } else {
            false
        }
    });
    Ok(Json::Object(entries))
}

/// Writes JSON text as `aeson` does while keeping output size within memory limits.
fn write(cx: &Cx, json: &Json, tracker: &EncodeTracker) -> Peek<String> {
    let mut writer = Writer {
        cx,
        out: String::new(),
        json_bytes: tracker.bytes,
        uncharged_work: 0,
    };
    writer.value(json)?;
    Ok(writer.out)
}

struct Writer<'a> {
    cx: &'a Cx<'a>,
    out: String,
    json_bytes: usize,
    uncharged_work: usize,
}

impl Writer<'_> {
    /// `value` checks the output after at most 1,024 values, so this function
    /// checks only a long text.
    fn check_long_text(&self, bytes: usize) -> Peek<()> {
        if bytes < 1024 {
            return Ok(());
        }
        self.check_can_grow(bytes)
    }

    fn check_can_grow(&self, bytes: usize) -> Peek<()> {
        let used = self.json_bytes.saturating_add(self.out.len());
        crate::tree::check_can_alloc_lua(self.cx.lua, used.saturating_add(bytes))
    }

    fn string(&mut self, text: &str) -> Peek<()> {
        let bytes = text
            .bytes()
            .map(|byte| match byte {
                b'"' | b'\\' | b'\n' | b'\r' | b'\t' => 2,
                0..0x20 => 6,
                _ => 1,
            })
            .sum::<usize>();
        self.check_long_text(bytes)?;
        write_string(&mut self.out, text);
        Ok(())
    }

    fn value(&mut self, json: &Json) -> Peek<()> {
        self.uncharged_work += 1;
        if self.uncharged_work >= 1024 {
            runtime::charge_host_work(self.cx.lua, self.uncharged_work as u64)?;
            self.uncharged_work = 0;
            self.check_can_grow(self.out.capacity() - self.out.len())?;
        }
        match json {
            Json::Null => self.out.push_str("null"),
            Json::Bool(flag) => self.out.push_str(if *flag { "true" } else { "false" }),
            Json::Number(number) => self.out.push_str(&double_text(*number)),
            Json::String(text) => self.string(text)?,
            Json::UnexpandedNumber(text) => {
                let text = scientific_text(text, false);
                self.uncharged_work += text.len();
                self.check_long_text(text.len())?;
                self.out.push_str(&text);
            }
            Json::Array(items) => {
                self.out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.out.push(',');
                    }
                    self.value(item)?;
                }
                self.out.push(']');
            }
            Json::Object(entries) => {
                self.out.push('{');
                for (index, (key, item)) in entries.iter().enumerate() {
                    if index > 0 {
                        self.out.push(',');
                    }
                    self.string(key)?;
                    self.out.push(':');
                    self.value(item)?;
                }
                self.out.push('}');
            }
        }
        Ok(())
    }
}

/// The largest power of ten that `aeson` writes with all its zeros.
const MAX_ZEROS: i64 = 1024;

/// A `Double` as `aeson` writes it. An infinite or not-a-number value becomes
/// a number near the largest `Double`, because `floatToDigits` of GHC gives
/// these digits.
fn double_text(number: f64) -> String {
    if number.is_finite() {
        return scientific_text(&weavon_ast::json::show_double(number), true);
    }
    let sign = if number < 0.0 { "-" } else { "" };
    scientific_text(&weavon_ast::join_text!(sign, "1797693134862316e293"), true)
}

/// The decimal number `text` as `aeson` writes a `Scientific`, which is an
/// integer and a power of ten. An integer value has all its digits, and each
/// other value has the `Generic` form. The power of ten comes from the text,
/// so `2.0` keeps its fraction. With `shortest`, the integer has no zeros at
/// its end, as in a `Scientific` made from a `Double`.
fn scientific_text(text: &str, shortest: bool) -> String {
    let (sign, text) = match text.strip_prefix('-') {
        Some(text) => ("-", text),
        None => ("", text),
    };
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let exponent = exponent.parse().unwrap_or(if exponent.starts_with('-') {
        i32::MIN
    } else {
        i32::MAX
    });
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = weavon_ast::join_text!(whole, fraction);
    let digits = digits.trim_start_matches('0');
    let power = i64::from(exponent) - fraction.len() as i64;
    let point = power + digits.len() as i64;
    let digits = digits.trim_end_matches('0');
    let zeros = point - digits.len() as i64;
    let is_integer = (0..=MAX_ZEROS).contains(if shortest { &zeros } else { &power });
    if digits.is_empty() {
        return if is_integer || shortest { "0" } else { "0.0" }.into();
    }
    if is_integer {
        let zeros = "0".repeat(usize::try_from(zeros).unwrap_or(0));
        return format!("{sign}{digits}{zeros}");
    }
    let body = if !(0..=7).contains(&point) {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { "0" } else { rest };
        format!("{}.{}e{}", first, rest, point - 1)
    } else {
        let whole = usize::try_from(point).unwrap_or(0);
        let digits = format!("{digits:0<whole$}");
        let (whole, fraction) = digits.split_at(whole);
        let whole = if whole.is_empty() { "0" } else { whole };
        let fraction = if fraction.is_empty() { "0" } else { fraction };
        weavon_ast::join_text!(whole, ".", fraction)
    };
    weavon_ast::join_text!(sign, body)
}

/// Fast check for whether `text` can possibly decode as a Pandoc AST JSON
/// value (`Inline`, `Block`, `Pandoc`, `Vec<Inline>`, or `Vec<Block>`).
fn may_be_typed_json(text: &str) -> bool {
    let bytes = text.as_bytes();
    let skip_ws = |mut i: usize| {
        while matches!(bytes.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            i += 1;
        }
        i
    };
    let i = skip_ws(0);
    match bytes.get(i) {
        Some(b'{') => matches!(bytes.get(skip_ws(i + 1)), Some(b'"')),
        Some(b'[') => {
            let j = skip_ws(i + 1);
            match bytes.get(j) {
                Some(b']') => true,
                Some(b'{') => matches!(bytes.get(skip_ws(j + 1)), Some(b'"')),
                _ => false,
            }
        }
        _ => false,
    }
}

enum Typed {
    Inline(Inline),
    Block(Block),
    Pandoc(Pandoc),
    Inlines(Vec<Inline>),
    Blocks(Vec<Block>),
}

/// Tries the document types in the order of Pandoc.
fn decode_typed(cx: &Cx, text: &str) -> Peek<Option<Value>> {
    let lua = cx.lua;
    let limit = json_depth(cx.max_depth);
    let first = text.trim_start().as_bytes().first().copied();
    let typed = crate::bridge::on_enough_stack(cx.max_depth, || {
        if first == Some(b'{') {
            value_from_json_with_limit(text, limit)
                .map(Typed::Inline)
                .or_else(|_| value_from_json_with_limit(text, limit).map(Typed::Block))
                .or_else(|_| value_from_json_with_limit(text, limit).map(Typed::Pandoc))
                .ok()
        } else if first == Some(b'[') {
            value_from_json_with_limit(text, limit)
                .map(Typed::Inlines)
                .or_else(|_| value_from_json_with_limit(text, limit).map(Typed::Blocks))
                .ok()
        } else {
            None
        }
    })?;
    Ok(match typed {
        Some(Typed::Inline(inline)) => Some(push::inline(lua, &inline)?),
        Some(Typed::Block(block)) => Some(push::block(lua, &block)?),
        Some(Typed::Pandoc(doc)) => Some(push::pandoc(lua, &doc)?),
        Some(Typed::Inlines(inlines)) => Some(push::inlines(lua, &inlines)?),
        Some(Typed::Blocks(blocks)) => Some(push::blocks(lua, &blocks)?),
        None => None,
    })
}

/// As in `aeson`, the first of two equal keys wins.
fn parsed_json(value: JsonValue, number: fn(&str) -> Json) -> Json {
    match value.kind() {
        JsonKind::Null => Json::Null,
        JsonKind::Bool(flag) => Json::Bool(flag),
        JsonKind::Number(text) => number(text),
        JsonKind::String(text) => Json::String(text.into()),
        JsonKind::Array => {
            let mut items = Vec::with_capacity(value.len());
            items.extend(value.items().map(|item| parsed_json(item, number)));
            Json::Array(items)
        }
        JsonKind::Object => {
            let mut entries: Vec<(String, Json)> = Vec::with_capacity(value.len());
            entries.extend(
                value
                    .entries()
                    .map(|(key, item)| (key.into(), parsed_json(item, number))),
            );
            entries.sort_cold_by(|a, b| a.0.cmp(&b.0));
            entries.dedup_by(|later, earlier| later.0 == earlier.0);
            Json::Object(entries)
        }
    }
}
