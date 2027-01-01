//! `PANDOC_READER_OPTIONS` and `PANDOC_WRITER_OPTIONS`: the options of the
//! conversion that a filter can read, made from the options of `weavon-core`
//! (oracle matrix `tests/replay/options-expected.txt`).

mod access;

use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Lua, Value};
use weavon_ast::slicing::CellExt as _;
use weavon_core::{ReaderOptions, Text, WriterOptions};
use weavon_templates::Val;

use crate::construct::Call;
use crate::peek::{Cx, LuaText as _, Peek, PeekError, mismatch, retrieving};
use crate::push;
use crate::typed::{ensure_cache, host, new_named_host};
use access::{Parts, library_default_abbreviations, push_context, unknown_property};

/// The reader options of the command line of Pandoc for the input format
/// `format`: the default extensions of the format and 72 columns (the
/// library default of Pandoc is 80).
pub(crate) fn default_reader_options(format: &str) -> ReaderOptions {
    let mut options = ReaderOptions::default();
    options.extensions = crate::formats::default_extensions_of(format);
    options.columns = 72;
    options
}

/// The writer options of Pandoc for the output format `format` and a
/// conversion from the standard input to the standard output.
pub(crate) fn default_writer_options(format: &str) -> WriterOptions {
    default_writer_options_inner(format, true)
}

/// Like [`default_writer_options`], without reading the host working directory
/// into `variables.curdir`.
pub(crate) fn default_writer_options_sandboxed(format: &str) -> WriterOptions {
    default_writer_options_inner(format, false)
}

fn default_writer_options_inner(format: &str, include_curdir: bool) -> WriterOptions {
    let mut options = WriterOptions::default();
    options.extensions = crate::formats::default_extensions_of(format);
    options.number_offset = Vec::new();
    let text = |value: &str| Val::from(weavon_layout::literal(value));
    if include_curdir {
        let current = std::env::current_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        options.variables.insert("curdir", text(&current));
    }
    options.variables.insert("outputfile", text("-"));
    options
        .variables
        .insert("pandoc-version", text(weavon_core::PANDOC_VERSION));
    options
        .variables
        .insert("sourcefile", Val::List(vec![text("-")]));
    options
}

/// The options of a reader or of a writer.
#[derive(Clone)]
enum Options {
    Reader(Box<ReaderOptions>),
    Writer(Box<WriterOptions>),
}

const READER: &str = "ReaderOptions";
const READ_ONLY: &str = "ReaderOptions (read-only)";
const WRITER: &str = "WriterOptions";

struct LuaOptions {
    parts: Parts,
    is_read_only: bool,
    /// The names of the fields that Lua assigned, in the order of assignment.
    /// Their values stay in the cache table of the object until a function
    /// uses the object.
    assigned: RefCell<Vec<Text>>,
}

fn new_options(
    lua: &Lua,
    name: &'static str,
    options: Options,
    extensions: Option<&[Text]>,
) -> Peek<Value> {
    let object = LuaOptions {
        parts: Parts {
            options,
            extensions: extensions.map(<[Text]>::to_vec),
        },
        is_read_only: name == READ_ONLY,
        assigned: RefCell::default(),
    };
    new_named_host(lua, name, Rc::new(object))
}

pub(crate) fn reader_object(
    cx: &Cx,
    options: &ReaderOptions,
    extensions: Option<&[Text]>,
) -> Peek<Value> {
    let options = Options::Reader(Box::new(options.clone()));
    new_options(cx.lua, READER, options, extensions)
}

pub(crate) fn writer_object(
    cx: &Cx,
    options: &WriterOptions,
    extensions: Option<&[Text]>,
) -> Peek<Value> {
    let variables = push_context(cx.lua, &options.variables, 1, cx.max_depth)?;
    let options = Options::Writer(Box::new(options.clone()));
    let object = new_options(cx.lua, WRITER, options, extensions)?;
    let cache = ensure_cache(cx.lua, &object)?;
    push::raw_set_value(&cache, "variables", Value::Table(variables))?;
    Ok(object)
}

