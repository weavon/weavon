//! `pandoc.read`, `pandoc.write`, `pandoc.readers` and `pandoc.writers`.
//!
//! The crate does not know the readers and writers of the program: the
//! program gives two lookup functions in [`crate::FilterEnvironment`]
//! (decision b of the coordinator), so `weavon-lua` does not depend on the
//! crate `weavon`.

use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use weavon_core::shared::IntoText;

use mlua::{Lua, Table, Value};
use weavon_ast::SortCold as _;
use weavon_ast::Text;
use weavon_core::{
    Context, Error, Extension, Extensions, FormatId, FormatSpec, PathKind, PureHost, Reader,
    Source, Sources, Writer,
};

use crate::runtime::Mode;

use crate::construct::Call;
use crate::filter::FilterEnvironment;
use crate::options::{reader_options, writer_options};
use crate::peek::{Cx, LuaText, Peek, PeekError, described_type, mismatch, retrieving, within};
use crate::push;

/// Returns the reader for a format name without extension changes, as
/// `crates/weavon/src/formats.rs` has it.
pub type ReaderLookup = fn(&str) -> Option<Reader>;

/// Returns the writer for a format name without extension changes.
pub type WriterLookup = fn(&str) -> Option<Writer>;

/// The lookup of an environment that knows no reader.
pub(crate) fn no_reader(_: &str) -> Option<Reader> {
    None
}

/// The lookup of an environment that knows no writer.
pub(crate) fn no_writer(_: &str) -> Option<Writer> {
    None
}

/// The context of the conversion with the system access of a Lua mode, until
/// this value drops.
pub(crate) struct LuaContext<'a> {
    context: &'a mut Context,
    /// A context with a pure virtual file tree. It gives its media and its
    /// messages back to `context`.
    isolated: Option<Box<Context>>,
    /// The host of a sandbox, which does not hold for the functions of full mode.
    sandbox: Option<Box<dyn weavon_core::Host>>,
}

impl<'a> LuaContext<'a> {
    /// Restricted mode (ADR 11) has no system access: a reader or writer that
    /// reads a file, fetches a URL or starts a process gets an error, and the
    /// host of the conversion is never called. Full and sandboxed mode use the
    /// host of the conversion, which is the security boundary of sandboxed mode
    /// (ADR 30).
    pub(crate) fn new(mode: Mode, context: &'a mut Context) -> Self {
        let files = (mode == Mode::Restricted).then(BTreeMap::new);
        Self::with_files(context, files)
    }

    pub(crate) fn with_system(environment: &FilterEnvironment, context: &'a mut Context) -> Self {
        let sandbox = (environment.mode == Mode::Full && environment.sandbox)
            .then(|| context.replace_host(weavon_core::NativeHost.boxed()));
        let mut context = Self::new(environment.mode, context);
        context.sandbox = sandbox;
        context
    }

    #[inline(never)]
    fn with_files(context: &'a mut Context, files: Option<BTreeMap<Text, Vec<u8>>>) -> Self {
        let isolated = files.map(|files| {
            context.load_pending_translations();
            let host = PureHost {
                files,
                time: context.host().current_time(),
                sandboxed: context.is_sandboxed(),
                ..PureHost::default()
            };
            let mut inner = Box::new(Context::new(host.boxed()));
            inner.set_source_date_epoch(context.source_date_epoch());
            inner.state = context.state.clone();
            inner.set_conversion_limits(context.conversion_limits());
            std::mem::swap(&mut inner.media, &mut context.media);
            inner
        });
        Self {
            context,
            isolated,
            sandbox: None,
        }
    }
}

impl Deref for LuaContext<'_> {
    type Target = Context;

    fn deref(&self) -> &Context {
        self.isolated.as_deref().unwrap_or(self.context)
    }
}

impl DerefMut for LuaContext<'_> {
    fn deref_mut(&mut self) -> &mut Context {
        self.isolated.as_deref_mut().unwrap_or(self.context)
    }
}

