//! Conversion of Lua values to values of the document model.
//!
//! The functions are a port of the peekers of `hslua-marshalling` 2.3.2 and
//! `pandoc-lua-marshal` 0.3.2.1 (both MIT). Each function gives the error
//! text of its Haskell original, because a script can see that text.

mod budget;
mod document_values;

pub(crate) use crate::object::ActiveObjects;
pub(crate) use budget::Budget;
pub use budget::{AST_BYTE_LIMIT_MESSAGE, AST_NODE_LIMIT_MESSAGE};

use mlua::{Lua, Table, Value};
use weavon_ast::{Block, Inline, OrderedMap, SortColdFn as _, Text};

use crate::push;
use crate::runtime;
use crate::tree::{Definition, Field, Kind, Node, check_materialize_ast, list_stats, to_ast};

#[derive(Debug, Clone, PartialEq)]
enum PeekErrorKind {
    /// The value has the wrong form. A caller can try a different form, and
    /// each caller adds its context to the message.
    Failure {
        /// The message.
        message: String,
        /// The contexts, innermost first.
        context: Vec<String>,
    },
    /// A Lua `PandocError` userdata error. No caller tries a different form or adds a context.
    Thrown(String),
    /// A plain Lua string error that is final (no caller tries a different form or adds a context),
    /// such as unknown or read-only property errors in `__newindex`.
    StringError(String),
    /// Lua gives a memory error as a string (`luaD_seterrorobj` in `ldo.c`).
    /// So this error is not a `PandocError`.
    Memory(String),
    /// A fatal OS/process error that stops the program with exit code 1 even inside `pcall`.
    Fatal(String),
}

/// Why a Lua value did not convert (boxed so `Peek<T>` stays compact on stack).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PeekError(Box<PeekErrorKind>);

/// The result of a conversion.
pub(crate) type Peek<T> = Result<T, PeekError>;

impl PeekError {
    /// Makes a final Lua `PandocError` error.
    #[cold]
    #[inline(never)]
    pub(crate) fn throw(message: String) -> Self {
        PeekError(Box::new(PeekErrorKind::Thrown(message)))
    }