pub(crate) fn set_globals(
    lua: &Lua,
    reader: &ReaderOptions,
    writer: &WriterOptions,
    max_depth: usize,
) -> Peek<()> {
    let globals = lua.globals();
    let reader = Options::Reader(Box::new(reader.clone()));
    let reader = new_options(lua, READ_ONLY, reader, None)?;
    push::set_value(&globals, "PANDOC_READER_OPTIONS", reader)?;
    let writer = writer_object(&Cx { lua, max_depth }, writer, None)?;
    push::set_value(&globals, "PANDOC_WRITER_OPTIONS", writer)
}

/// Reads a reader options userdata or a table of option values.
pub(crate) fn reader_options(cx: &Cx, value: &Value) -> Peek<ReaderOptions> {
    reader_argument(cx, value).map(|(options, _)| options)
}

fn reader_argument(cx: &Cx, value: &Value) -> Peek<(ReaderOptions, Option<Vec<Text>>)> {
    let mut options = ReaderOptions::default();
    let mut abbreviations = std::collections::BTreeSet::new();
    for word in library_default_abbreviations().split(' ') {
        abbreviations.insert(Text::from(word));
    }
    options.abbreviations = abbreviations.into();
    match read(cx, value, READER, Options::Reader(Box::new(options)))? {
        Parts {
            options: Options::Reader(options),
            extensions,
        } => Ok((*options, extensions)),
        _ => Err(wrong_value(cx, value, READER)),
    }
}

/// Reads a writer options userdata or a table of option values.
pub(crate) fn writer_options(cx: &Cx, value: &Value) -> Peek<WriterOptions> {
    read_writer(cx, value).map(|(options, _)| options)
}

/// Reads the argument `opts`, with the names of its extensions.
pub(crate) fn writer_argument(cx: &Cx, value: &Value) -> Peek<(WriterOptions, Option<Vec<Text>>)> {
    retrieving(WRITER, read_writer(cx, value))
}

fn read_writer(cx: &Cx, value: &Value) -> Peek<(WriterOptions, Option<Vec<Text>>)> {
    match read(cx, value, WRITER, Options::Writer(Box::default()))? {
        Parts {
            options: Options::Writer(options),
            extensions,
        } => Ok((*options, extensions)),
        _ => Err(wrong_value(cx, value, WRITER)),
    }
}

fn wrong_value(cx: &Cx, value: &Value, name: &str) -> PeekError {
    match value {
        Value::UserData(_) if name == READER => PeekError::failure("all choices failed"),
        Value::UserData(_) => mismatch(cx.lua, name, value),
        _ => mismatch(
            cx.lua,
            &weavon_ast::join_text!(name, " userdata or table"),
            value,
        ),
    }
}

/// Reads an options object, or a table with the fields that differ from
/// `options`.
fn read(cx: &Cx, value: &Value, name: &str, options: Options) -> Peek<Parts> {
    if let Some(object) = host::<LuaOptions>(cx.lua, value) {
        let is_writer = matches!(object.parts.options, Options::Writer(_));
        return if is_writer == (name == WRITER) {
            object.settled(cx, value)
        } else {
            Ok(object.parts.clone())
        };
    }
    let Value::Table(table) = value else {
        return Err(wrong_value(cx, value, name));
    };
    let mut parts = Parts {
        options,
        extensions: None,
    };
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let key = cx.text(&key).map_err(|_| unknown_property())?;
        parts.set(cx, &key, &value)?;
    }
    Ok(parts)
}

