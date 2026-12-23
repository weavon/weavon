use std::{collections::HashSet, path::Path};
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::IntoText;

use weavon_archive::media::{base64_encode, decode_data_uri, mime_from_extension};
use weavon_ast::sort::SortCold;
use weavon_ast::{
    Attr, Block, Inline, Meta, MetaValue, Pandoc, Text,
    json::{parse_value, write_escaped_str},
    walk::walk_inlines_mut,
};
use weavon_core::{
    Context, Error, FormatId, WriterOptions,
    shared::{is_haskell_space, stringify_meta},
};

use crate::schema::{NumberFormat, budget_error, charge, encode};
use crate::{BoxError, CrateResult as Result};

type Map = Vec<(String, Json)>;

fn finish_map(mut fields: Map) -> Map {
    fields.reverse();
    fields.sort_cold_by(|a, b| a.0.cmp(&b.0));
    fields.dedup_by(|a, b| a.0 == b.0);
    fields
}

enum Json {
    Object(Map),
    Array(Vec<Json>),
    String(String),
    Bool(bool),
    Raw(String),
}

fn field(map: &mut Map, key: &str, value: Json) {
    map.push((key.to_owned(), value));
}

fn string(text: &str) -> Json {
    Json::String(text.to_owned())
}

fn number(value: Option<i64>) -> Json {
    Json::Raw(value.map_or_else(|| "null".to_owned(), |value| value.to_string()))
}

pub(crate) fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text> {
    let work_limit = usize::try_from(
        context
            .limits
            .max_input_size
            .min(context.limits.max_archive_size),
    )
    .unwrap_or(usize::MAX);
    let output_limit = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
    check_depth(doc, context.limits.max_nesting_depth)?;
    let mut writer = NotebookWriter {
        context,
        options,
        budget: work_limit,
        reserved_ids: doc
            .blocks
            .iter()
            .filter_map(|block| {
                if let Block::Div(b) = block
                    && cell_kind(block).is_some()
                    && valid_id(&b.0.id)
                {
                    return Some(b.0.id.to_string());
                }
                None
            })
            .collect(),
        written_ids: HashSet::new(),
        next_id: 0,
    };
    let mut cells = Vec::new();
    let mut blocks = doc.blocks.as_slice();
    while !blocks.is_empty() {
        crate::check_deadline(writer.context)?;
        let run = blocks
            .iter()
            .position(|block| cell_kind(block).is_some())
            .unwrap_or(blocks.len());
        if run > 0 {
            cells.push(writer.markdown(&Attr::default(), &blocks[..run])?);
            blocks = &blocks[run..];
        }
        if let Some((first, rest)) = blocks.split_first() {
            cells.extend(writer.cell(first)?);
            blocks = rest;
        }
    }
    let mut metadata = Map::new();
    if let Some(MetaValue::MetaMap(map)) = doc.meta.get("jupyter") {
        for (key, value) in map {
            if !matches!(key.as_str(), "nbformat" | "nbformat_minor") {
                let value = meta_json(value, 0, writer.context.limits.max_nesting_depth)?;
                field(&mut metadata, key, value);
            }
        }
    }
    let mut notebook = Map::new();
    field(&mut notebook, "cells", Json::Array(cells));
    field(&mut notebook, "nbformat", number(Some(4)));
    field(&mut notebook, "nbformat_minor", number(Some(5)));
    field(&mut notebook, "metadata", Json::Object(metadata));
    let mut output = BoundedWriter {
        limit: output_limit,
        out: String::new(),
        depth: 0,
    };
    output.write_map(&notebook)?;
    output.push('\n')?;
    Ok(output.out.into_text())
}

// Writes one-space-indented notebook JSON within a strict byte limit.
// Nested `Json` trees and raw JSON fragments are written iteratively so
// deeply nested notebooks cannot overflow the stack.
struct BoundedWriter {
    limit: usize,
    out: String,
    depth: usize,
}

impl BoundedWriter {
    fn push_str(&mut self, text: &str) -> Result<()> {
        if text.len() > self.limit.saturating_sub(self.out.len()) {
            return Err(budget_error());
        }
        self.out.push_str(text);
        Ok(())
    }