    /// Makes a final plain Lua string error.
    #[cold]
    #[inline(never)]
    pub(crate) fn string_error(message: String) -> Self {
        PeekError(Box::new(PeekErrorKind::StringError(message)))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn memory(message: String) -> Self {
        PeekError(Box::new(PeekErrorKind::Memory(message)))
    }

    /// Makes a fatal error that stops the script with exit code 1.
    #[cold]
    #[inline(never)]
    pub(crate) fn fatal(message: String) -> Self {
        PeekError(Box::new(PeekErrorKind::Fatal(message)))
    }

    /// Returns `true` when this error is a fatal process/OS failure (exit code 1).
    pub(crate) fn is_fatal(&self) -> bool {
        matches!(self.0.as_ref(), PeekErrorKind::Fatal(_))
    }

    /// Returns `true` when this error is raised as a `PandocError` userdata in Lua.
    pub(crate) fn is_pandoc_error(&self) -> bool {
        matches!(
            self.0.as_ref(),
            PeekErrorKind::Thrown(_) | PeekErrorKind::Fatal(_)
        )
    }

    /// Converts this error into the Lua error value (`PandocError` userdata or string).
    #[cold]
    #[inline(never)]
    pub(crate) fn to_lua_value(&self, lua: &Lua) -> Peek<Value> {
        let text = lua.create_string(self.text())?;
        if self.is_pandoc_error() {
            crate::typed::new_host(lua, crate::log::LuaError(text))
        } else {
            Ok(Value::String(text))
        }
    }

    /// Makes a failure with no context.
    pub(crate) fn failure(message: impl Into<String>) -> Self {
        Self::failure_string(message.into())
    }

    #[cold]
    #[inline(never)]
    fn failure_string(message: String) -> Self {
        PeekError(Box::new(PeekErrorKind::Failure {
            message,
            context: Vec::new(),
        }))
    }

    /// Makes a failure with explicit context frames.
    #[cold]
    #[inline(never)]
    pub(crate) fn failure_with_context(message: String, context: Vec<String>) -> Self {
        PeekError(Box::new(PeekErrorKind::Failure { message, context }))
    }

    /// Returns `true` when this error is a recoverable `Failure`.
    pub(crate) fn is_failure(&self) -> bool {
        matches!(self.0.as_ref(), PeekErrorKind::Failure { .. })
    }

    pub(crate) fn failure_message(&self) -> Option<&str> {
        match self.0.as_ref() {
            PeekErrorKind::Failure { message, .. } => Some(message),
            _ => None,
        }
    }

    /// Pops the outermost context frame if this error is a `Failure`.
    #[cold]
    #[inline(never)]
    pub(crate) fn pop_context(mut self) -> Self {
        if let PeekErrorKind::Failure { context, .. } = self.0.as_mut() {
            context.pop();
        }
        self
    }

    /// Returns the text that Lua code sees.
    #[cold]
    #[inline(never)]
    pub(crate) fn text(&self) -> String {
        match self.0.as_ref() {
            PeekErrorKind::Thrown(message)
            | PeekErrorKind::StringError(message)
            | PeekErrorKind::Memory(message)
            | PeekErrorKind::Fatal(message) => message.clone(),
            PeekErrorKind::Failure { message, context } => {
                let mut text = message.clone();
                for item in context {
                    text.push_str("\n\twhile ");
                    text.push_str(item);
                }
                text
            }
        }
    }

    /// Makes the error final: no caller adds a context after this.
    #[cold]
    #[inline(never)]
    pub(crate) fn thrown(self) -> Self {
        Self::throw(self.text())
    }

    pub(crate) fn thrown_if_failure(self) -> Self {
        if self.is_failure() {
            self.thrown()
        } else {
            self
        }
    }

    /// Appends one context line to a failure.
    #[cold]
    #[inline(never)]
    pub(crate) fn with_context(mut self, line: String) -> Self {
        if let PeekErrorKind::Failure { context, .. } = self.0.as_mut() {
            context.push(line);
        }
        self
    }

    /// Appends `retrieving WHAT` to a failure.
    #[cold]
    #[inline(never)]
    pub(crate) fn with_retrieving(self, what: &str) -> Self {
        self.with_context(weavon_ast::join_text!("retrieving ", what))
    }

    /// Appends function argument and function contexts to a failure.
    #[cold]
    #[inline(never)]
    pub(crate) fn with_argument(mut self, parameter: &str, function: &str) -> Self {
        if let PeekErrorKind::Failure { context, .. } = self.0.as_mut() {
            context.push(say!("retrieving function argument {}", parameter));
            context.push(say!("retrieving arguments for function {}", function));
        }
        self
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn with_index(self, index: usize) -> Self {
        self.with_context(say!("retrieving index {}", index))
    }

    #[cold]
    #[inline(never)]
    fn with_raw_field(self, name: &str) -> Self {
        self.with_context(say!("retrieving raw field '{}'", name))
    }

    #[cold]
    #[inline(never)]
    fn with_raw_index(self, index: usize) -> Self {
        self.with_context(say!("retrieving raw index '{}'", index))
    }
}

impl From<mlua::Error> for PeekError {
    #[cold]
    #[inline(never)]
    fn from(error: mlua::Error) -> Self {
        match error {
            mlua::Error::MemoryError(msg) => Self::memory(msg),
            other => Self::throw(runtime::message(&other)),
        }
    }
}

impl From<PeekError> for mlua::Error {
    #[cold]
    #[inline(never)]
    fn from(error: PeekError) -> Self {
        match *error.0 {
            PeekErrorKind::Memory(message) => Self::MemoryError(message),
            _ => Self::RuntimeError(error.text()),
        }
    }
}

/// Adds the context `retrieving WHAT` to a failure.
pub(crate) fn retrieving<T>(what: &str, result: Peek<T>) -> Peek<T> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => Err(error.with_retrieving(what)),
    }
}