impl Drop for LuaContext<'_> {
    fn drop(&mut self) {
        if let Some(mut inner) = self.isolated.take() {
            self.context.media = std::mem::take(&mut inner.media);
            for message in inner.log() {
                self.context.report(message.clone());
            }
        }
        if let Some(sandbox) = self.sandbox.take() {
            self.context.replace_host(sandbox);
        }
    }
}

/// The default format of both functions in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> (probed; the
/// manual says `html` for `pandoc.write`).
const DEFAULT_FORMAT: &str = "markdown";

/// A format name and the extensions that the reader or writer gets.
struct Flavored {
    name: Text,
    extensions: Extensions,
}

/// Returns `pandoc.readers`: each name of Pandoc that `lookup` knows, with
/// the value `text` or `bytestring`.
pub(crate) fn readers_table(lua: &Lua, lookup: ReaderLookup) -> Peek<Table> {
    let table = lua.create_table()?;
    for name in crate::chunks::reader_names().split('|') {
        match lookup(name) {
            Some(Reader::Text(_)) => push::set_text(lua, &table, name, "text")?,
            Some(Reader::Binary(_)) => push::set_text(lua, &table, name, "bytestring")?,
            None => {}
        }
    }
    Ok(table)
}

/// Returns `pandoc.writers`, as [`readers_table`] does for the readers.
pub(crate) fn writers_table(lua: &Lua, lookup: WriterLookup) -> Peek<Table> {
    let table = lua.create_table()?;
    for name in crate::chunks::writer_names().split('|') {
        match lookup(name) {
            Some(Writer::Text(_)) => push::set_text(lua, &table, name, "text")?,
            Some(Writer::Binary(_)) => push::set_text(lua, &table, name, "bytestring")?,
            None => {}
        }
    }
    Ok(table)
}

fn clamp_limits_to_memory(limits: &mut weavon_core::Limits, remaining: usize) {
    let rem_u64 = remaining as u64;
    limits.max_input_size = limits.max_input_size.min(rem_u64);
    limits.max_output_size = limits.max_output_size.min(rem_u64);
    limits.max_archive_size = limits.max_archive_size.min(rem_u64);
    limits.max_resource_size = limits.max_resource_size.min(rem_u64);
    limits.max_embedded_size = limits.max_embedded_size.min(rem_u64);
    limits.max_table_cells = limits.max_table_cells.min(remaining / 256);
}

fn estimate_read_memory(format: &str, markup: &[Vec<u8>], is_binary: bool) -> usize {
    let total_bytes: usize = markup.iter().map(Vec::len).sum();
    let base = total_bytes.saturating_mul(4);
    if is_binary {
        return base;
    }
    match FormatId::from_name(format) {
        Some(FormatId::Csv | FormatId::Tsv) => {
            let sep = if FormatId::from_name(format) == Some(FormatId::Tsv) {
                b'\t'
            } else {
                b','
            };
            let mut cells = 1usize;
            for chunk in markup {
                for &b in chunk {
                    if b == sep || b == b'\n' {
                        cells = cells.saturating_add(1);
                    }
                }
            }
            base.max(cells.saturating_mul(256))
        }
        Some(
            FormatId::Html
            | FormatId::Html4
            | FormatId::Html5
            | FormatId::Chunkedhtml
            | FormatId::Xml
            | FormatId::Docbook
            | FormatId::Docbook4
            | FormatId::Docbook5
            | FormatId::Jats
            | FormatId::Tei
            | FormatId::Fb2
            | FormatId::Opml
            | FormatId::Bits
            | FormatId::Endnotexml,
        ) => {
            let mut tags = 0usize;
            let mut words = 0usize;
            let mut in_word = false;
            for chunk in markup {
                for &b in chunk {
                    if b == b'<' {
                        tags = tags.saturating_add(1);
                        in_word = false;
                    } else if b.is_ascii_whitespace() || b == b'>' {
                        in_word = false;
                    } else if !in_word {
                        words = words.saturating_add(1);
                        in_word = true;
                    }
                }
            }
            base.max(
                tags.saturating_mul(160)
                    .saturating_add(words.saturating_mul(96)),
            )
        }
        Some(FormatId::Json | FormatId::Csljson | FormatId::Ipynb) => {
            let mut tokens = 0usize;
            for chunk in markup {
                for &b in chunk {
                    if matches!(b, b',' | b'{' | b'[') {
                        tokens = tokens.saturating_add(1);
                    }
                }
            }
            base.max(tokens.saturating_mul(160))
        }
        Some(FormatId::Native) => {
            let mut tokens = 0usize;
            for chunk in markup {
                for &b in chunk {
                    if matches!(b, b',' | b'[' | b'(') {
                        tokens = tokens.saturating_add(1);
                    }
                }
            }
            base.max(tokens.saturating_mul(160))
        }
        _ => {
            let mut words = 0usize;
            let mut paras = 0usize;
            let mut in_word = false;
            let mut prev_nl = false;
            for chunk in markup {
                for &b in chunk {
                    if b == b'\n' {
                        if prev_nl {
                            paras = paras.saturating_add(1);
                        }
                        prev_nl = true;
                        in_word = false;
                    } else if b.is_ascii_whitespace() {
                        in_word = false;
                    } else {
                        prev_nl = false;
                        if !in_word {
                            words = words.saturating_add(1);
                            in_word = true;
                        }
                    }
                }
            }
            base.max(
                words
                    .saturating_mul(96)
                    .saturating_add(paras.saturating_mul(160)),
            )
        }
    }
}