    fn push(&mut self, ch: char) -> Result<()> {
        if ch.len_utf8() > self.limit.saturating_sub(self.out.len()) {
            return Err(budget_error());
        }
        self.out.push(ch);
        Ok(())
    }

    fn push_spaces(&mut self, count: usize) -> Result<()> {
        if count > self.limit.saturating_sub(self.out.len()) {
            return Err(budget_error());
        }
        const SPACES: &str = "                                                                ";
        for _ in 0..count / SPACES.len() {
            self.out.push_str(SPACES);
        }
        self.out.push_str(&SPACES[..count % SPACES.len()]);
        Ok(())
    }

    fn newline_indent(&mut self, depth: usize) -> Result<()> {
        self.push('\n')?;
        self.push_spaces(depth)
    }

    fn write_string(&mut self, text: &str) -> Result<()> {
        if text.len().saturating_add(2) > self.limit.saturating_sub(self.out.len()) {
            return Err(budget_error());
        }
        write_escaped_str(&mut self.out, text);
        if self.out.len() > self.limit {
            return Err(budget_error());
        }
        Ok(())
    }

    fn write_map(&mut self, map: &Map) -> Result<()> {
        struct Frame<'a> {
            fields: std::slice::Iter<'a, (String, Json)>,
            items: std::slice::Iter<'a, Json>,
            close: char,
            first: bool,
        }

        let mut open = Some((map.as_slice(), &[][..], '}'));
        let mut frames: Vec<Frame<'_>> = Vec::new();
        loop {
            if let Some((fields, items, close)) = open.take() {
                self.push(if close == '}' { '{' } else { '[' })?;
                self.depth += 1;
                frames.push(Frame {
                    fields: fields.iter(),
                    items: items.iter(),
                    close,
                    first: true,
                });
            }
            let Some(frame) = frames.last_mut() else {
                return Ok(());
            };
            let (key, value) = if let Some((key, value)) = frame.fields.next() {
                (Some(key), value)
            } else if let Some(value) = frame.items.next() {
                (None, value)
            } else {
                self.depth -= 1;
                if !frame.first {
                    self.newline_indent(self.depth)?;
                }
                self.push(frame.close)?;
                frames.pop();
                continue;
            };
            if !std::mem::take(&mut frame.first) {
                self.push(',')?;
            }
            self.newline_indent(self.depth)?;
            if let Some(key) = key {
                self.write_string(key)?;
                self.push_str(": ")?;
            }
            match value {
                Json::Object(fields) => open = Some((fields, &[], '}')),
                Json::Array(items) => open = Some((&[], items, ']')),
                Json::String(text) => self.write_string(text)?,
                Json::Bool(flag) => self.push_str(if *flag { "true" } else { "false" })?,
                Json::Raw(raw) => self.write_raw_fragment(raw)?,
            }
        }
    }

    fn write_raw_fragment(&mut self, json: &str) -> Result<()> {
        let bytes = json.as_bytes();
        let mut depth = self.depth;
        let mut start = 0;
        let mut in_string = false;
        let mut escaped = false;
        for (i, &byte) in bytes.iter().enumerate() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    in_string = false;
                }
                continue;
            }
            let (end, newline) = match byte {
                b'"' => {
                    in_string = true;
                    continue;
                }
                b'{' | b'[' => {
                    depth += 1;
                    if matches!(bytes.get(i + 1), Some(b'}' | b']')) {
                        continue;
                    }
                    (i + 1, true)
                }
                b'}' | b']' => {
                    depth -= 1;
                    if i > 0 && matches!(bytes[i - 1], b'{' | b'[') {
                        continue;
                    }
                    (i, true)
                }
                b',' => (i + 1, true),
                b':' => (i + 1, false),
                _ => continue,
            };
            self.push_str(json.at(start..end))?;
            if newline {
                self.newline_indent(depth)?;
            } else {
                self.push(' ')?;
            }
            start = end;
        }
        self.push_str(json.at(start..))
    }
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn uuid_text(bytes: &[u8; 16]) -> String {
    use std::fmt::Write;
    let mut id = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            id.push('-');
        }
        let _ = write!(id, "{byte:02x}");
    }
    id
}