/// Returns `first` when it converts, and the result of `second` when it
/// fails. A Lua error ends the search.
fn or_else<T>(first: Peek<T>, second: impl FnOnce() -> Peek<T>) -> Peek<T> {
    match first {
        Err(error) if error.is_failure() => second(),
        other => other,
    }
}

#[cold]
#[inline(never)]
fn all_choices_error(error: PeekError) -> PeekError {
    if error.is_failure() {
        PeekError::failure("all choices failed")
    } else {
        error
    }
}

/// Replaces the failure of the last form of a `choice` list with the
/// failure that `choice` of `hslua-marshalling` gives.
pub(crate) fn all_choices<T>(result: Peek<T>) -> Peek<T> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => Err(all_choices_error(error)),
    }
}

/// Converts a failure to `None`. A Lua error stays an error.
fn optional<T>(result: Peek<T>) -> Peek<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_failure() => Ok(None),
        Err(thrown) => Err(thrown),
    }
}

/// The value that stands for a function argument that the caller did not
/// give. Lua has no value of this kind; a light userdata value with a null
/// pointer never comes from a script.
pub(crate) const NONE: &Value = &Value::LightUserData(mlua::LightUserData(std::ptr::null_mut()));

/// Returns argument `index` (from 0), or [`NONE`].
#[inline(never)]
pub(crate) fn argument(arguments: &[Value], index: usize) -> &Value {
    arguments.get(index).unwrap_or(NONE)
}

/// Returns `true` for [`NONE`].
pub(crate) fn is_none(value: &Value) -> bool {
    matches!(value, Value::LightUserData(data) if data.0.is_null())
}

/// Returns `true` for `nil` and for an argument that was not given.
pub(crate) fn is_none_or_nil(value: &Value) -> bool {
    value.is_nil() || is_none(value)
}

/// Returns the name of the Lua type of a value as `lua_typename` gives it.
pub(crate) fn lua_type_name(value: &Value) -> &'static str {
    match value {
        _ if is_none(value) => "no value",
        Value::Nil => "nil",
        Value::Boolean(_) => "boolean",
        Value::Integer(_) | Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Table(_) => "table",
        Value::Function(_) => "function",
        Value::Thread(_) => "thread",
        _ => "userdata",
    }
}

/// Returns the name of the Lua type as the Haskell type `Type` shows it.
fn haskell_type_name(value: &Value) -> &'static str {
    match value {
        _ if is_none(value) => "TypeNone",
        Value::Nil => "TypeNil",
        Value::Boolean(_) => "TypeBoolean",
        Value::LightUserData(_) => "TypeLightUserdata",
        Value::Integer(_) | Value::Number(_) => "TypeNumber",
        Value::String(_) => "TypeString",
        Value::Table(_) => "TypeTable",
        Value::Function(_) => "TypeFunction",
        Value::Thread(_) => "TypeThread",
        _ => "TypeUserdata",
    }
}

/// Returns the field `__name` of the metatable of a table, when it is a
/// string.
pub(crate) fn metatable_name(table: &Table) -> Option<String> {
    let metatable = table.metatable()?;
    match push::raw_get_value(&metatable, "__name") {
        Ok(Value::String(name)) => Some((name.text()).into_string()),
        _ => None,
    }
}

/// Returns the type of a value for a message: the `__name` of its
/// metatable, or the name of its Lua type.
#[cold]
#[inline(never)]
pub(crate) fn described_type(lua: &Lua, value: &Value) -> String {
    match value {
        Value::Table(table) => metatable_name(table).unwrap_or_else(|| "table".to_string()),
        Value::UserData(_) => crate::typed::type_name(lua, value)
            .map(str::to_owned)
            .or_else(|| crate::bridge::metatable_name(lua, value))
            .unwrap_or_else(|| "userdata".to_owned()),
        other => lua_type_name(other).to_string(),
    }
}

/// Makes the failure `EXPECTED expected, got TYPE`.
#[cold]
#[inline(never)]
pub(crate) fn mismatch(lua: &Lua, expected: &str, value: &Value) -> PeekError {
    PeekError::failure(say!(
        "{} expected, got {}",
        expected,
        described_type(lua, value)
    ))
}

