//! Document structure operations.

use std::rc::Rc;

use mlua::{Lua, ObjectLike, Table, Value};
use weavon_ast::{Inline, Meta, MetaValue};
use weavon_core::shared::chunks::{ChunkOptions, ChunkedDoc, split_into_chunked_doc};
use weavon_core::shared::sections::{make_sections, prepare_slides};
use weavon_core::shared::toc::{TocEntry, TocOptions, toc_entries, toc_list};
use weavon_core::{Extensions, WriterOptions};

use crate::construct::Call;
use crate::peek::{Peek, PeekError, is_none, mismatch, retrieving, within};
use crate::push;
use crate::show::{show_blocks, show_inlines, show_text};
use crate::typed::{HostType, cache_of, ensure_cache, host, new_host};
use crate::utils::{document_blocks, is_truthy};
use crate::walk::{check_blocks, check_document};

struct LuaChunkedDoc {
    doc: Rc<ChunkedDoc>,
    meta: Meta,
    _alloc: Option<crate::tree::AstAlloc>,
}

#[derive(Clone, Copy)]
enum View {
    Full,
    UpOnly,
    UpPrev,
}

struct LuaChunk {
    doc: Rc<ChunkedDoc>,
    index: usize,
    view: View,
}

impl HostType for LuaChunkedDoc {
    const NAME: &'static str = "ChunkedDoc";
}

impl HostType for LuaChunk {
    const NAME: &'static str = "Chunk";
}

pub(crate) fn call(call: &Call) -> Peek<Value> {
    weavon_ast::match_name! { call.name,
        "make_sections" => sections(call),
        "slide_level" | "unique_identifier" => crate::utils::call(call, call.name),
        "split_into_chunks" => split(call),
        "table_of_contents" => table_of_contents(call),
        "get" | "set" | "tostring" => property(call),
        _ => Err(crate::host::missing("pandoc.structure", call.name)),
    }
}

fn core_error(error: weavon_core::Error) -> PeekError {
    PeekError::throw(error.to_string())
}

fn sections(call: &Call) -> Peek<Value> {
    let cx = call.cx;
    let mut blocks = call.required(0, "blocks", |v| document_blocks(cx, v))?;
    let options = call.argument(1);
    let field = |name: &str| -> Peek<Value> {
        match &options {
            Value::Table(table) => Ok(push::get_value(table, name)?),
            Value::UserData(userdata) => Ok(userdata.get::<Value>(name)?),
            value if is_none(value) || matches!(value, Value::Nil | Value::String(_)) => {
                Ok(Value::Nil)
            }
            other => Err(PeekError::throw(weavon_ast::join_text!(
                "attempt to index a ",
                crate::peek::lua_type_name(other),
                " value"
            ))),
        }
    };
    let number = is_truthy(&field("number_sections")?);
    let base = cx.integral(&field("base_level")?).ok();
    let slide = field("slide_level")?;
    if let Ok(level) = cx.integral(&slide) {
        let level = if level < 1 { 6 } else { level };
        blocks = prepare_slides(blocks, level, cx.max_depth).map_err(core_error)?;
    }
    let sections = make_sections(blocks, number, base, cx.max_depth).map_err(core_error)?;
    check_blocks(cx, &sections)?;
    push::blocks(cx.lua, &sections)
}