fn cell_kind(block: &Block) -> Option<&'static str> {
    let Block::Div(b) = block else {
        return None;
    };
    let (attr, _) = &**b;
    if !attr.has_class("cell") {
        return None;
    }
    ["markdown", "code", "raw"]
        .into_iter()
        .find(|kind| attr.has_class(kind))
}

struct NotebookWriter<'a> {
    context: &'a mut Context,
    options: &'a WriterOptions,
    budget: usize,
    // Reserve explicit IDs before generating any; `written_ids` tracks which were emitted.
    reserved_ids: HashSet<String>,
    written_ids: HashSet<String>,
    next_id: u64,
}

impl NotebookWriter<'_> {
    fn id(&mut self, id: &str) -> String {
        if self.reserved_ids.contains(id)
            && (!self.written_ids.contains(id) || !self.options.native_features)
        {
            self.written_ids.insert(id.into());
            return id.into();
        }
        let mut bytes = [0; 16];
        for (byte, random) in bytes.iter_mut().zip(self.context.host().random_bytes(16)) {
            *byte = random;
        }
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        loop {
            let id = uuid_text(&bytes);
            if !self.reserved_ids.contains(&id) && self.written_ids.insert(id.clone()) {
                return id;
            }
            // A deterministic host can return the same bytes on each call.
            self.next_id += 1;
            bytes[10..].copy_from_slice(&self.next_id.to_be_bytes()[2..]);
        }
    }

    fn cell(&mut self, block: &Block) -> Result<Option<Json>> {
        let (Block::Div(b), Some(kind)) = (block, cell_kind(block)) else {
            return Ok(None);
        };
        let (attr, blocks) = &**b;
        let mut cell = Map::new();
        field(&mut cell, "cell_type", string(kind));
        let source = match kind {
            "markdown" => return self.markdown(attr, blocks).map(Some),
            "code" => {
                let (source, body) = match blocks.split_first() {
                    Some((Block::CodeBlock(b), body)) => (b.1.as_str(), body),
                    _ => ("", blocks.as_slice()),
                };
                charge(&mut self.budget, source.len())?;
                let mut outputs = Vec::new();
                for block in body {
                    outputs.extend(self.output(block)?);
                }
                let metadata = finish_map(self.attrs(attr, true)?);
                field(&mut cell, "execution_count", number(count(attr)));
                field(&mut cell, "metadata", Json::Object(metadata));
                field(&mut cell, "outputs", Json::Array(outputs));
                source
            }
            _ => {
                let [Block::RawBlock(b)] = blocks.as_slice() else {
                    return Ok(None);
                };
                let (format, source) = &**b;
                charge(&mut self.budget, source.len())?;
                let mut metadata = Map::new();
                if format.0 != FormatId::Ipynb {
                    let mime = mime_for_format(&format.0).unwrap_or(&format.0);
                    field(&mut metadata, "raw_mimetype", string(mime));
                }
                field(&mut cell, "metadata", Json::Object(metadata));
                source
            }
        };
        field(&mut cell, "source", json_lines(source));
        field(&mut cell, "id", Json::String(self.id(&attr.id)));
        Ok(Some(Json::Object(cell)))
    }

    fn attrs(&mut self, attr: &Attr, skip_count: bool) -> Result<Map> {
        let mut out = Vec::with_capacity(attr.attributes.len());
        for (key, value) in &attr.attributes {
            if skip_count && key == "execution_count" {
                continue;
            }
            charge(&mut self.budget, key.len())?;
            field(&mut out, key, self.attr_value(value)?);
        }
        Ok(out)
    }

    fn parse_json(&mut self, source: &str) -> Result<Option<Json>> {
        let Ok(tape) = parse_value(source, self.context.limits.max_nesting_depth) else {
            return Ok(None);
        };
        let encoded = encode(tape.root(), NumberFormat::Pretty, &mut self.budget)?;
        Ok(Some(Json::Raw(encoded)))
    }

    fn attr_value(&mut self, value: &str) -> Result<Json> {
        if let Some(json) = self.parse_json(value)? {
            Ok(json)
        } else {
            charge(&mut self.budget, value.len())?;
            Ok(string(value))
        }
    }

    fn markdown(&mut self, attr: &Attr, blocks: &[Block]) -> Result<Json> {
        let mut doc = Pandoc {
            meta: Meta::default(),
            blocks: blocks.to_vec(),
        };
        let mut attachments = Map::new();
        let mut status = Ok(());
        let native = self.context.compat_mode().is_native();
        walk_inlines_mut(&mut doc, |inline| {
            if let Inline::Image(b) = inline
                && status.is_ok()
                && !b.2.url.split_once(':').is_some_and(|(scheme, _)| {
                    weavon_core::shared::is_uri_scheme(scheme)
                        && !(native
                            && (scheme.eq_ignore_ascii_case("http")
                                || scheme.eq_ignore_ascii_case("https")))
                })
            {
                let (_, _, target) = &mut **b;
                if !attachments.iter().any(|(k, _)| k == target.url.as_str()) {
                    status = self.image(&target.url).map(|image| {
                        field(&mut attachments, &target.url, Json::Object(vec![image]));
                    });
                }
                target.url.insert_str(0, "attachment:");
            }
        });
        status?;
        attachments.sort_cold_by(|a, b| a.0.cmp(&b.0));
        let writer = weavon_markdown_writer::writer("markdown").ok_or_else(budget_error)?;
        let mut options = self.options.clone();
        options.template = None;
        let output = writer.write(&doc, &options, self.context)?;
        let bytes = output.into_bytes();
        charge(&mut self.budget, bytes.len())?;
        let source = String::from_utf8(bytes).map_err(|_| budget_error())?;
        let mut cell = Map::new();
        field(&mut cell, "cell_type", string("markdown"));
        let metadata = finish_map(self.attrs(attr, false)?);
        field(&mut cell, "metadata", Json::Object(metadata));
        let source = json_lines(source.trim_end_matches(is_haskell_space));
        field(&mut cell, "source", source);
        if !attachments.is_empty() {
            field(&mut cell, "attachments", Json::Object(attachments));
        }
        field(&mut cell, "id", Json::String(self.id(&attr.id)));
        Ok(Json::Object(cell))
    }

    fn output(&mut self, block: &Block) -> Result<Option<Json>> {
        let Block::Div(b) = block else {
            return Ok(None);
        };
        let (attr, blocks) = &**b;
        let kinds = ["stream", "error", "execute_result", "display_data"];
        let kind = kinds.into_iter().find(|kind| attr.has_class(kind));
        let (true, Some(kind)) = (attr.has_class("output"), kind) else {
            return Ok(None);
        };
        let mut output = Map::new();
        field(&mut output, "output_type", string(kind));
        if matches!(kind, "stream" | "error") {
            let Some(code) = blocks.iter().find_map(|block| match block {
                Block::CodeBlock(b) => Some(&b.1),
                _ => None,
            }) else {
                return Ok(None);
            };
            charge(&mut self.budget, code.len())?;
            let key = if kind == "stream" {
                let mut classes = attr.classes.iter();
                let Some(name) =
                    classes.find(|class| !matches!(class.as_str(), "output" | "stream"))
                else {
                    return Ok(None);
                };
                field(&mut output, "name", string(name));
                "text"
            } else {
                for &key in &["ename", "evalue"] {
                    field(&mut output, key, string(attr.get(key).unwrap_or_default()));
                }
                "traceback"
            };
            field(&mut output, key, json_lines(code));
            return Ok(Some(Json::Object(output)));
        }
        let execute = kind == "execute_result";
        let mut metadata = self.attrs(attr, execute)?;
        let mut data = Map::new();
        for block in blocks {
            let (mime, source) = match block {
                Block::CodeBlock(b) if b.0.has_class("json") => {
                    if let Some(json) = self.parse_json(&b.1)? {
                        field(&mut data, "application/json", json);
                    }
                    continue;
                }
                Block::CodeBlock(b) => ("text/plain", &b.1),
                Block::RawBlock(b) => match mime_for_format(&b.0.0) {
                    Some(mime) => (mime, &b.1),
                    None => continue,
                },
                Block::Para(inlines) | Block::Plain(inlines) => {
                    if let [Inline::Image(b)] = inlines.as_slice() {
                        data.push(self.image(&b.2.url)?);
                        metadata.extend(self.attrs(&b.0, false)?);
                    }
                    continue;
                }
                _ => continue,
            };
            charge(&mut self.budget, source.len())?;
            field(&mut data, mime, json_lines(source));
        }
        if execute {
            let null = self.context.compat_mode().is_native()
                && attr.get("execution_count") == Some("null");
            let count = (!null).then(|| count(attr).unwrap_or_default());
            field(&mut output, "execution_count", number(count));
        }
        field(&mut output, "metadata", Json::Object(finish_map(metadata)));
        field(&mut output, "data", Json::Object(finish_map(data)));
        Ok(Some(Json::Object(output)))
    }

    fn image(&mut self, url: &str) -> Result<(String, Json)> {
        let limit = self
            .context
            .limits
            .max_resource_size
            .min(self.budget as u64);
        let (mime, contents) = if let Some(media) = self.context.media.get(url) {
            if media.contents.len() as u64 > limit {
                return Err(budget_error());
            }
            (media.mime_type.to_string(), media.contents.clone())
        } else if let Some(media) = decode_data_uri(url, limit) {
            media
        } else if url.starts_with("http://") || url.starts_with("https://") {
            let (bytes, mime) = self.context.host().fetch_url(url, &[])?;
            (
                mime.map(|m| m.into_string())
                    .unwrap_or_else(|| guess_mime(url).into()),
                bytes,
            )
        } else {
            let mode = self.context.compat_mode();
            let resource = weavon_core::local_resource(url, mode);
            let path = match &resource {
                weavon_core::LocalResource::Path(name)
                | weavon_core::LocalResource::FileUri { path: name, .. } => name.as_str(),
                weavon_core::LocalResource::InvalidFileUri => {
                    return Err(Error::ResourceNotFound(url.into_text()).into());
                }
                weavon_core::LocalResource::InvalidScheme => {
                    return Err(Error::Http {
                        url: url.into_text(),
                        message: weavon_core::invalid_scheme_message(url).into_text(),
                    }
                    .into());
                }
            };
            let max_bytes = usize::try_from(limit).unwrap_or(usize::MAX);
            let mut contents = None;
            if path.starts_with('/')
                || Path::new(path).is_absolute()
                || self.context.state.resource_path.is_empty()
            {
                if let Ok(bytes) = self.context.read_file_limited(path, max_bytes) {
                    contents = Some(bytes);
                }
            } else {
                for folder in self.context.state.resource_path.clone() {
                    let candidate = if folder == "." || folder.is_empty() {
                        path.to_owned()
                    } else {
                        Path::new(folder.as_str())
                            .join(path)
                            .to_string_lossy()
                            .into_owned()
                    };
                    if let Ok(bytes) = self.context.read_file_limited(&candidate, max_bytes) {
                        contents = Some(bytes);
                        break;
                    }
                }
            }
            let contents = contents.ok_or_else(|| Error::ResourceNotFound(path.into_text()))?;
            (guess_mime(resource.mime_source(url, mode)).into(), contents)
        };
        if contents.len() as u64 > limit {
            return Err(budget_error());
        }
        charge(
            &mut self.budget,
            contents.len().div_ceil(3).saturating_mul(4),
        )?;
        let encoded = base64_encode(&contents);
        let mut payload = String::new();
        for chunk in encoded.as_bytes().chunks(76) {
            payload.push_str(&String::from_utf8_lossy(chunk));
            payload.push('\n');
        }
        Ok((mime, Json::String(payload)))
    }
}