/// The state that each conversion needs.
#[derive(Clone, Copy)]
pub(crate) struct Cx<'a> {
    /// The Lua state.
    pub(crate) lua: &'a Lua,
    /// The largest nesting depth of a document value.
    pub(crate) max_depth: usize,
}

/// The text of bytes as Pandoc decodes a Lua string: a valid UTF-8 sequence
/// gives its character, and each other byte gives one U+FFFD. (The
/// conversion of the Rust library gives one U+FFFD for each maximal
/// invalid part: `"\xE2\xA0"` gives one, Pandoc two.)
pub(crate) fn text_from_bytes(bytes: &[u8]) -> Text {
    if let Ok(valid) = std::str::from_utf8(bytes) {
        return weavon_core::shared::text_from(valid);
    }
    let mut text = String::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                text.push_str(valid);
                return weavon_core::shared::text_owned(text);
            }
            Err(error) => {
                let valid = rest.get(..error.valid_up_to()).unwrap_or_default();
                let invalid = rest.get(error.valid_up_to()..).unwrap_or_default();
                text.push_str(std::str::from_utf8(valid).unwrap_or_default());
                let count = error.error_len().unwrap_or(invalid.len());
                text.extend(std::iter::repeat_n('\u{FFFD}', count));
                rest = invalid.get(count..).unwrap_or_default();
            }
        }
    }
}

/// The text of a Lua string, with the decoder of Pandoc.
pub(crate) trait LuaText {
    /// See [`text_from_bytes`].
    fn text(&self) -> Text;
}

impl LuaText for mlua::LuaString {
    fn text(&self) -> Text {
        text_from_bytes(&self.as_bytes())
    }
}

/// Returns the position of a key from [`push::set_ordered`].
#[inline(never)]
fn key_position(positions: &Value, key: &Value) -> Peek<usize> {
    let position = match positions {
        Value::Table(positions) => push::raw_get_value_key(positions, key)?,
        _ => Value::Nil,
    };
    Ok(match position {
        Value::Integer(position) => usize::try_from(position).unwrap_or(usize::MAX),
        _ => usize::MAX,
    })
}

impl<'a> Cx<'a> {
    /// Reads a string. Lua converts a number to a string, as `lua_tolstring`
    /// does.
    pub(crate) fn text(&self, value: &Value) -> Peek<Text> {
        match value {
            Value::String(text) => self.lua_text(text),
            _ => self.lua_text(&self.bytes(value)?),
        }
    }

    pub(crate) fn bytes(&self, value: &Value) -> Peek<mlua::LuaString> {
        self.lua
            .coerce_string(value.clone())?
            .ok_or_else(|| mismatch(self.lua, "string", value))
    }

    fn lua_text(&self, text: &mlua::LuaString) -> Peek<Text> {
        let bytes = text.as_bytes();
        self.charge(1, bytes.len())?;
        if let Ok(valid) = std::str::from_utf8(&bytes) {
            return Ok(weavon_core::shared::text_from(valid));
        }
        self.charge(0, bytes.len().saturating_mul(2))?;
        Ok(text_from_bytes(&bytes))
    }

    /// Reads an integer: a Lua number with an integer value, or a string in
    /// the form that the Haskell function `read` accepts.
    pub(crate) fn integral(&self, value: &Value) -> Peek<i64> {
        let found = match value {
            Value::Integer(number) => Some(*number),
            Value::Number(number) => float_to_integer(*number),
            Value::String(text) => read_integer(&self.lua_text(text)?),
            _ => None,
        };
        found.ok_or_else(|| mismatch(self.lua, "Integral", value))
    }

    /// Reads a floating-point number.
    pub(crate) fn real_float(&self, value: &Value) -> Peek<f64> {
        let found = match value {
            Value::Integer(number) => Some(*number as f64),
            Value::Number(number) => Some(*number),
            Value::String(text) => read_double(&self.lua_text(text)?),
            _ => None,
        };
        found.ok_or_else(|| mismatch(self.lua, "RealFloat", value))
    }