fn split(call: &Call) -> Peek<Value> {
    let cx = call.cx;
    let sdoc = call.spandoc(0, "doc")?;
    let stats = sdoc.stats();
    let est_bytes = stats
        .expanded_nodes
        .saturating_mul(64)
        .saturating_add(stats.expanded_bytes.saturating_mul(2));
    crate::runtime::charge_host_work(
        cx.lua,
        1_000u64.saturating_add((stats.expanded_nodes as u64).saturating_mul(64)),
    )?;
    crate::tree::check_can_alloc_lua(cx.lua, est_bytes)?;
    let doc = sdoc.to_ast();
    check_document(cx, &doc)?;
    let defaults = ChunkOptions::default();
    let mut path = defaults.path_template.to_owned();
    let mut options = defaults;
    if let Some((level, template, number, base)) = call.optional(1, "opts", |v| {
        let Value::Table(table) = v else {
            return Err(mismatch(cx.lua, "table", v).thrown());
        };
        let field = |name| push::raw_get_value(table, name);
        let template = field("path_template")?;
        let template = if matches!(template, Value::Nil) {
            None
        } else {
            within(
                || "retrieving raw field 'path_template'".into(),
                cx.text(&template),
            )
            .map(Some)?
        };
        let level = field("chunk_level")?;
        let level = if matches!(level, Value::Nil) {
            defaults.level
        } else {
            within(
                || "retrieving raw field 'chunk_level'".into(),
                cx.integral(&level),
            )?
        };
        Ok((
            level,
            template,
            is_truthy(&field("number_sections")?),
            cx.integral(&field("base_heading_level")?).ok(),
        ))
    })? {
        if let Some(template) = template {
            path = template.into_string();
        }
        options = ChunkOptions {
            level,
            path_template: &path,
            number_sections: number,
            base_heading_level: base,
        };
    }
    let mut chunked = split_into_chunked_doc(&doc, &options, cx.max_depth).map_err(core_error)?;
    if let Some(intro) = chunked.chunks.first_mut().filter(|chunk| chunk.level == 0)
        && let Some(title) = doc.meta.0.get("title")
    {
        let title = match title {
            MetaValue::MetaString(text) => vec![Inline::Str(text.clone())],
            MetaValue::MetaInlines(inlines) => inlines.clone(),
            MetaValue::MetaBlocks(blocks) => {
                crate::utils::blocks_to_inlines(blocks, &[Inline::Space])
            }
            _ => Vec::new(),
        };
        if !title.is_empty() {
            let id = weavon_core::shared::auto_identifier(&title, Extensions::empty());
            intro.chunk.id = weavon_core::shared::text_owned(weavon_ast::join_text!(id, "-1"));
            let heading = weavon_core::shared::stringify(&title);
            let mut parts = options.path_template.split('%');
            let mut path = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                match part.as_bytes().first() {
                    Some(b'n') => path.push_str("001"),
                    Some(b's') => path.push('0'),
                    Some(b'i') => path.push_str(&intro.chunk.id),
                    Some(b'h') => path.push_str(&heading),
                    _ => {
                        path.push('%');
                        path.push_str(part);
                        continue;
                    }
                }
                path.push_str(part.get(1..).unwrap_or_default());
            }
            intro.chunk.path = weavon_core::shared::text_owned(path);
            intro.chunk.title = title;
        }
    }
    let alloc = crate::tree::alloc_lua(cx.lua, est_bytes.max(64))?;
    new_host(
        cx.lua,
        LuaChunkedDoc {
            doc: Rc::new(chunked),
            meta: doc.meta,
            _alloc: alloc,
        },
    )
}

fn table_of_contents(call: &Call) -> Peek<Value> {
    let cx = call.cx;
    let source = call.argument(0);
    let chunked = host::<LuaChunkedDoc>(cx.lua, &source);
    let blocks = if chunked.is_none() {
        call.required(0, "toc_source", |value| {
            document_blocks(cx, value).map_err(|error| {
                if error.is_failure() {
                    mismatch(cx.lua, "ChunkedDoc", value)
                } else {
                    error
                }
            })
        })?
    } else {
        Vec::new()
    };
    let defaults = WriterOptions::default();
    let options = call
        .optional(1, "opts", |v| {
            let result = crate::options::writer_options(cx, v);
            if matches!(v, Value::Table(_)) {
                result.map_err(PeekError::thrown)
            } else {
                retrieving("WriterOptions", result)
            }
        })?
        .unwrap_or(defaults);
    let filter = TocOptions {
        depth: options.toc_depth,
        number_sections: options.number_sections,
    };
    let list = if let Some(chunked) = chunked {
        toc_list(&chunked.doc.toc, filter)
    } else {
        let sections = make_sections(blocks, options.number_sections, None, cx.max_depth)
            .map_err(core_error)?;
        let entries = toc_entries(
            &sections,
            &|id| weavon_core::shared::text_owned(weavon_ast::join_text!("#", id)),
            cx.max_depth,
        )
        .map_err(core_error)?;
        toc_list(&entries, filter)
    };
    check_blocks(cx, std::slice::from_ref(&list))?;
    push::block(cx.lua, &list)
}