fn guess_mime(path: &str) -> &str {
    mime_from_extension(path).unwrap_or("application/octet-stream")
}

fn count(attr: &Attr) -> Option<i64> {
    attr.get("execution_count").and_then(|s| s.parse().ok())
}

fn mime_for_format(format: &str) -> Option<&'static str> {
    match FormatId::from_name(format) {
        Some(FormatId::Html) => Some("text/html"),
        Some(FormatId::Markdown) => Some("text/markdown"),
        Some(FormatId::Latex) => Some("text/latex"),
        _ => None,
    }
}

fn json_lines(source: &str) -> Json {
    Json::Array(source.split_inclusive('\n').map(string).collect())
}

fn meta_json(value: &MetaValue, depth: usize, max_depth: usize) -> Result<Json> {
    if depth > max_depth {
        return Err(depth_error());
    }
    Ok(match value {
        MetaValue::MetaMap(map) => {
            let mut fields = Vec::with_capacity(map.len());
            for (key, value) in map {
                field(&mut fields, key, meta_json(value, depth + 1, max_depth)?);
            }
            Json::Object(fields)
        }
        MetaValue::MetaList(values) => {
            let mut out = Vec::with_capacity(values.len());
            for value in values {
                out.push(meta_json(value, depth + 1, max_depth)?);
            }
            Json::Array(out)
        }
        MetaValue::MetaBool(value) => Json::Bool(*value),
        _ => Json::String(stringify_meta(value).into_string()),
    })
}