/// `pandoc.read (markup[, format[, reader_options[, read_env]]])`.
pub(crate) fn read(call: &Call, lookup: ReaderLookup, context: &mut Context) -> Peek<Value> {
    let cx = call.cx;
    let markup = markup(call, context.limits.max_input_size)?;
    let input_bytes: u64 = markup.iter().map(|chunk| chunk.len() as u64).sum();
    crate::runtime::charge_host_work(
        cx.lua,
        100_000u64.saturating_add(input_bytes.saturating_mul(16)),
    )?;
    let format = call
        .optional(1, "formatspec", |value| flavored(cx, value))?
        .map_or_else(|| from_spec(DEFAULT_FORMAT), Ok)?;
    let mut options = call
        .optional(2, "reader_options", |value| {
            retrieving("ReaderOptions", reader_options(cx, value))
        })?
        .unwrap_or_default();
    options.extensions = format.extensions;
    options.ipynb_output = weavon_core::IpynbOutput::Best;
    options.output_format = None;
    let env_files = call.optional(3, "read_env", |value| read_env(cx, value, context))?;
    let Some(reader) = lookup(&format.name) else {
        return Err(thrown(&Error::UnknownReader(format.name)));
    };
    if crate::tree::remaining_memory(cx.lua).is_some() {
        let est = estimate_read_memory(
            format.name.as_str(),
            &markup,
            matches!(reader, Reader::Binary(_)),
        );
        crate::tree::check_can_alloc_lua(cx.lua, est)?;
    }
    let saved_limits = context.limits;
    if let Some(remaining) = crate::tree::remaining_memory(cx.lua) {
        clamp_limits_to_memory(&mut context.limits, remaining);
    }
    let doc = {
        let context = &mut *LuaContext::with_files(context, env_files);
        let outer_shadow = context.take_office_shadow();
        let native = context.compat_mode().is_native();
        let preserve_shadow = context.preserve_office_shadow();
        if native {
            context.set_preserve_office_shadow(false);
        }
        let doc = (|| match reader {
            Reader::Text(reader) => {
                let sources = build_text_sources(call, &format.name, &markup)?;
                crate::bridge::on_enough_stack(cx.max_depth, || {
                    reader.read(&sources, &options, context)
                })
            }
            Reader::Binary(reader) => {
                let bytes = markup.concat();
                crate::bridge::on_enough_stack(cx.max_depth, || {
                    reader.read(&bytes, &options, context)
                })
            }
        })();
        context.set_office_shadow(outer_shadow);
        if native {
            context.set_preserve_office_shadow(preserve_shadow);
        }
        doc
    };
    context.limits = saved_limits;
    let doc = doc?.map_err(|error| thrown(&error))?;
    let pushed = push::pandoc(cx.lua, &doc)?;
    if let Some(stats) = crate::typed::with_node(cx.lua, &pushed, crate::tree::Node::stats) {
        crate::runtime::charge_host_work(cx.lua, stats.weigh(1_024, 16) as u64)?;
    }
    Ok(pushed)
}