fn chunk(lua: &Lua, doc: &Rc<ChunkedDoc>, index: Option<usize>, view: View) -> Peek<Value> {
    let Some(index) = index.filter(|&i| i < doc.chunks.len()) else {
        return Ok(Value::Nil);
    };
    new_host(
        lua,
        LuaChunk {
            doc: Rc::clone(doc),
            index,
            view,
        },
    )
}

fn toc_tree(lua: &Lua, entry: Option<&TocEntry>, children: &[TocEntry]) -> Peek<Table> {
    let tree = lua.create_table_with_capacity(children.len(), 1)?;
    let fields = lua.create_table()?;
    if let Some(entry) = entry {
        push::raw_set_text(lua, &fields, "id", entry.id.as_str())?;
        push::raw_set_value(&fields, "level", Value::Integer(entry.level))?;
        let number = match entry.number.as_deref() {
            Some(s) => push::text(lua, s)?,
            None => Value::Nil,
        };
        push::raw_set_value(&fields, "number", number)?;
        push::raw_set_text(lua, &fields, "path", entry.target.as_str())?;
        push::raw_set_value(&fields, "title", push::inlines(lua, &entry.title)?)?;
    } else {
        push::raw_set_text(lua, &fields, "id", "")?;
        push::raw_set_value(&fields, "level", Value::Integer(0))?;
        push::raw_set_text(lua, &fields, "path", "#")?;
        push::raw_set_value(&fields, "title", push::inlines(lua, &[])?)?;
    }
    push::raw_set_index(&tree, 0, Value::Table(fields))?;
    for (i, child) in children.iter().enumerate() {
        push::raw_set_index(
            &tree,
            i + 1,
            Value::Table(toc_tree(lua, Some(child), &child.children)?),
        )?;
    }
    Ok(tree)
}

const DOC_FIELDS: &str = "chunks meta toc";
const CHUNK_FIELDS: &str =
    "contents heading id level next number path prev section_number unlisted up";

fn property(call: &Call) -> Peek<Value> {
    let lua = call.cx.lua;
    let value = call.argument(0);
    let chunked = host::<LuaChunkedDoc>(lua, &value);
    let chunk = host::<LuaChunk>(lua, &value);
    let fields = match (&chunked, &chunk) {
        (Some(_), _) => DOC_FIELDS,
        (_, Some(_)) => CHUNK_FIELDS,
        _ => return Err(mismatch(lua, "ChunkedDoc or Chunk", &value)),
    };
    if call.name == "tostring" {
        let text = if let Some(chunk) = chunk {
            chunk_string(&chunk.doc, chunk.index, chunk.view, call.cx.max_depth).unwrap_or_default()
        } else {
            format!("ChunkedDoc: {:p}", value.to_pointer())
        };
        return push::text(lua, &text);
    }
    let key = call.argument(1);
    let name = match &key {
        Value::String(name) => {
            let name = name.as_bytes();
            fields.split(' ').find(|field| field.as_bytes() == &*name)
        }
        _ => None,
    };
    let Some(name) = name else {
        return if call.name == "get" {
            Ok(Value::Nil)
        } else {
            Err(PeekError::string_error(
                "Cannot set unknown property.".into(),
            ))
        };
    };
    if call.name == "set" {
        if chunked.is_some() {
            return Err(PeekError::string_error(weavon_ast::join_text!(
                "'",
                name,
                "' is a read-only property."
            )));
        }
        push::raw_set_value_key(&ensure_cache(lua, &value)?, key, call.argument(2))?;
        return Ok(Value::Nil);
    }
    if let Some(cache) = cache_of(lua, &value) {
        let cached = push::raw_get_value_key(&cache, key.clone())?;
        if !matches!(cached, Value::Nil) {
            return Ok(cached);
        }
    }
    let field = match (chunked, chunk) {
        (Some(doc), _) => doc_field(lua, &doc, name)?,
        (_, Some(chunk)) => chunk_field(lua, &chunk, name)?,
        _ => Value::Nil,
    };
    if !matches!(field, Value::Nil) {
        push::raw_set_value_key(&ensure_cache(lua, &value)?, key, field.clone())?;
    }
    Ok(field)
}