    #[inline(never)]
    fn for_each_list_item(&self, value: &Value, visit: &mut dyn VisitValue) -> Peek<()> {
        let mut read = || {
            let Value::Table(table) = value else {
                return Err(mismatch(self.lua, "table", value));
            };
            let length = table.raw_len();
            self.charge(length, 0)?;
            for index in 1..=length {
                let element = push::raw_get_index(table, index)?;
                visit
                    .visit(&element)
                    .map_err(|error| error.with_index(index))?;
            }
            Ok(())
        };
        retrieving("list", read())
    }

    /// Reads a list: a table whose items are at the indices 1 to its raw
    /// length.
    #[inline(never)]
    pub(crate) fn list<T>(
        &self,
        value: &Value,
        item: fn(&Cx<'a>, &Value) -> Peek<T>,
    ) -> Peek<Vec<T>> {
        let mut items = Vec::new();
        let mut visitor = |element: &Value| {
            items.push(item(self, element)?);
            Ok(())
        };
        self.for_each_list_item(value, &mut visitor)?;
        Ok(items)
    }

    /// Reads a list with a function that keeps a state.
    #[inline(never)]
    pub(crate) fn list_with<T>(
        &self,
        value: &Value,
        item: &mut dyn FnMut(&Value) -> Peek<T>,
    ) -> Peek<Vec<T>> {
        let mut items = Vec::new();
        let mut visitor = |element: &Value| {
            items.push(item(element)?);
            Ok(())
        };
        self.for_each_list_item(value, &mut visitor)?;
        Ok(items)
    }

    /// Returns the table of a value, or the Lua error of a raw access to a
    /// value that is not a table.
    #[inline(never)]
    fn raw_table<'v>(&self, value: &'v Value) -> Peek<&'v Table> {
        match value {
            Value::Table(table) => Ok(table),
            other => Err(mismatch(self.lua, "table", other).thrown()),
        }
    }

    #[inline(never)]
    fn raw_pair(&self, value: &Value) -> Peek<(Value, Value)> {
        let table = self.raw_table(value)?;
        Ok((
            push::raw_get_index(table, 1)?,
            push::raw_get_index(table, 2)?,
        ))
    }

    fn pair<A, B>(
        &self,
        value: &Value,
        first: impl Fn(&Value) -> Peek<A>,
        second: impl Fn(&Value) -> Peek<B>,
    ) -> Peek<(A, B)> {
        let (a, b) = self.raw_pair(value)?;
        Ok((first(&a)?, second(&b)?))
    }

    #[inline(never)]
    fn raw_field(&self, value: &Value, name: &str) -> Peek<Value> {
        let table = self.raw_table(value)?;
        push::raw_get_value(table, name)
    }

    fn table_field<T>(
        &self,
        value: &Value,
        name: &str,
        read: impl Fn(&Value) -> Peek<T>,
    ) -> Peek<T> {
        let item = self.raw_field(value, name)?;
        read(&item).map_err(|error| error.with_raw_field(name))
    }

    fn index<T>(&self, table: &Table, index: usize, read: impl Fn(&Value) -> Peek<T>) -> Peek<T> {
        let item = push::raw_get_index(table, index)?;
        read(&item).map_err(|error| error.with_raw_index(index))
    }

    #[inline(never)]
    fn for_each_pair(&self, value: &Value, visit: &mut dyn VisitPair) -> Peek<()> {
        let Value::Table(table) = value else {
            return Err(mismatch(self.lua, "table", value));
        };
        for pair in table.pairs::<Value, Value>() {
            self.charge(1, 0)?;
            let (k, v) = pair?;
            retrieving("key-value pair", visit.visit(&k, &v))?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn text_pairs(&self, value: &Value) -> Peek<Vec<(Text, Text)>> {
        let mut pairs = Vec::new();
        let mut visitor = |k: &Value, v: &Value| {
            let k = retrieving("key", self.text(k))?;
            let v = retrieving("value", self.text(v))?;
            pairs.push((k, v));
            Ok(())
        };
        self.for_each_pair(value, &mut visitor)?;
        Ok(pairs)
    }

    /// Reads the pairs of a table in a fixed order: first each key with a
    /// position from [`push::set_ordered`], then the other keys in the order
    /// of `K`.
    pub(crate) fn ordered_pairs<K: Ord, V>(
        &self,
        value: &Value,
        mut key: impl FnMut(&Value) -> Peek<K>,
        mut item: impl FnMut(&Value) -> Peek<V>,
    ) -> Peek<impl Iterator<Item = (K, V)>> {
        let all_positions = push::registry_table(self.lua, push::KEY_POSITIONS)?;
        let positions = push::raw_get_value_key(&all_positions, value)?;
        let mut entries = Vec::new();
        let mut visitor = |k: &Value, v: &Value| {
            let position = key_position(&positions, k)?;
            let k = retrieving("key", key(k))?;
            let v = retrieving("value", item(v))?;
            entries.push(((position, k), v));
            Ok(())
        };
        self.for_each_pair(value, &mut visitor)?;
        entries.sort_cold_fn(|(a, _), (b, _)| a.cmp(b));
        Ok(entries.into_iter().map(|((_, k), v)| (k, v)))
    }

    fn map<V>(&self, value: &Value, item: impl FnMut(&Value) -> Peek<V>) -> Peek<OrderedMap<V>> {
        let pairs = self.ordered_pairs(value, |key| self.text(key), item);
        retrieving("Map", pairs).map(OrderedMap::from_iter)
    }

    /// Reads a shared `Inline` object (`O(1)` when unmodified).
    pub(crate) fn sinline(&self, value: &Value) -> Peek<Node> {
        let _scope = self.begin_conversion();
        self.object("Inline", value)
    }

    /// Reads a shared `Block` object (`O(1)` when unmodified).
    pub(crate) fn sblock(&self, value: &Value) -> Peek<Node> {
        let _scope = self.begin_conversion();
        self.object("Block", value)
    }

    /// Converts a table with its metamethod `name`. The result is `None` when
    /// the table has no such function, or when the function fails.
    fn metamethod(&self, name: &str, value: &Value) -> Peek<Option<Value>> {
        let Value::Table(table) = value else {
            return Ok(None);
        };
        let Some(metatable) = table.metatable() else {
            return Ok(None);
        };
        let Value::Function(function) = push::raw_get_value(&metatable, name)? else {
            return Ok(None);
        };
        let result = push::call(&function, vec![value.clone()]);
        runtime::check_stopped(self.lua)?;
        self.check_budget()?;
        Ok(result.ok())
    }

    fn sinline_metamethod(&self, value: &Value) -> Option<Peek<Node>> {
        let result = self.metamethod("__toinline", value).transpose()?;
        Some(result.and_then(|result| self.sinline(&result)))
    }

    fn sblock_metamethod(&self, value: &Value) -> Option<Peek<Node>> {
        let result = self.metamethod("__toblock", value).transpose()?;
        Some(result.and_then(|result| self.sblock(&result)))
    }

    /// Reads a value that can stand for one shared inline.
    pub(crate) fn sinline_fuzzy(&self, value: &Value) -> Peek<Node> {
        let read = || match value {
            Value::String(text) => {
                self.charge(1, 0)?;
                self.str(self.lua_text(text)?)
            }
            Value::Table(_) => match self.sinline_metamethod(value) {
                Some(inline) => or_else(inline, || self.sinline(value)),
                None => self.sinline(value),
            },
            Value::UserData(_) => or_else(self.sinline(value), || {
                Err(PeekError::failure(cold!(
                    "object has no __toinline metamethod"
                )))
            }),
            _ => Err(mismatch(self.lua, "Inline-ish", value)),
        };
        retrieving("Inline", read())
    }

    /// Reads a value that can stand for a list of shared inlines.
    pub(crate) fn sinlines_fuzzy(&self, value: &Value) -> Peek<Vec<Node>> {
        let _scope = self.begin_conversion();
        let items = match value {
            Value::String(text) => self.text_to_sinlines(&self.lua_text(text)?)?,
            Value::Table(_) => match self.sinline_metamethod(value) {
                Some(Ok(inline)) => vec![inline],
                Some(Err(error)) if !error.is_failure() => return Err(error),
                _ => self.list(value, Cx::sinline_fuzzy)?,
            },
            Value::UserData(_) => self.sinline_fuzzy(value).map(|x| vec![x])?,
            _ => {
                return Err(mismatch(
                    self.lua,
                    cold!("Inline, list of Inlines, or string"),
                    value,
                ));
            }
        };
        self.check_stats(list_stats(&items))?;
        Ok(items)
    }

    /// Reads a value that can stand for a list of `weavon_ast::Inline`.
    pub(crate) fn inlines_fuzzy(&self, value: &Value) -> Peek<Vec<Inline>> {
        let items = self.sinlines_fuzzy(value)?;
        check_materialize_ast(self.lua, list_stats(&items))?;
        Ok(to_ast(&items))
    }

    /// Reads a value that can stand for one shared block.
    pub(crate) fn sblock_fuzzy(&self, value: &Value) -> Peek<Node> {
        let _scope = self.begin_conversion();
        let plain = || {
            self.charge(1, 0)?;
            let inlines = self.sinlines_fuzzy(value)?;
            Node::new(self, Kind::Plain, [Field::Inlines(inlines)])
        };
        let result = match value {
            Value::UserData(_) => or_else(self.sblock(value), plain),
            Value::Table(_) => match self.sblock_metamethod(value) {
                Some(block) => or_else(block, plain),
                None => plain(),
            },
            _ => plain(),
        };
        or_else(result, || {
            Err(mismatch(self.lua, "Block or list of Inlines", value))
        })
    }

    /// Reads a value that can stand for a list of shared blocks.
    pub(crate) fn sblocks_fuzzy(&self, value: &Value) -> Peek<Vec<Node>> {
        let _scope = self.begin_conversion();
        let one = || self.sblock_fuzzy(value).map(|x| vec![x]);
        let result = match self.sblock_metamethod(value) {
            Some(Ok(block)) => Ok(vec![block]),
            Some(Err(error)) if !error.is_failure() => Err(error),
            _ if value.is_table() => or_else(self.list(value, Cx::sblock_fuzzy), one),
            _ => one(),
        };
        let items = or_else(result, || {
            Err(mismatch(
                self.lua,
                cold!("Block, list of Blocks, or compatible element"),
                value,
            ))
        })?;
        self.check_stats(list_stats(&items))?;
        Ok(items)
    }

    /// Reads a value that can stand for a list of `weavon_ast::Block`.
    pub(crate) fn blocks_fuzzy(&self, value: &Value) -> Peek<Vec<Block>> {
        let items = self.sblocks_fuzzy(value)?;
        check_materialize_ast(self.lua, list_stats(&items))?;
        Ok(to_ast(&items))
    }

    /// Reads the list items of a bullet list or an ordered list (shared form).
    pub(crate) fn sitems_fuzzy(&self, value: &Value) -> Peek<Vec<Vec<Node>>> {
        let _scope = self.begin_conversion();
        or_else(self.list(value, Cx::sblocks_fuzzy), || {
            self.sblocks_fuzzy(value).map(|x| vec![x])
        })
    }

    /// Reads one item of a definition list (shared form).
    pub(crate) fn sdefinition_item(&self, value: &Value) -> Peek<Definition> {
        self.pair(
            value,
            |term| self.sinlines_fuzzy(term),
            |definitions| all_choices(self.sitems_fuzzy(definitions)),
        )
    }
}

#[cold]
#[inline(never)]
fn could_not_read(text: &str) -> PeekError {
    PeekError::failure(say!("Could not read: {}", text))
}

/// Returns the message of the error for a value that is nested too deep.
#[cold]
#[inline(never)]
pub(crate) fn depth_message(max_depth: usize) -> String {
    say!(
        "the value is nested deeper than the limit of {} levels",
        max_depth
    )
}

/// Converts a float with an integer value to that integer, as
/// `lua_tointeger` does.
fn float_to_integer(number: f64) -> Option<i64> {
    let in_range = (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&number);
    (number.fract() == 0.0 && in_range).then_some(number as i64)
}

/// Reads an integer as the Haskell function `read` does for `Int`: white
/// space and parentheses around the number, a minus sign with optional
/// white space after it, and decimal, hexadecimal (`0x`)
/// or octal (`0o`) digits. A number that is too large wraps around.
fn read_integer(text: &str) -> Option<i64> {
    let mut text = text.trim_matches(|c: char| c.is_whitespace());
    // `read` accepts parentheses around the number.
    while let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        text = inner.trim_matches(|c: char| c.is_whitespace());
    }
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start_matches(|c: char| c.is_whitespace())),
        None => (false, text),
    };
    let (radix, digits) = if let Some(rest) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        (16, rest)
    } else if let Some(rest) = digits
        .strip_prefix("0o")
        .or_else(|| digits.strip_prefix("0O"))
    {
        (8, rest)
    } else {
        (10, digits)
    };
    if digits.is_empty() {
        return None;
    }
    let mut number: i64 = 0;
    for c in digits.chars() {
        let digit = c.to_digit(radix)?;
        number = number
            .wrapping_mul(i64::from(radix))
            .wrapping_add(i64::from(digit));
    }
    Some(if negative {
        number.wrapping_neg()
    } else {
        number
    })
}