/// Builds `Sources` for a text reader from `markup`.
///
/// CommonMark-family readers (`commonmark`, `commonmark_x`, `gfm`) treat
/// each item of a source list as terminating its own line (so `{'# a', 'b'}`
/// becomes a heading followed by a paragraph), whereas other readers
/// concatenate items directly.
fn build_text_sources(call: &Call, format_name: &str, markup: &[Vec<u8>]) -> Peek<Sources> {
    let is_commonmark = matches!(
        FormatId::from_name(format_name),
        Some(FormatId::Commonmark | FormatId::CommonmarkX | FormatId::Gfm)
    );
    if let Value::Table(table) = call.argument(0)
        && crate::peek::metatable_name(&table).as_deref() == Some("Sources")
    {
        let items = call.cx.list(&Value::Table(table), |value| {
            crate::source::read(call.cx.lua, value)
                .ok_or_else(|| mismatch(call.cx.lua, "Source", value))
        })?;
        if items.len() <= 1 {
            return Ok(Sources(items));
        }
        let mut combined = String::new();
        for (idx, item) in items.iter().enumerate() {
            if is_commonmark && idx > 0 && !combined.ends_with('\n') {
                combined.push('\n');
            }
            combined.push_str(&item.text);
        }
        return Ok(Sources(vec![Source {
            name: items.first().map(|s| s.name.clone()).unwrap_or_default(),
            text: combined.into_text(),
        }]));
    }
    let bytes = if is_commonmark && markup.len() > 1 {
        let total: usize = markup.iter().map(Vec::len).sum::<usize>() + markup.len();
        let mut joined = Vec::with_capacity(total);
        for (idx, part) in markup.iter().enumerate() {
            if idx > 0 && !joined.ends_with(b"\n") {
                joined.push(b'\n');
            }
            joined.extend_from_slice(part);
        }
        joined
    } else {
        markup.concat()
    };
    Ok(Sources(vec![Source {
        name: Text::default(),
        text: utf8(bytes)?,
    }]))
}

/// `pandoc.write (doc[, format[, writer_options]])`.
pub(crate) fn write(call: &Call, lookup: WriterLookup, context: &mut Context) -> Peek<Value> {
    let cx = call.cx;
    let sdoc = call.spandoc(0, "doc")?;
    let stats = sdoc.stats();
    crate::runtime::charge_host_work(
        cx.lua,
        100_000u64.saturating_add(stats.weigh(1_024, 16) as u64),
    )?;
    let format = call
        .optional(1, "formatspec", |value| flavored(cx, value))?
        .map_or_else(|| from_spec(DEFAULT_FORMAT), Ok)?;
    let mut options = call
        .optional(2, "writer_options", |value| {
            retrieving("WriterOptions", writer_options(cx, value))
        })?
        .unwrap_or_default();
    options.extensions = format.extensions;
    let Some(writer) = lookup(&format.name) else {
        return Err(thrown(&Error::UnknownWriter(format.name)));
    };
    let levels = stats.height as usize;
    if crate::tree::remaining_memory(cx.lua).is_some() {
        let (indent_work, table_padding) = crate::tree::write_work_estimate(&sdoc);
        let indent_factor = if FormatId::from_name(format.name.as_str()) == Some(FormatId::Native) {
            10usize
        } else {
            4usize
        };
        let stack_est = if levels > 128 {
            levels.saturating_mul(8_192)
        } else {
            0
        };
        let est_mem = stats
            .weigh(64, 2)
            .saturating_add(indent_work.saturating_mul(indent_factor))
            .saturating_add(table_padding)
            .saturating_add(stack_est);
        crate::tree::check_can_alloc_lua(cx.lua, est_mem)?;
    }
    let saved_limits = context.limits;
    if let Some(remaining) = crate::tree::remaining_memory(cx.lua) {
        clamp_limits_to_memory(&mut context.limits, remaining);
    }
    let doc = weavon_ast::Pandoc::from(&sdoc);
    let result = crate::bridge::on_enough_stack(levels, || match writer {
        Writer::Text(writer) => writer
            .write(&doc, &options, context)
            .map(|text| text.into_string().into_bytes()),
        Writer::Binary(writer) => writer.write(&doc, &options, context),
    });
    context.limits = saved_limits;
    let bytes = result?.map_err(|error| thrown(&error))?;
    crate::tree::check_can_alloc_lua(cx.lua, bytes.len())?;
    crate::runtime::charge_host_work(cx.lua, (bytes.len() as u64).saturating_mul(16))?;
    push::bytes(cx.lua, &bytes)
}