fn doc_field(lua: &Lua, value: &LuaChunkedDoc, name: &str) -> Peek<Value> {
    weavon_ast::match_name! { name,
        "chunks" => {
            let chunks = lua.create_table_with_capacity(value.doc.chunks.len(), 0)?;
            for i in 0..value.doc.chunks.len() {
                push::raw_set_index(&chunks, i + 1, chunk(lua, &value.doc, Some(i), View::Full)?)?;
            }
            Ok(Value::Table(chunks))
        },
        "meta" => push::meta(lua, &value.meta),
        "toc" => Ok(Value::Table(toc_tree(lua, None, &value.doc.toc)?)),
        _ => Ok(Value::Nil),
    }
}

fn chunk_field(lua: &Lua, value: &LuaChunk, name: &str) -> Peek<Value> {
    let doc = &value.doc;
    let index = value.index;
    let Some(entry) = doc.chunks.get(index) else {
        return Ok(Value::Nil);
    };
    match name {
        "heading" => push::inlines(lua, &entry.title),
        "id" => push::text(lua, &entry.id),
        "level" => Ok(Value::Integer(entry.level)),
        "number" => Ok(Value::Integer(i64::try_from(index + 1).unwrap_or(i64::MAX))),
        "section_number" => entry
            .number
            .as_deref()
            .map_or(Ok(Value::Nil), |n| push::text(lua, n)),
        "path" => push::text(lua, &entry.path),
        "unlisted" => Ok(Value::Boolean(entry.unlisted)),
        "contents" => push::blocks(lua, &entry.blocks),
        "up" => chunk(lua, doc, entry.up, View::UpOnly),
        "prev" if matches!(value.view, View::Full | View::UpPrev) => {
            chunk(lua, doc, index.checked_sub(1), View::UpOnly)
        }
        "next" if matches!(value.view, View::Full) => {
            chunk(lua, doc, index.checked_add(1), View::UpPrev)
        }
        _ => Ok(Value::Nil),
    }
}

fn chunk_string(doc: &ChunkedDoc, index: usize, view: View, depth: usize) -> Option<String> {
    let entry = doc.chunks.get(index)?;
    let quote = |value: &str| show_text(value, depth);
    let link = |index: Option<usize>, view| {
        index
            .and_then(|index| chunk_string(doc, index, view, depth.checked_sub(1)?))
            .map_or_else(
                || "Nothing".to_owned(),
                |value| weavon_ast::join_text!("Just (", value, ")"),
            )
    };
    let up = link(entry.up, View::UpOnly);
    let prev = link(
        index
            .checked_sub(1)
            .filter(|_| !matches!(view, View::UpOnly)),
        View::UpOnly,
    );
    let next = link(
        index.checked_add(1).filter(|_| matches!(view, View::Full)),
        View::UpPrev,
    );
    let section = entry.number.as_deref().map_or_else(
        || "Nothing".to_owned(),
        |value| weavon_ast::join_text!("Just ", quote(value)),
    );
    Some(format!(
        "Chunk {{chunkHeading = {}, chunkId = {}, chunkLevel = {}, chunkNumber = {}, chunkSectionNumber = {section}, chunkPath = {}, chunkUp = {up}, chunkPrev = {prev}, chunkNext = {next}, chunkUnlisted = {}, chunkContents = {}}}",
        show_inlines(&entry.title, depth),
        quote(&entry.id),
        entry.level,
        index + 1,
        quote(&entry.path),
        if entry.unlisted { "True" } else { "False" },
        show_blocks(&entry.blocks, depth),
    ))
}