impl LuaOptions {
    /// The options with the fields that Lua assigned.
    /// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> parses an assigned value only when a function
    /// uses the object, so a wrong value fails at that use. A later assignment
    /// can correct it.
    fn settled(&self, cx: &Cx, object: &Value) -> Peek<Parts> {
        let mut parts = self.parts.clone();
        let assigned = self.assigned.read_ref().clone();
        if !assigned.is_empty() {
            let cache = ensure_cache(cx.lua, object)?;
            for key in assigned {
                parts.set(cx, &key, &push::raw_get_value(&cache, &key)?)?;
            }
        }
        Ok(parts)
    }

    /// Records an assignment to a field. A `nil` value removes the record, so
    /// the field gets its earlier value again.
    fn record(&self, key: &Text, value: &Value) -> Peek<()> {
        if !self.parts.names().any(|name| name == key) {
            return Err(PeekError::string_error(unknown_property().text()));
        }
        let mut assigned = self.assigned.write_ref();
        assigned.retain(|field| field != key && !(is_level(field) && is_level(key)));
        if !matches!(value, Value::Nil) {
            assigned.push(key.clone());
        }
        Ok(())
    }
}

const LEVELS: [&str; 2] = ["epub_chapter_level", "split_level"];

/// Both names stand for one value in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
fn is_level(key: &str) -> bool {
    LEVELS.contains(&key)
}

pub(crate) fn call(call: &Call) -> Peek<Value> {
    let cx = call.cx;
    match call.name {
        READER => {
            let (options, extensions) = call.required(0, "opts", |cx, value| {
                retrieving(READER, reader_argument(cx, value))
            })?;
            return reader_object(cx, &options, extensions.as_deref());
        }
        WRITER => {
            let (options, extensions) = call.required(0, "opts", writer_argument)?;
            return writer_object(cx, &options, extensions.as_deref());
        }
        _ => {}
    }
    let object = call.argument(0);
    let Some(options) = host::<LuaOptions>(cx.lua, &object) else {
        return Err(mismatch(cx.lua, "ReaderOptions or WriterOptions", &object));
    };
    let key = if let Value::String(key) = call.argument(1) {
        key.text()
    } else {
        Text::default()
    };
    let cache = ensure_cache(cx.lua, &object)?;
    if call.name == "set" {
        let value = call.argument(2);
        if options.is_read_only {
            return Err(PeekError::throw(
                "This ReaderOptions value is read-only.".into(),
            ));
        }
        options.record(&key, &value)?;
        if is_level(&key) {
            for alias in LEVELS {
                push::raw_set_value(&cache, alias, Value::Nil)?;
            }
        }
        push::raw_set_value(&cache, &key, value)?;
        return Ok(Value::Nil);
    }
    // Lua can change a table that it reads, so the next use parses the
    // table again.
    let record_table = |value: &Value| -> Peek<()> {
        if matches!(value, Value::Table(_)) && !options.is_read_only {
            options.record(&key, value)?;
        }
        Ok(())
    };
    if call.name == "get" {
        let cached = push::raw_get_value(&cache, &key)?;
        if !matches!(cached, Value::Nil) {
            record_table(&cached)?;
            return Ok(cached);
        }
    }
    if call.name == "tostring" && options.is_read_only {
        return Err(PeekError::string_error(
            "ReaderOptions expected, got ReaderOptions (read-only)\n\twhile retrieving function argument opts\n\twhile retrieving arguments for function ".into(),
        ));
    }
    let mut parts = options.settled(cx, &object)?;
    match call.name {
        "tostring" => push::text(cx.lua, &parts.show(cx.max_depth)),
        "keys" => {
            let mut keys = Vec::new();
            for name in parts.names() {
                keys.push(push::text(cx.lua, name)?);
            }
            Ok(Value::Table(push::seq(cx.lua, keys)?))
        }
        "get" => {
            let Some(slot) = parts.slot(&key) else {
                return Ok(Value::Nil);
            };
            let value = slot.get(cx)?;
            push::raw_set_value(&cache, &key, value.clone())?;
            record_table(&value)?;
            Ok(value)
        }
        _ => Err(unknown_property()),
    }
}