fn thrown(error: &Error) -> PeekError {
    PeekError::throw(error.to_string())
}

/// The markup: a string, a number, or a list of them. Pandoc reads the
/// items of a list as one text (probed: `{'*a', 'b*'}` gives emphasis).
fn markup(call: &Call, max_bytes: u64) -> Peek<Vec<Vec<u8>>> {
    let cx = call.cx;
    let item = |value: &Value| {
        if let Some(source) = crate::source::read(cx.lua, value) {
            return Ok(source.text.into_string().into_bytes());
        }
        match value {
            Value::String(text) => Ok(text.as_bytes().to_vec()),
            Value::Integer(_) | Value::Number(_) => Ok(cx.text(value)?.into_string().into_bytes()),
            Value::Table(_) => Err(PeekError::failure("all choices failed")),
            other => Err(PeekError::throw(weavon_ast::join_text!(
                "table expected, got ",
                described_type(cx.lua, other)
            ))),
        }
    };
    let remaining = std::cell::Cell::new(max_bytes);
    let copied = std::cell::Cell::new(0usize);
    let bounded_item = |value: &Value| {
        let len = match value {
            Value::String(text) => text.as_bytes().len(),
            _ => 0,
        };
        if len > 0 {
            let next_copied = copied.get().saturating_add(len);
            crate::tree::check_can_alloc_lua(cx.lua, next_copied.saturating_mul(2))?;
        }
        let bytes = item(value)?;
        let next_copied = copied.get().saturating_add(bytes.len());
        copied.set(next_copied);
        let left = remaining
            .get()
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| PeekError::throw("input exceeds the size limit".into()))?;
        remaining.set(left);
        Ok(bytes)
    };
    match call.argument(0) {
        Value::Table(_) => call.required(0, "content", |value| cx.list(value, bounded_item)),
        value @ (Value::String(_) | Value::Integer(_) | Value::Number(_)) => {
            Ok(vec![bounded_item(&value)?])
        }
        value => Err(PeekError::throw(weavon_ast::join_text!(
            "table expected, got ",
            described_type(cx.lua, &value)
        ))),
    }
}

/// The text of a source, or the error of Pandoc for invalid UTF-8.
fn utf8(bytes: Vec<u8>) -> Peek<Text> {
    String::from_utf8(bytes).map(Text::from).map_err(|error| {
        let start = error.utf8_error().valid_up_to();
        let byte = error.as_bytes().get(start).copied().unwrap_or_default();
        PeekError::throw(format!(
            "Cannot decode byte '\\x{byte:x}': Data.Text.Encoding: Invalid UTF-8 stream"
        ))
    })
}

