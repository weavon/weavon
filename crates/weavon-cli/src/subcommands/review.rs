//! Send a Word copy and reconcile its changes against the authenticated local source.
mod package;
mod store;
use super::document::{
    LoadOptions, load_bytes, native_context, read_input, refuse_output_over_input, write_new_output,
};
use crate::{BoxError, Result};
use rm::{BlockKind, ReadBackBlock, Sha256Digest};
use weavon::ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc};
use weavon::shared::{stringify, stringify_blocks};
use weavon::{CompatMode, Reader, ReaderOptions, TrackChanges, WrapOption, Writer, WriterOptions};
use weavon_review_manifest as rm;

fn failed(e: impl std::fmt::Display) -> BoxError {
    app_err!("Review: {}",display:e)
}
fn options() -> rm::ExportOptions {
    rm::ExportOptions {
        compat_mode: rm::ManifestCompatMode::Native,
        track_changes: rm::ManifestTrackChanges::All,
        number_sections: false,
        toc: false,
        extensions: Vec::new(),
        reference_doc_digest: None,
        template_digest: None,
    }
}
fn blocks(doc: &Pandoc) -> Vec<ReadBackBlock> {
    doc.blocks
        .iter()
        .map(|block| {
            let kind = match block {
                Block::Header(..) => BlockKind::Heading,
                Block::CodeBlock(..) => BlockKind::CodeBlock,
                Block::Table(..) => BlockKind::Table,
                Block::BulletList(..) => BlockKind::BulletList,
                Block::OrderedList(..) => BlockKind::OrderedList,
                Block::BlockQuote(..) => BlockKind::Blockquote,
                _ => BlockKind::Para,
            };
            ReadBackBlock::new(
                kind,
                stringify_blocks(std::slice::from_ref(block)).to_string(),
            )
        })
        .collect()
}
fn read_docx(bytes: &[u8], track_changes: TrackChanges) -> Result<Pandoc> {
    let Some(Reader::Binary(reader)) = weavon_docx::reader("docx") else {
        return Err(failed("No Word reader."));
    };
    let mut options = ReaderOptions::default();
    options.track_changes = track_changes;
    Ok(reader.read(bytes, &options, &mut native_context())?)
}
#[inline(never)]
fn send(input: &str, source: &[u8], output: &str) -> Result<i32> {
    let mut cx = native_context();
    let normalized = (!source.starts_with(b"PK"))
        .then(|| SourceMap::from_raw(source).ok())
        .flatten();
    let parse_bytes = normalized
        .as_ref()
        .map_or(source, |map| map.normalized.as_bytes());
    let loaded = load_bytes(parse_bytes, input, &LoadOptions::default(), &mut cx)?;
    let format = match weavon::FormatId::from_name(&loaded.format) {
        Some(weavon::FormatId::Markdown | weavon::FormatId::Gfm | weavon::FormatId::Commonmark) => {
            rm::SourceFormat::Markdown
        }
        Some(weavon::FormatId::Docx) => rm::SourceFormat::Docx,
        _ => return Err(failed("Give Markdown or DOCX as the source.")),
    };
    let Some(Writer::Binary(writer)) = weavon_docx::writer("docx") else {
        return Err(failed("No Word writer."));
    };
    let written;
    let candidate = if format == rm::SourceFormat::Docx {
        source
    } else {
        written = writer.write(&loaded.doc, &WriterOptions::default(), &mut cx)?;
        &written
    };
    let sent = package::read_annotated(candidate, TrackChanges::AcceptChanges)?.blocks;
    let path = std::fs::canonicalize(input).map_err(failed)?;
    let name = path
        .to_str()
        .ok_or_else(|| failed("The source path must be UTF-8."))?;
    let entries = sent
        .into_iter()
        .enumerate()
        .map(|(index, b)| {
            let n = index + 1;
            Ok(rm::SentBlock {
                kind: b.kind,
                text: b.text,
                locator: format!("sent.docx#b{n}").parse().map_err(failed)?,
                source_locator: Some(format!("{name}#b{n}").parse().map_err(failed)?),
                para_id: b.para_id,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let (id, key) = store::fresh()?;
    let prior = if format == rm::SourceFormat::Docx {
        package::revisions(source)?
    } else {
        Default::default()
    };
    let record = rm::SendRecord {
        review_id: id,
        weavon_version: env!("CARGO_PKG_VERSION").parse().map_err(failed)?,
        source_format: format,
        source_digest: Sha256Digest::of(source),
        exported_docx_digest: None,
        export_options: options(),
        snapshot_ref: None,
        prior_author_revision_ids: prior,
    };
    let manifest = rm::LocalSidecarManifest::for_send(record, &entries, &key).map_err(failed)?;
    let embedded = manifest
        .to_embedded(package::packaging(candidate)?)
        .map_err(failed)?;
    let bytes = package::embed(candidate, &embedded)?;
    let bound = manifest.with_exported_docx_digest(Sha256Digest::of(&bytes));
    write_new_output(output, &bytes)?;
    if let Err(error) = store::save(&bound, &key) {
        let _ = std::fs::remove_file(output);
        return Err(error);
    }
    Ok(0)
}

fn has_inline_markup(block: &Block) -> bool {
    if let Block::Header(h) = block
        && (!h.1.id.is_empty() || !h.1.classes.is_empty() || !h.1.attributes.is_empty())
    {
        return true;
    }
    let mut found = false;
    weavon::ast::walk::query_inlines(block, |inline| {
        if matches!(
            inline,
            Inline::Emph(_)
                | Inline::Underline(_)
                | Inline::Strong(_)
                | Inline::Strikeout(_)
                | Inline::Superscript(_)
                | Inline::Subscript(_)
                | Inline::SmallCaps(_)
                | Inline::Quoted(..)
                | Inline::Cite(..)
                | Inline::Code(..)
                | Inline::LineBreak
                | Inline::Math(..)
                | Inline::RawInline(..)
                | Inline::Link(..)
                | Inline::Image(..)
                | Inline::Note(_)
                | Inline::Span(..)
        ) {
            found = true;
        }
    });
    found
}

struct SourceMap {
    normalized: String,
    norm_to_raw: Vec<usize>,
    eol: &'static str,
}

impl SourceMap {
    fn from_raw(bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes).map_err(failed)?;
        let eol = if text.contains("\r\n") {
            "\r\n"
        } else if text.contains('\r') {
            "\r"
        } else {
            "\n"
        };
        let raw = text.as_bytes();
        let mut raw_pos = if text.starts_with('\u{feff}') { 3 } else { 0 };
        let cap = raw.len().saturating_sub(raw_pos);
        let mut normalized = Vec::with_capacity(cap);
        let mut norm_to_raw = Vec::with_capacity(cap + 1);
        while raw_pos < raw.len() {
            norm_to_raw.push(raw_pos);
            if raw[raw_pos] == b'\r' {
                normalized.push(b'\n');
                raw_pos += if raw.get(raw_pos + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
            } else {
                normalized.push(raw[raw_pos]);
                raw_pos += 1;
            }
        }
        norm_to_raw.push(raw.len());
        let normalized = String::from_utf8(normalized).map_err(failed)?;
        Ok(Self {
            normalized,
            norm_to_raw,
            eol,
        })
    }

    fn map_range(&self, range: std::ops::Range<usize>) -> Option<std::ops::Range<usize>> {
        let start = *self.norm_to_raw.get(range.start)?;
        let end = *self.norm_to_raw.get(range.end)?;
        (start <= end).then_some(start..end)
    }

    fn with_eol(&self, text: &str) -> String {
        if self.eol == "\n" {
            text.to_owned()
        } else {
            text.replace('\n', self.eol)
        }
    }
}

fn normalize_lf(raw: &str) -> String {
    raw.replace("\r\n", "\n").replace('\r', "\n")
}

fn render_markdown(block: Block, wrap: WrapOption) -> Result<String> {
    let Some(Writer::Text(writer)) =
        weavon::formats::writer_with_mode("markdown", CompatMode::Native)
    else {
        return Err(failed("No Markdown writer."));
    };
    let doc = Pandoc {
        blocks: vec![block],
        ..Pandoc::default()
    };
    let mut opts = WriterOptions::default();
    opts.extensions = weavon::default_extensions("markdown");
    opts.native_features = true;
    opts.wrap_text = wrap;
    let out = writer.write(&doc, &opts, &mut native_context())?;
    Ok(out.trim_end_matches('\n').to_owned())
}

fn read_markdown_doc(text: &str) -> Result<Pandoc> {
    let Some(Reader::Text(reader)) =
        weavon::formats::reader_with_mode("markdown", CompatMode::Native)
    else {
        return Err(failed("No Markdown reader."));
    };
    let mut opts = ReaderOptions::default();
    opts.extensions = weavon::default_extensions("markdown");
    opts.native_features = true;
    let sources = weavon::Sources(vec![weavon::Source {
        name: "".into(),
        text: text.into(),
    }]);
    Ok(reader.read(&sources, &opts, &mut native_context())?)
}

fn text_to_inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (line_idx, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line_idx > 0 {
            out.push(Inline::LineBreak);
        }
        let mut word = String::new();
        for ch in line.chars() {
            if matches!(ch, ' ' | '\t') {
                if !word.is_empty() {
                    out.push(Inline::Str(std::mem::take(&mut word).into()));
                }
                if !matches!(out.last(), Some(Inline::Space)) && !out.is_empty() {
                    out.push(Inline::Space);
                }
            } else {
                word.push(ch);
            }
        }
        if !word.is_empty() {
            out.push(Inline::Str(word.into()));
        } else if matches!(out.last(), Some(Inline::Space)) {
            out.pop();
        }
    }
    out
}

fn coalesce_inlines(inlines: &[Inline]) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    for inline in inlines {
        match inline {
            Inline::Str(s) => {
                if let Some(Inline::Str(prev)) = out.last_mut() {
                    let mut combined = prev.to_string();
                    combined.push_str(s);
                    *prev = combined.into();
                } else {
                    out.push(Inline::Str(s.clone()));
                }
            }
            Inline::SoftBreak => out.push(Inline::Space),
            other => out.push(other.clone()),
        }
    }
    out
}

fn block_ast_matches(actual: &Block, expected: &Block) -> bool {
    match (actual, expected) {
        (Block::Para(a), Block::Para(e)) | (Block::Plain(a), Block::Plain(e)) => {
            coalesce_inlines(a) == coalesce_inlines(e)
        }
        (Block::Header(a), Block::Header(e)) => {
            a.0 == e.0 && coalesce_inlines(&a.2) == coalesce_inlines(&e.2)
        }
        _ => false,
    }
}

fn rendered_matches_intended(rendered: &str, intended: &Block) -> Result<bool> {
    let standalone = read_markdown_doc(rendered)?;
    if standalone.blocks.len() != 1 || !block_ast_matches(&standalone.blocks[0], intended) {
        return Ok(false);
    }
    let after = read_markdown_doc(&format!("Anchor.\n\n{rendered}\n"))?;
    if after.blocks.len() != 2 || !block_ast_matches(&after.blocks[1], intended) {
        return Ok(false);
    }
    let before = read_markdown_doc(&format!("{rendered}\n\nAnchor.\n"))?;
    if before.blocks.len() != 2 || !block_ast_matches(&before.blocks[0], intended) {
        return Ok(false);
    }
    Ok(true)
}

fn escape_markdown_triggers(rendered: &str) -> String {
    let mut lines = Vec::new();
    for line in rendered.split('\n') {
        let mut out = String::with_capacity(line.len() + 8);
        let bytes = line.as_bytes();
        let lead = bytes
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        out.push_str(&line[..lead]);
        let rest = &line[lead..];
        let mut start_idx = 0;
        if let Some(first) = rest.as_bytes().first() {
            if matches!(first, b':' | b'(') {
                out.push('\\');
                out.push(*first as char);
                start_idx = 1;
            } else if first.is_ascii_digit() {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                if let Some(&delim @ (b'.' | b')')) = rest.as_bytes().get(digits) {
                    out.push_str(&rest[..digits]);
                    out.push('\\');
                    out.push(delim as char);
                    start_idx = digits + 1;
                }
            }
        }
        let mut escaped = false;
        for ch in rest[start_idx..].chars() {
            if escaped {
                out.push(ch);
                escaped = false;
                continue;
            }
            if ch == '\\' {
                out.push(ch);
                escaped = true;
            } else if ch == '@' {
                out.push_str("\\@");
            } else {
                out.push(ch);
            }
        }
        lines.push(out);
    }
    lines.join("\n")
}

fn render_checked_markdown(intended: &Block, header_prefix: Option<&str>) -> Result<String> {
    let rendered = render_markdown(intended.clone(), WrapOption::WrapNone)?;
    let candidate = if let (Some(prefix), Block::Header(h)) = (header_prefix, intended) {
        let expected_prefix = format!("{} ", "#".repeat(usize::try_from(h.0).unwrap_or(1)));
        let body = rendered.strip_prefix(&expected_prefix).unwrap_or(&rendered);
        format!("{prefix}{body}")
    } else {
        rendered
    };
    if rendered_matches_intended(&candidate, intended)? {
        return Ok(candidate);
    }
    let escaped = if let Some(prefix) = header_prefix {
        let body = candidate.strip_prefix(prefix).unwrap_or(&candidate);
        format!("{prefix}{}", escape_markdown_triggers(body))
    } else {
        escape_markdown_triggers(&candidate)
    };
    if rendered_matches_intended(&escaped, intended)? {
        return Ok(escaped);
    }
    Err(failed(
        "The edited text cannot be represented safely in Markdown.",
    ))
}

fn flatten_meta_value(value: &MetaValue, out: &mut Vec<String>) {
    match value {
        MetaValue::MetaList(items) => {
            for item in items {
                flatten_meta_value(item, out);
            }
        }
        MetaValue::MetaInlines(inlines) => {
            let text = stringify(inlines).trim().to_owned();
            if !text.is_empty() {
                out.push(text);
            }
        }
        MetaValue::MetaBlocks(blocks) => {
            let text = stringify_blocks(blocks).trim().to_owned();
            if !text.is_empty() {
                out.push(text);
            }
        }
        MetaValue::MetaString(s) => {
            let text = s.trim().to_owned();
            if !text.is_empty() {
                out.push(text);
            }
        }
        MetaValue::MetaBool(b) => out.push(b.to_string()),
        MetaValue::MetaMap(_) => {}
    }
}

fn meta_field_texts(meta: &Meta, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(value) = meta.0.get(key) {
        flatten_meta_value(value, &mut out);
    }
    out
}

fn full_blocks_text(blocks: &[Block]) -> String {
    let mut parts = Vec::new();
    for block in blocks {
        match block {
            Block::CodeBlock(code) => {
                parts.push(normalize_lf(&code.1).trim_end_matches('\n').to_owned());
            }
            _ => {
                let text = stringify_blocks(std::slice::from_ref(block))
                    .trim()
                    .to_owned();
                if !text.is_empty() {
                    parts.push(text);
                }
            }
        }
    }
    parts.join("\n")
}

fn collect_footnotes(doc: &Pandoc) -> Vec<String> {
    let mut out = Vec::new();
    weavon::ast::walk::query_inlines(doc, |inline| {
        if let Inline::Note(blocks) = inline {
            out.push(full_blocks_text(blocks));
        }
    });
    out
}

fn collect_code_blocks(doc: &Pandoc) -> Vec<String> {
    let mut out = Vec::new();
    weavon::ast::walk::query_blocks(doc, |block| {
        if let Block::CodeBlock(code) = block {
            out.push(normalize_lf(&code.1).trim_end_matches('\n').to_owned());
        }
    });
    out
}

fn detect_unhandled_review_changes(original: &Pandoc, returned: &Pandoc) -> Option<&'static str> {
    if meta_field_texts(&original.meta, "title") != meta_field_texts(&returned.meta, "title") {
        return Some("Title changed in the returned Word copy and requires manual review.");
    }
    if meta_field_texts(&original.meta, "author") != meta_field_texts(&returned.meta, "author") {
        return Some("Author changed in the returned Word copy and requires manual review.");
    }
    if collect_footnotes(original) != collect_footnotes(returned) {
        return Some("Footnote changed in the returned Word copy and requires manual review.");
    }
    if collect_code_blocks(original) != collect_code_blocks(returned) {
        return Some("Code block changed in the returned Word copy and requires manual review.");
    }
    None
}

#[inline(never)]
fn pull(docx: &[u8], output: Option<&str>) -> Result<i32> {
    let embedded = package::embedded(docx)?;
    let (manifest, key) = store::load(embedded.review_id())?;
    let record = manifest.record();
    let version = env!("CARGO_PKG_VERSION").parse().map_err(failed)?;
    if record.export_options != options()
        || record.weavon_version != version
        || manifest
            .to_embedded(embedded.packaging().clone())
            .map_err(failed)?
            != embedded
    {
        return Err(failed("The review identity or export options changed."));
    }
    let source = manifest
        .blocks()
        .first()
        .and_then(|b| b.source_locator.as_ref())
        .and_then(|l| l.as_str().split_once('#'))
        .ok_or_else(|| failed("Missing local source."))?
        .0;
    refuse_output_over_input(source, output)?;
    let bytes = read_input(source, false)?;
    let digest = Sha256Digest::of(&bytes);
    if digest != record.source_digest {
        return Err(failed("The local source changed. No changes were written."));
    }
    let source_map = if record.source_format == rm::SourceFormat::Markdown {
        Some(SourceMap::from_raw(&bytes)?)
    } else {
        None
    };
    let parse_bytes = source_map
        .as_ref()
        .map_or(bytes.as_slice(), |map| map.normalized.as_bytes());
    let mut cx = native_context();
    cx.set_track_source_spans(true);
    let original = load_bytes(parse_bytes, source, &LoadOptions::default(), &mut cx)?.doc;
    let ranges: Vec<Option<std::ops::Range<usize>>> = (0..original.blocks.len())
        .map(|index| {
            let path = weavon::ast::source::NodePath::from_indices([u32::try_from(index).ok()?]);
            let norm_range = cx.span_table().get(&path)?.range();
            match &source_map {
                Some(map) => map.map_range(norm_range),
                None => Some(norm_range),
            }
        })
        .collect();
    let mut local = blocks(&original);
    for (i, (ast_block, b)) in original.blocks.iter().zip(local.iter_mut()).enumerate() {
        b.source_locator = Some(format!("{source}#b{}", i + 1).parse().map_err(failed)?);
        if record.source_format == rm::SourceFormat::Markdown
            && has_inline_markup(ast_block)
            && let Some(range) = ranges.get(i).and_then(Option::as_ref)
            && let Some(raw) = bytes
                .get(range.clone())
                .and_then(|s| std::str::from_utf8(s).ok())
        {
            b.markup = Some(raw.to_owned());
        }
    }
    let annotations = package::read_annotated(docx, TrackChanges::AcceptChanges)?;
    let returned = annotations.blocks;
    let has_revisions =
        annotations.has_revisions || returned.iter().any(|b| !b.revision_ids.is_empty());
    let rejected = if has_revisions && record.prior_author_revision_ids.is_empty() {
        Some(blocks(&read_docx(docx, TrackChanges::RejectChanges)?))
    } else {
        None
    };
    let changes = rm::reconcile(&rm::PullbackRequest {
        running_version: &version,
        local_source_digest: digest,
        sidecar: Some(&manifest),
        embedded: Some(&embedded),
        key: Some(&key),
        tier1: &[],
        returned_rejected: rejected.as_deref(),
        local: &local,
        returned: &returned,
    });
    for comment in &changes.comments {
        super::document::note(&format!(
            "{}: {}",
            comment
                .source_locator
                .as_ref()
                .map_or("Unanchored comment", rm::Locator::as_str),
            comment.comment.text
        ));
    }
    for comment in &annotations.orphan_comments {
        super::document::note(&format!("Unanchored comment: {}", comment.text));
    }
    if !annotations.orphan_comments.is_empty() {
        super::document::note("unverified_binding");
        return Ok(2);
    }
    if let Some(reason) = detect_unhandled_review_changes(&original, &annotations.doc) {
        super::document::note(reason);
        return Ok(2);
    }
    let Some(edits) = changes.unattended_edits() else {
        for block in changes.outcomes() {
            match &block.outcome {
                rm::PullbackOutcome::Ask { cause, .. } => {
                    super::document::note(cause.ambiguity_code())
                }
                rm::PullbackOutcome::Refused(reason) => super::document::note(reason.reason()),
                _ => {}
            }
        }
        return Ok(2);
    };
    let deletions = edits
        .iter()
        .filter(|edit| matches!(edit.op, rm::EditOp::DeleteBlock { .. }))
        .count();
    if !local.is_empty() && deletions == local.len() {
        return Err(failed("No source block remains to anchor the review."));
    }
    let edited = if edits.is_empty() {
        bytes
    } else {
        if record.source_format != rm::SourceFormat::Markdown {
            return Err(failed(
                "Review the changes in Word before replacing a DOCX source.",
            ));
        }
        let map = source_map
            .as_ref()
            .ok_or_else(|| failed("Missing source map."))?;
        splice(&bytes, source, map, &original.blocks, &ranges, edits)?
    };
    super::document::write_regular_output(output, &edited, "-o takes")?;
    Ok(0)
}

fn atx_prefix(raw: &str) -> Option<&str> {
    let hashes = raw.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &raw[hashes..];
    let spaces = rest
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    if spaces == 0 || rest.contains('\n') {
        return None;
    }
    Some(&raw[..hashes + spaces])
}

fn expand_delete_range(bytes: &[u8], range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let after = &bytes[range.end..];
    if after.starts_with(b"\r\n\r\n") {
        return range.start..range.end + 4;
    }
    if after.starts_with(b"\n\n") || after.starts_with(b"\r\r") {
        return range.start..range.end + 2;
    }
    if after == b"\r\n" {
        return range.start..range.end + 2;
    }
    if after == b"\n" || after == b"\r" {
        return range.start..range.end + 1;
    }
    let before = &bytes[..range.start];
    if before.ends_with(b"\r\n\r\n") {
        return range.start - 4..range.end;
    }
    if before.ends_with(b"\n\n") || before.ends_with(b"\r\r") {
        return range.start - 2..range.end;
    }
    range
}

fn unchanged_block_matches(actual: &Block, original: &Block) -> bool {
    if actual == original {
        return true;
    }
    if let (Block::Header(a), Block::Header(o)) = (actual, original) {
        return a.0 == o.0
            && a.1.classes == o.1.classes
            && a.1.attributes == o.1.attributes
            && a.2 == o.2;
    }
    false
}

enum ExpectedBlock<'a> {
    Original(&'a Block),
    Edited(Block),
}

#[inline(never)]
fn splice(
    bytes: &[u8],
    source_name: &str,
    source_map: &SourceMap,
    ast_blocks: &[Block],
    ranges: &[Option<std::ops::Range<usize>>],
    edits: Vec<&rm::EditProposal>,
) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(bytes).map_err(failed)?;
    let range_of = |index: usize| -> Result<std::ops::Range<usize>> {
        let range = ranges
            .get(index)
            .and_then(Clone::clone)
            .ok_or_else(|| failed("The source anchor is missing."))?;
        if range.start > range.end || range.end > bytes.len() {
            return Err(failed("The source anchor is missing."));
        }
        Ok(range)
    };
    let mut replacements = Vec::with_capacity(edits.len());
    let mut slot_state: Vec<Option<ExpectedBlock<'_>>> = ast_blocks
        .iter()
        .map(|block| Some(ExpectedBlock::Original(block)))
        .collect();
    let mut inserts: Vec<(usize, usize, Block)> = Vec::new();
    for edit in edits {
        match &edit.op {
            rm::EditOp::ReplaceBlock { target, content } => {
                let range = range_of(target.index)?;
                let ast_block = ast_blocks
                    .get(target.index)
                    .ok_or_else(|| failed("The source anchor is missing."))?;
                if has_inline_markup(ast_block) {
                    return Err(failed(
                        "The source has markup that cannot be replaced safely.",
                    ));
                }
                let raw = &text[range.clone()];
                let raw_lf = normalize_lf(raw);
                let (intended, value) = match ast_block {
                    Block::Para(_) | Block::Plain(_) => {
                        let intended = Block::Para(text_to_inlines(&content.text));
                        let rendered = render_checked_markdown(&intended, None)?;
                        (intended, source_map.with_eol(&rendered))
                    }
                    Block::Header(h) => {
                        if content.text.contains('\n') || content.text.contains('\r') {
                            return Err(failed(
                                "The source has markup that cannot be replaced safely.",
                            ));
                        }
                        let Some(prefix) = atx_prefix(&raw_lf) else {
                            return Err(failed(
                                "The source has markup that cannot be replaced safely.",
                            ));
                        };
                        let intended = Block::Header(Box::new((
                            h.0,
                            Attr::default(),
                            text_to_inlines(&content.text),
                        )));
                        let rendered = render_checked_markdown(&intended, Some(prefix))?;
                        (intended, rendered)
                    }
                    _ => {
                        return Err(failed(
                            "The source has markup that cannot be replaced safely.",
                        ));
                    }
                };
                if let Some(slot) = slot_state.get_mut(target.index) {
                    *slot = Some(ExpectedBlock::Edited(intended));
                }
                replacements.push((range, 0, value));
            }
            rm::EditOp::DeleteBlock { target } => {
                let range = range_of(target.index)?;
                if let Some(slot) = slot_state.get_mut(target.index) {
                    *slot = None;
                }
                replacements.push((expand_delete_range(bytes, range), 0, String::new()));
            }
            rm::EditOp::InsertBlock { position, content } => {
                let intended = Block::Para(text_to_inlines(&content.text));
                let rendered = source_map.with_eol(&render_checked_markdown(&intended, None)?);
                let sep = format!("{}{}", source_map.eol, source_map.eol);
                let (slot_pos, at, added) = match &position.after {
                    Some(b) => (
                        b.index + 1,
                        range_of(b.index)?.end,
                        format!("{sep}{rendered}"),
                    ),
                    None => {
                        let start = ranges
                            .first()
                            .and_then(Option::as_ref)
                            .map_or(0, |r| r.start);
                        (0, start, format!("{rendered}{sep}"))
                    }
                };
                inserts.push((slot_pos, position.sequence, intended));
                replacements.push((at..at, position.sequence, added));
            }
        }
    }
    weavon::ast::SortCold::sort_cold_by_key(replacements.as_mut_slice(), |(r, seq, _)| {
        (r.start, r.end, *seq)
    });
    let mut out = Vec::with_capacity(bytes.len());
    let mut start = 0;
    for (range, _, value) in replacements {
        let range_start = if value.is_empty() && range.start < start {
            start
        } else {
            range.start
        };
        if range_start < start {
            return Err(failed("Two changes overlap."));
        }
        out.extend_from_slice(&bytes[start..range_start]);
        out.extend_from_slice(value.as_bytes());
        start = range.end.max(start);
    }
    out.extend_from_slice(&bytes[start..]);

    weavon::ast::SortCold::sort_cold_by_key(inserts.as_mut_slice(), |(pos, seq, _)| (*pos, *seq));
    let mut expected_blocks: Vec<ExpectedBlock<'_>> =
        Vec::with_capacity(slot_state.len() + inserts.len());
    let mut insert_idx = 0;
    for (slot_idx, slot) in slot_state.into_iter().enumerate() {
        while insert_idx < inserts.len() && inserts[insert_idx].0 == slot_idx {
            expected_blocks.push(ExpectedBlock::Edited(inserts[insert_idx].2.clone()));
            insert_idx += 1;
        }
        if let Some(entry) = slot {
            expected_blocks.push(entry);
        }
    }
    while insert_idx < inserts.len() {
        expected_blocks.push(ExpectedBlock::Edited(inserts[insert_idx].2.clone()));
        insert_idx += 1;
    }

    let reread_map = SourceMap::from_raw(&out)?;
    let mut cx = native_context();
    let reread = load_bytes(
        reread_map.normalized.as_bytes(),
        source_name,
        &LoadOptions::default(),
        &mut cx,
    )?
    .doc;
    if reread.blocks.len() != expected_blocks.len()
        || !reread
            .blocks
            .iter()
            .zip(&expected_blocks)
            .all(|(actual, expected)| match expected {
                ExpectedBlock::Original(orig) => unchanged_block_matches(actual, orig),
                ExpectedBlock::Edited(block) => block_ast_matches(actual, block),
            })
    {
        return Err(failed(
            "The edited text cannot be represented safely in Markdown.",
        ));
    }
    Ok(out)
}