fn depth_error() -> BoxError {
    weavon_core::error::app_err("Notebook exceeds the nesting limit").into()
}

fn check_depth(doc: &Pandoc, limit: usize) -> Result<()> {
    weavon_core::shared::chunks::inspect_tree(
        &doc.blocks,
        doc.meta.get("jupyter").into_iter(),
        limit.saturating_add(1),
        |_| {},
    )
    .map_err(|_| depth_error())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notebook_writer_sorts_keys_and_keeps_the_last_value() {
        let fields = finish_map(vec![
            ("z".into(), Json::Bool(false)),
            ("a".into(), Json::Bool(true)),
            ("z".into(), Json::Bool(true)),
        ]);
        assert!(matches!(
            fields.as_slice(),
            [(a, Json::Bool(true)), (z, Json::Bool(true))] if a == "a" && z == "z"
        ));
    }

    #[test]
    fn native_mode_attaches_http_images_while_compat_keeps_http_urls() {
        use weavon_ast::Target;
        use weavon_core::{CompatMode, Host, WriterOptions};

        struct FakeHttpHost {
            fetches: usize,
        }

        impl Host for FakeHttpHost {
            fn fetch_url(
                &mut self,
                url: &str,
                _headers: &[(Text, Text)],
            ) -> weavon_core::Result<(Vec<u8>, Option<Text>)> {
                self.fetches += 1;
                assert_eq!(url, "http://example.test/image.png");
                Ok((b"\x89PNG\r\n\x1a\n".to_vec(), Some("image/png".into())))
            }

            fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    path.to_owned(),
                ))
            }
        }

        let url = "http://example.test/image.png";
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(vec![Inline::image(
                Attr::default(),
                vec![Inline::Str("ALT".into())],
                Target::new(url, ""),
            )])],
        };
        let options = WriterOptions::default();

        let mut compat_ctx = Context::new(Box::new(FakeHttpHost { fetches: 0 }));
        compat_ctx.set_compat_mode(CompatMode::Pandoc3_14);
        let compat_out = write(&doc, &options, &mut compat_ctx).expect("compat ipynb");
        assert!(compat_out.contains(url), "{compat_out}");
        assert!(!compat_out.contains("attachment:"), "{compat_out}");
        assert!(!compat_out.contains("\"attachments\""), "{compat_out}");

        let mut native_ctx = Context::new(Box::new(FakeHttpHost { fetches: 0 }));
        native_ctx.set_compat_mode(CompatMode::Native);
        let native_out = write(&doc, &options, &mut native_ctx).expect("native ipynb");
        assert!(
            native_out.contains("attachment:http://example.test/image.png"),
            "{native_out}"
        );
        assert!(native_out.contains("\"attachments\""), "{native_out}");
        assert!(native_out.contains("\"image/png\""), "{native_out}");
    }
}