/// `read_env`: a table mapping file paths to virtual contents and/or a
/// sequence of file or directory paths loaded from the host into a pure
/// virtual file tree.
fn read_env(cx: &Cx, value: &Value, context: &mut Context) -> Peek<BTreeMap<Text, Vec<u8>>> {
    let Value::Table(table) = value else {
        return Err(mismatch(cx.lua, "table", value).with_retrieving("list"));
    };
    let max_bytes = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
    let max_depth = context.limits.max_nesting_depth;
    let mut remaining = max_bytes;
    let mut list_paths: Vec<(i64, String)> = Vec::new();
    let mut map_entries: Vec<(Text, Vec<u8>)> = Vec::new();
    for pair in table.pairs::<Value, Value>() {
        let (key, val) = pair?;
        match key {
            Value::Integer(idx) if idx >= 1 => {
                let path = cx
                    .text(&val)
                    .map_err(|e| e.with_retrieving("list"))?
                    .into_string();
                list_paths.push((idx, path));
            }
            _ => {
                let path = cx.text(&key).map_err(|e| {
                    e.with_context("retrieving key".into())
                        .with_context("retrieving key-value pair".into())
                })?;
                let bytes = match val {
                    Value::String(text) => text.as_bytes().to_vec(),
                    Value::Integer(_) | Value::Number(_) => {
                        cx.text(&val)?.into_string().into_bytes()
                    }
                    other => {
                        return Err(mismatch(cx.lua, "string", &other)
                            .with_context("retrieving value".into())
                            .with_context("retrieving key-value pair".into()));
                    }
                };
                remaining = remaining
                    .checked_sub(bytes.len())
                    .ok_or_else(|| PeekError::throw("input exceeds the size limit".into()))?;
                map_entries.push((normalize_env_path(&path), bytes));
            }
        }
    }
    list_paths.sort_cold_by_key(|(idx, _)| *idx);
    let mut files: BTreeMap<Text, Vec<u8>> = BTreeMap::new();
    for (_, path) in list_paths {
        populate_env_path(cx, context, &path, &mut files, &mut remaining, max_depth)?;
    }
    for (path, bytes) in map_entries {
        files.insert(path, bytes);
    }
    Ok(files)
}

fn normalize_env_path(path: &str) -> Text {
    let stripped = path.strip_prefix("./").unwrap_or(path);
    weavon_core::shared::text_from(stripped)
}

fn populate_env_path(
    cx: &Cx,
    context: &mut Context,
    path: &str,
    files: &mut BTreeMap<Text, Vec<u8>>,
    remaining: &mut usize,
    depth_left: usize,
) -> Peek<()> {
    if depth_left == 0 {
        return Ok(());
    }
    match context.host().path_kind(path, true) {
        Ok(PathKind::Directory) => {
            let entries = context
                .host()
                .list_directory(path)
                .map_err(|error| PeekError::throw(weavon_ast::join_text!(path, ": ", error)))?;
            for entry in entries {
                let child = if path == "." || path.is_empty() {
                    entry.into_string()
                } else {
                    weavon_ast::join_text!(path.trim_end_matches('/'), "/", entry)
                };
                populate_env_path(cx, context, &child, files, remaining, depth_left - 1)?;
            }
            Ok(())
        }
        Ok(PathKind::File) => {
            let bytes = context
                .host()
                .read_file_limited(path, *remaining)
                .map_err(|error| PeekError::throw(weavon_ast::join_text!(path, ": ", error)))?;
            *remaining = remaining.saturating_sub(bytes.len());
            files.insert(normalize_env_path(path), bytes);
            Ok(())
        }
        Ok(PathKind::Missing) => Err(crate::runtime::trigger_fatal(
            cx.lua,
            weavon_ast::join_text!(
                path,
                ": withBinaryFile: does not exist (No such file or directory)"
            ),
        )),
        Ok(_) => Ok(()),
        Err(error) => {
            if error.kind() == std::io::ErrorKind::NotFound {
                return Err(crate::runtime::trigger_fatal(
                    cx.lua,
                    weavon_ast::join_text!(
                        path,
                        ": withBinaryFile: does not exist (No such file or directory)"
                    ),
                ));
            }
            Err(PeekError::throw(weavon_ast::join_text!(path, ": ", error)))
        }
    }
}