pub(crate) fn run(args: &[String]) -> Result<i32> {
    let Some((action, args)) = args.split_first() else {
        return Err(opt_err!("Choose send, pull, list or remove."));
    };
    action_run(action, args)
}
pub(super) fn action_run(action: &str, args: &[String]) -> Result<i32> {
    let (input, output) = match args {
        [input] => (input.as_str(), None),
        [input, flag, path] if flag == "-o" || flag == "--output" => {
            (input.as_str(), Some(path.as_str()))
        }
        _ => return Err(opt_err!("Give one review file and an optional -o path.")),
    };
    refuse_output_over_input(input, output)?;
    let bytes = read_input(input, false)?;
    let stem = input.rsplit_once('.').map_or(input, |(stem, _)| stem);
    match action {
        "send" => send(
            input,
            &bytes,
            output.unwrap_or(&format!("{stem}.review.docx")),
        ),
        "pull" => pull(&bytes, output),
        "remove" | "clean" => {
            write_new_output(
                output.unwrap_or(&format!("{stem}.clean.docx")),
                &package::remove(&bytes)?,
            )?;
            Ok(0)
        }
        "list" => {
            let item = package::embedded(&bytes)?;
            super::document::write_regular_output(output, item.to_json().as_bytes(), "-o takes")?;
            Ok(0)
        }
        _ => Err(opt_err!("Choose send, pull, list or remove.")),
    }
}
