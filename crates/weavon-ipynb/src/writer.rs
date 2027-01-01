use std::{borrow::Cow, collections::HashSet, path::Path};
use weavon_ast::SortColdFn as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::IntoText;

use weavon_archive::media::{decode_data_uri, mime_from_extension};
use weavon_ast::{
    Attr, Block, Inline, Meta, MetaValue, OrderedMap, Pandoc, Text,
    json::{JsonTape, parse_value, write_escaped_str},
    walk::walk_inlines_mut,
};
use weavon_core::{
    Context, Error, FormatId, WriterOptions,
    shared::{is_haskell_space, stringify_meta},
};

use crate::base64;
use crate::schema::{NumberFormat, budget_error, charge, encode};
use crate::{BoxError, CrateResult as Result};

type Map<'a> = Vec<(Cow<'a, str>, Value<'a>)>;

fn finish_map(mut fields: Map<'_>) -> Map<'_> {
    fields.reverse();
    fields.sort_cold_fn(|a, b| a.0.cmp(&b.0));
    fields.dedup_by(|a, b| a.0 == b.0);
    fields
}

enum Value<'a> {
    Text(Cow<'a, str>),
    Lines(&'a str),
    JsonOrText(&'a str),
    Json(JsonTape<'a>),
}

fn attrs(attr: &Attr, skip_count: bool) -> Map<'_> {
    attr.attributes
        .iter()
        .filter(|(key, _)| !(skip_count && key == "execution_count"))
        .map(|(key, value)| (Cow::Borrowed(key.as_str()), Value::JsonOrText(value)))
        .collect()
}

pub(crate) fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text> {
    crate::check_deadline(context)?;
    let work_limit = usize::try_from(
        context
            .limits
            .max_input_size
            .min(context.limits.max_archive_size),
    )
    .unwrap_or(usize::MAX);
    let limit = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
    check_depth(doc, context.limits.max_nesting_depth)?;
    let mut writer = NotebookWriter {
        context,
        options,
        budget: work_limit,
        limit,
        out: String::new(),
        depth: 0,
        is_empty: true,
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
    writer.open('{')?;
    writer.key("cells")?;
    writer.open('[')?;
    let mut blocks = doc.blocks.as_slice();
    while !blocks.is_empty() {
        crate::check_deadline(writer.context)?;
        let run = blocks
            .iter()
            .position(|block| cell_kind(block).is_some())
            .unwrap_or(blocks.len());
        if run > 0 {
            writer.markdown(&Attr::default(), &blocks[..run])?;
            blocks = &blocks[run..];
        }
        if let Some((first, rest)) = blocks.split_first() {
            writer.cell(first)?;
            blocks = rest;
        }
    }
    writer.close(']')?;
    writer.number("nbformat", Some(4))?;
    writer.number("nbformat_minor", Some(5))?;
    writer.key("metadata")?;
    writer.open('{')?;
    if let Some(MetaValue::MetaMap(map)) = doc.meta.get("jupyter") {
        for (key, value) in sorted(map) {
            if !matches!(key.as_str(), "nbformat" | "nbformat_minor") {
                writer.key(key)?;
                writer.metadata(value, 0)?;
            }
        }
    }
    writer.close('}')?;
    writer.close('}')?;
    writer.push('\n')?;
    Ok(writer.out.into_text())
}

/// The entries of a map in the order that Pandoc writes to a notebook.
fn sorted(map: &OrderedMap<MetaValue>) -> Vec<(&Text, &MetaValue)> {
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_cold_fn(|a, b| a.0.cmp(b.0));
    entries
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn uuid_text(bytes: &[u8; 16]) -> String {
    let mut id = String::with_capacity(36);
    for (index, &byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            id.push('-');
        }
        weavon_data::push_hex(&mut id, u64::from(byte), 2, false);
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
    limit: usize,
    out: String,
    depth: usize,
    is_empty: bool,
    reserved_ids: HashSet<String>,
    written_ids: HashSet<String>,
    next_id: u64,
}

impl NotebookWriter<'_> {
    fn room(&self) -> usize {
        self.limit.saturating_sub(self.out.len())
    }

    fn push_str(&mut self, text: &str) -> Result<()> {
        if text.len() > self.room() {
            return Err(budget_error());
        }
        self.out.push_str(text);
        Ok(())
    }

    fn push(&mut self, ch: char) -> Result<()> {
        self.push_str(ch.encode_utf8(&mut [0; 4]))
    }

    fn newline_indent(&mut self, depth: usize) -> Result<()> {
        self.push('\n')?;
        if depth > self.room() {
            return Err(budget_error());
        }
        self.out.extend(std::iter::repeat_n(' ', depth));
        Ok(())
    }

    fn string(&mut self, text: &str) -> Result<()> {
        if text.len().saturating_add(2) > self.room() {
            return Err(budget_error());
        }
        write_escaped_str(&mut self.out, text);
        if self.out.len() > self.limit {
            return Err(budget_error());
        }
        Ok(())
    }

    fn open(&mut self, bracket: char) -> Result<()> {
        self.depth += 1;
        self.is_empty = true;
        self.push(bracket)
    }

    fn close(&mut self, bracket: char) -> Result<()> {
        self.depth -= 1;
        if !std::mem::take(&mut self.is_empty) {
            self.newline_indent(self.depth)?;
        }
        self.push(bracket)
    }

    fn item(&mut self) -> Result<()> {
        crate::check_deadline(self.context)?;
        if !std::mem::take(&mut self.is_empty) {
            self.push(',')?;
        }
        self.newline_indent(self.depth)
    }

    fn key(&mut self, key: &str) -> Result<()> {
        self.item()?;
        self.string(key)?;
        self.push_str(": ")
    }

    fn text(&mut self, key: &str, text: &str) -> Result<()> {
        self.key(key)?;
        self.string(text)
    }

    fn number(&mut self, key: &str, value: Option<i64>) -> Result<()> {
        self.key(key)?;
        match value {
            Some(value) => self.push_str(&weavon_data::i64_str(value)),
            None => self.push_str("null"),
        }
    }

    fn lines(&mut self, key: &str, text: &str) -> Result<()> {
        self.key(key)?;
        self.open('[')?;
        for line in text.split_inclusive('\n') {
            self.item()?;
            self.string(line)?;
        }
        self.close(']')
    }

    fn map(&mut self, key: &str, fields: Map<'_>) -> Result<()> {
        self.key(key)?;
        self.open('{')?;
        for (key, value) in finish_map(fields) {
            match value {
                Value::Text(text) => self.text(&key, &text)?,
                Value::Lines(text) => self.lines(&key, text)?,
                Value::JsonOrText(text) => match self.parse_json(text) {
                    Some(tape) => self.json(&key, &tape)?,
                    None => self.text(&key, text)?,
                },
                Value::Json(tape) => self.json(&key, &tape)?,
            }
        }
        self.close('}')
    }

    fn parse_json<'t>(&self, source: &'t str) -> Option<JsonTape<'t>> {
        parse_value(source, self.context.limits.max_nesting_depth).ok()
    }

    fn json(&mut self, key: &str, tape: &JsonTape<'_>) -> Result<()> {
        self.key(key)?;
        let start = self.budget.min(self.room());
        let mut budget = start;
        let encoded = encode(tape.root(), NumberFormat::Pretty, &mut budget)?;
        self.budget -= start - budget;
        self.write_raw_fragment(&encoded)
    }

    fn metadata(&mut self, value: &MetaValue, depth: usize) -> Result<()> {
        if depth > self.context.limits.max_nesting_depth {
            return Err(depth_error());
        }
        match value {
            MetaValue::MetaMap(map) => {
                self.open('{')?;
                for (key, value) in sorted(map) {
                    self.key(key)?;
                    self.metadata(value, depth + 1)?;
                }
                self.close('}')
            }
            MetaValue::MetaList(values) => {
                self.open('[')?;
                for value in values {
                    self.item()?;
                    self.metadata(value, depth + 1)?;
                }
                self.close(']')
            }
            MetaValue::MetaBool(value) => self.push_str(if *value { "true" } else { "false" }),
            MetaValue::MetaString(text) => self.string(text),
            _ => self.string(&stringify_meta(value)),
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

    fn id(&mut self, id: &str) -> String {
        if self.reserved_ids.contains(id)
            && (!self.written_ids.contains(id) || !self.options.native_features)
        {
            self.written_ids.insert(id.into());
            return id.into();
        }
        let mut bytes = if let Some(epoch) = self.context.source_date_epoch() {
            weavon_core::shared::md5_parts(&[
                &epoch.to_le_bytes(),
                &(self.written_ids.len() as u64).to_le_bytes(),
            ])
        } else {
            let mut bytes = [0; 16];
            for (byte, random) in bytes.iter_mut().zip(self.context.host().random_bytes(16)) {
                *byte = random;
            }
            bytes
        };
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

    fn cell(&mut self, block: &Block) -> Result<()> {
        let (Block::Div(b), Some(kind)) = (block, cell_kind(block)) else {
            return Ok(());
        };
        let (attr, blocks) = &**b;
        let source = match kind {
            "markdown" => return self.markdown(attr, blocks),
            "code" => {
                let (source, body) = match blocks.split_first() {
                    Some((Block::CodeBlock(b), body)) => (b.1.as_str(), body),
                    _ => ("", blocks.as_slice()),
                };
                self.open_cell(kind)?;
                self.number("execution_count", count(attr))?;
                self.map("metadata", attrs(attr, true))?;
                self.key("outputs")?;
                self.open('[')?;
                for block in body {
                    self.output(block)?;
                }
                self.close(']')?;
                source
            }
            _ => {
                let [Block::RawBlock(b)] = blocks.as_slice() else {
                    return Ok(());
                };
                let (format, source) = &**b;
                self.open_cell(kind)?;
                let mut metadata = Map::new();
                if format.0 != FormatId::Ipynb {
                    let mime = mime_for_format(&format.0).unwrap_or(&format.0);
                    metadata.push(("raw_mimetype".into(), Value::Text(mime.into())));
                }
                self.map("metadata", metadata)?;
                source
            }
        };
        self.lines("source", source)?;
        self.close_cell(&attr.id)
    }

    fn open_cell(&mut self, kind: &str) -> Result<()> {
        self.item()?;
        self.open('{')?;
        self.text("cell_type", kind)
    }

    fn close_cell(&mut self, id: &str) -> Result<()> {
        let id = self.id(id);
        self.text("id", &id)?;
        self.close('}')
    }

    fn markdown(&mut self, attr: &Attr, blocks: &[Block]) -> Result<()> {
        let mut doc = Pandoc {
            meta: Meta::default(),
            blocks: blocks.to_vec(),
        };
        let mut attachments = Vec::new();
        let mut room = self.room();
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
                if !attachments.iter().any(|(k, _, _)| *k == target.url) {
                    status = self.image(&target.url, &mut room).map(|(mime, data)| {
                        attachments.push((target.url.clone(), mime, data));
                    });
                }
                target.url.insert_str(0, "attachment:");
            }
        });
        status?;
        attachments.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        let writer = weavon_markdown_writer::writer("markdown").ok_or_else(budget_error)?;
        let mut options = self.options.clone();
        options.template = None;
        let output = writer.write(&doc, &options, self.context)?;
        let bytes = output.into_bytes();
        charge(&mut self.budget, bytes.len())?;
        let source = String::from_utf8(bytes).map_err(|_| budget_error())?;
        self.open_cell("markdown")?;
        self.map("metadata", attrs(attr, false))?;
        self.lines("source", source.trim_end_matches(is_haskell_space))?;
        if !attachments.is_empty() {
            self.key("attachments")?;
            self.open('{')?;
            for (url, mime, data) in attachments {
                self.key(&url)?;
                self.open('{')?;
                self.text(&mime, &data)?;
                self.close('}')?;
            }
            self.close('}')?;
        }
        self.close_cell(&attr.id)
    }

    fn output(&mut self, block: &Block) -> Result<()> {
        let Block::Div(b) = block else {
            return Ok(());
        };
        let (attr, blocks) = &**b;
        let kinds = ["stream", "error", "execute_result", "display_data"];
        let kind = kinds.into_iter().find(|kind| attr.has_class(kind));
        let (true, Some(kind)) = (attr.has_class("output"), kind) else {
            return Ok(());
        };
        if matches!(kind, "stream" | "error") {
            let Some(code) = blocks.iter().find_map(|block| match block {
                Block::CodeBlock(b) => Some(&b.1),
                _ => None,
            }) else {
                return Ok(());
            };
            let mut classes = attr.classes.iter();
            let name = classes.find(|class| !matches!(class.as_str(), "output" | "stream"));
            let (fields, key) = match (kind, name) {
                ("error", _) => (
                    &["ename", "evalue"].map(|key| (key, attr.get(key).unwrap_or_default()))[..],
                    "traceback",
                ),
                (_, Some(name)) => (&[("name", name.as_str())][..], "text"),
                _ => return Ok(()),
            };
            self.open_output(kind)?;
            for (key, value) in fields {
                self.text(key, value)?;
            }
            self.lines(key, code)?;
            return self.close('}');
        }
        let execute = kind == "execute_result";
        let mut metadata = attrs(attr, execute);
        let mut data = Map::new();
        let mut room = self.room();
        for block in blocks {
            let (mime, value) = match block {
                Block::CodeBlock(b) if b.0.has_class("json") => {
                    let Some(tape) = self.parse_json(&b.1) else {
                        continue;
                    };
                    data.retain(|(mime, _)| mime != "application/json");
                    ("application/json".into(), Value::Json(tape))
                }
                Block::CodeBlock(b) => ("text/plain".into(), Value::Lines(&b.1)),
                Block::RawBlock(b) => match mime_for_format(&b.0.0) {
                    Some(mime) => (mime.into(), Value::Lines(&b.1)),
                    None => continue,
                },
                Block::Para(inlines) | Block::Plain(inlines) => {
                    let [Inline::Image(b)] = inlines.as_slice() else {
                        continue;
                    };
                    let (mime, payload) = self.image(&b.2.url, &mut room)?;
                    metadata.extend(attrs(&b.0, false));
                    (mime.into(), Value::Text(payload.into()))
                }
                _ => continue,
            };
            data.push((mime, value));
        }
        self.open_output(kind)?;
        if execute {
            let null = self.context.compat_mode().is_native()
                && attr.get("execution_count") == Some("null");
            let count = (!null).then(|| count(attr).unwrap_or_default());
            self.number("execution_count", count)?;
        }
        self.map("metadata", metadata)?;
        self.map("data", data)?;
        self.close('}')
    }

    fn open_output(&mut self, kind: &str) -> Result<()> {
        self.item()?;
        self.open('{')?;
        self.text("output_type", kind)
    }

    fn image(&mut self, url: &str, room: &mut usize) -> Result<(String, String)> {
        let limit = self
            .context
            .limits
            .max_resource_size
            .min(self.budget as u64);
        let (mime, contents) = if let Some(media) = self.context.media.get(url) {
            if media.contents.len() as u64 > limit {
                return Err(budget_error());
            }
            (
                media.mime_type.to_string(),
                Cow::Borrowed(media.contents.as_slice()),
            )
        } else if let Some((mime, bytes)) = decode_data_uri(url, limit) {
            (mime, bytes.into())
        } else if url.starts_with("http://") || url.starts_with("https://") {
            let (bytes, mime) = self.context.host().fetch_url(url, &[])?;
            (
                mime.map(|m| m.into_string())
                    .unwrap_or_else(|| guess_mime(url).into()),
                bytes.into(),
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
            let mut folders = self.context.state.resource_path.clone();
            if path.starts_with('/') || Path::new(path).is_absolute() || folders.is_empty() {
                folders = vec![Default::default()];
            }
            let contents = folders.iter().find_map(|folder| {
                let file = if folder == "." || folder.is_empty() {
                    path.into()
                } else {
                    Path::new(folder.as_str()).join(path)
                };
                let file = file.to_string_lossy();
                self.context.read_file_limited(&file, max_bytes).ok()
            });
            let contents = contents.ok_or_else(|| Error::ResourceNotFound(path.into_text()))?;
            (
                guess_mime(resource.mime_source(url, mode)).into(),
                contents.into(),
            )
        };
        if contents.len() as u64 > limit {
            return Err(budget_error());
        }
        let size = contents.len().div_ceil(3).saturating_mul(4);
        charge(&mut self.budget, size)?;
        charge(room, size)?;
        Ok((mime, base64::encode_lines(&contents)))
    }
}

fn guess_mime(path: &str) -> &str {
    mime_from_extension(path).unwrap_or("application/octet-stream")
}

fn count(attr: &Attr) -> Option<i64> {
    attr.get("execution_count").and_then(weavon_data::parse_i64)
}

fn mime_for_format(format: &str) -> Option<&'static str> {
    match FormatId::from_name(format) {
        Some(FormatId::Html) => Some("text/html"),
        Some(FormatId::Markdown) => Some("text/markdown"),
        Some(FormatId::Latex) => Some("text/latex"),
        _ => None,
    }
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
    fn deterministic_cell_ids_use_the_epoch_and_position() {
        struct Random(u8);
        impl weavon_core::Host for Random {
            fn random_bytes(&mut self, count: usize) -> Vec<u8> {
                vec![self.0; count]
            }
        }
        let cell = Block::div(
            Attr {
                classes: vec!["cell".into(), "markdown".into()],
                ..Default::default()
            },
            Vec::new(),
        );
        let doc = Pandoc {
            blocks: vec![cell.clone(), cell],
            ..Default::default()
        };
        let notebook = |seed, epoch| {
            let mut context = Context::new(Box::new(Random(seed)));
            context.set_compat_mode(weavon_core::CompatMode::Native);
            context.set_source_date_epoch(epoch);
            write(&doc, &WriterOptions::default(), &mut context).unwrap()
        };
        let fixed = notebook(0, Some(5));
        let ids: Vec<_> = fixed
            .lines()
            .filter(|line| line.contains("\"id\""))
            .collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert_eq!(fixed, notebook(1, Some(5)));
        assert_ne!(fixed, notebook(0, Some(6)));
        assert_ne!(notebook(0, None), notebook(1, None));
    }

    #[test]
    fn notebook_writer_sorts_keys_and_keeps_the_last_value() {
        let fields = finish_map(vec![
            ("z".into(), Value::Lines("first")),
            ("a".into(), Value::Lines("other")),
            ("z".into(), Value::Lines("last")),
        ]);
        assert!(matches!(
            fields.as_slice(),
            [(a, Value::Lines("other")), (z, Value::Lines("last"))] if a == "a" && z == "z"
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
        compat_ctx.set_compat_mode(CompatMode::Pandoc);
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