/// A format specification: a string such as `markdown+smart-raw_html`, or
/// a table with the fields `format` and `extensions`.
fn flavored(cx: &Cx, value: &Value) -> Peek<Flavored> {
    let read = || match value {
        Value::String(text) => from_spec(&text.text()),
        Value::Table(table) => from_table(cx, table),
        _ => Err(mismatch(cx.lua, "string or table", value)),
    };
    retrieving("flavored format", read())
}

/// Reads a format specification string with the syntax rule of the
/// command line (`format_spec` of `crates/weavon-cli/src/convert.rs`).
fn from_spec(spec: &str) -> Peek<Flavored> {
    let unexpected = match spec.chars().next() {
        None => Some("end of input".to_owned()),
        Some(c @ ('+' | '-')) => Some(weavon_ast::join_text!("'", c, "'")),
        Some(_) => None,
    };
    if let Some(unexpected) = unexpected {
        return Err(PeekError::throw(weavon_ast::join_text!(
            "Error parsing format '",
            spec,
            "': (line 1, column 1):\nunexpected ",
            unexpected
        )));
    }
    let spec = FormatSpec::parse(spec);
    let extensions = spec.extensions().map_err(|error| thrown(&error))?;
    Ok(Flavored {
        name: spec.name,
        extensions,
    })
}

/// Reads `{format = NAME, extensions = LIST or MAP}`. A non-empty list
/// specifies the exact enabled set by disabling default extensions absent
/// from the list and enabling listed extensions absent from the defaults
/// (matching Pandoc's `applyExtensions` validation order). A map enables an
/// extension for `true` or `"enable"` and disables it for each other value.
fn from_table(cx: &Cx, table: &Table) -> Peek<Flavored> {
    let format = crate::push::raw_get_value(table, "format")?;
    let name = within(|| "retrieving raw field 'format'".into(), cx.text(&format))?;
    let defaults = crate::formats::default_extensions_of(&name);
    let supported = crate::formats::all(&name);
    let mut extensions = defaults;
    let changes = match crate::push::raw_get_value(table, "extensions")? {
        Value::Nil => None,
        Value::Table(changes) => Some(changes),
        other => {
            return within(
                || "retrieving raw field 'extensions'".into(),
                Err(mismatch(cx.lua, "table", &other)),
            );
        }
    };
    if let Some(changes) = changes {
        if changes.raw_len() > 0 {
            let mut requested: Vec<Text> = Vec::new();
            for item in changes.sequence_values::<Value>() {
                requested.push(cx.text(&item?)?);
            }
            for default_name in crate::formats::extension_names(defaults) {
                if !requested.iter().any(|r| r == default_name) {
                    let ext = checked_extension(&name, default_name, supported)?;
                    extensions.disable(ext);
                }
            }
            let mut to_enable: Vec<Text> = requested
                .into_iter()
                .filter(|r| Extension::from_name(r).is_none_or(|ext| !defaults.contains(ext)))
                .collect();
            to_enable.sort_cold();
            to_enable.dedup();
            for req in to_enable {
                let ext = checked_extension(&name, &req, supported)?;
                extensions.enable(ext);
            }
        } else {
            let mut pairs: Vec<(Text, bool)> = Vec::new();
            for pair in changes.pairs::<Value, Value>() {
                let (key, setting) = pair?;
                let key_text = cx.text(&key)?;
                let enable = match &setting {
                    Value::Boolean(on) => *on,
                    Value::String(text) => &*text.as_bytes() == b"enable",
                    _ => false,
                };
                pairs.push((key_text, enable));
            }
            pairs.sort_cold_by(|a, b| a.0.cmp(&b.0));
            for (key_text, enable) in pairs {
                let ext = checked_extension(&name, &key_text, supported)?;
                if enable {
                    extensions.enable(ext);
                } else {
                    extensions.disable(ext);
                }
            }
        }
    }
    Ok(Flavored { name, extensions })
}

fn checked_extension(format: &str, name: &str, supported: Extensions) -> Peek<Extension> {
    Extension::from_name(name)
        .filter(|extension| supported.contains(*extension))
        .ok_or_else(|| {
            thrown(&Error::UnsupportedExtension {
                extension: name.into_text(),
                format: format.into_text(),
            })
        })
}