/// Reads a number as the Haskell function `read` does for `Double`.
fn read_double(text: &str) -> Option<f64> {
    let text = text.trim_matches(|c: char| c.is_whitespace());
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    match unsigned {
        "NaN" => return Some(f64::NAN),
        "Infinity" => {
            return Some(if text.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            });
        }
        _ => {}
    }
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (unsigned, None),
    };
    let all_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let mantissa_ok = match mantissa.split_once('.') {
        Some((whole, fraction)) => all_digits(whole) && all_digits(fraction),
        None => all_digits(mantissa),
    };
    let exponent_ok = exponent.is_none_or(|part| {
        all_digits(
            part.strip_prefix('-')
                .or_else(|| part.strip_prefix('+'))
                .unwrap_or(part),
        )
    });
    if !(mantissa_ok && exponent_ok) {
        return None;
    }
    text.parse().ok()
}

impl Cx<'_> {
    fn str(&self, text: Text) -> Peek<Node> {
        Node::new(self, Kind::Str, [Field::Text(text)])
    }

    /// Splits text into words. A run of spaces, tabs, carriage returns, and
    /// newlines becomes a `SoftBreak` if it contains a line end, or a `Space`.
    fn text_to_sinlines(&self, text: &str) -> Peek<Vec<Node>> {
        let is_space = |c: char| matches!(c, ' ' | '\r' | '\n' | '\t');
        let mut inlines = Vec::new();
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let in_space = is_space(first);
            let end = rest
                .find(|c: char| is_space(c) != in_space)
                .unwrap_or(rest.len());
            let (run, tail) = rest.split_at(end);
            self.charge(1, 0)?;
            inlines.push(if !in_space {
                self.charge(1, run.len())?;
                self.str(weavon_core::shared::text_from(run))?
            } else if run.contains(['\r', '\n']) {
                Node::new(self, Kind::SoftBreak, [])?
            } else {
                Node::new(self, Kind::Space, [])?
            });
            rest = tail;
        }
        Ok(inlines)
    }
}

trait VisitValue {
    fn visit(&mut self, value: &Value) -> Peek<()>;
}

impl<F: FnMut(&Value) -> Peek<()>> VisitValue for F {
    fn visit(&mut self, value: &Value) -> Peek<()> {
        self(value)
    }
}

trait VisitPair {
    fn visit(&mut self, key: &Value, value: &Value) -> Peek<()>;
}

impl<F: FnMut(&Value, &Value) -> Peek<()>> VisitPair for F {
    fn visit(&mut self, key: &Value, value: &Value) -> Peek<()> {
        self(key, value)
    }
}
