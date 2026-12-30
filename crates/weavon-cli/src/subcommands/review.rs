//! Send a Word copy and reconcile its changes against the authenticated local source.
mod package;
mod store;
use super::document::{
    LoadOptions, load_bytes, native_context, read_input, refuse_output_over_input, write_new_output,
};
use crate::{BoxError, Result};
use rm::{BlockKind, ReadBackBlock, Sha256Digest};
use weavon::ast::{Attr, Block, Inline, Pandoc};
use weavon::shared::stringify_blocks;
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
    opts.wrap_text = wrap;
    let out = writer.write(&doc, &opts, &mut native_context())?;
    Ok(out.trim_end_matches('\n').to_owned())
}

fn text_to_inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (line_idx, line) in text.split('\n').enumerate() {
        if line_idx > 0 {
            out.push(Inline::LineBreak);
        }
        let mut word = String::new();
        for ch in line.chars() {
            if ch.is_whitespace() {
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

fn block_matches_writer(ast_block: &Block, raw_lf: &str) -> Result<bool> {
    match ast_block {
        Block::Para(_) | Block::Plain(_) => {
            Ok(render_markdown(ast_block.clone(), WrapOption::WrapPreserve)? == raw_lf)
        }
        Block::Header(h) => {
            let Some(prefix) = atx_prefix(raw_lf) else {
                return Ok(false);
            };
            let rest = &raw_lf[prefix.len()..];
            let rendered = render_markdown(
                Block::Header(Box::new((h.0, Attr::default(), h.2.clone()))),
                WrapOption::WrapPreserve,
            )?;
            let expected_prefix = format!("{} ", "#".repeat(usize::try_from(h.0).unwrap_or(1)));
            Ok(rendered.strip_prefix(&expected_prefix) == Some(rest))
        }
        _ => Ok(false),
    }
}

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
        splice(&bytes, map, &original.blocks, &ranges, edits)?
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

fn splice(
    bytes: &[u8],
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
                if !block_matches_writer(ast_block, &raw_lf)? {
                    return Err(failed(
                        "The source has markup that cannot be replaced safely.",
                    ));
                }
                let value = match ast_block {
                    Block::Para(_) | Block::Plain(_) => {
                        let rendered = render_markdown(
                            Block::Para(text_to_inlines(&content.text)),
                            WrapOption::WrapNone,
                        )?;
                        source_map.with_eol(&rendered)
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
                        let rendered = render_markdown(
                            Block::Header(Box::new((
                                h.0,
                                Attr::default(),
                                text_to_inlines(&content.text),
                            ))),
                            WrapOption::WrapNone,
                        )?;
                        let expected_prefix =
                            format!("{} ", "#".repeat(usize::try_from(h.0).unwrap_or(1)));
                        let body = rendered.strip_prefix(&expected_prefix).unwrap_or(&rendered);
                        format!("{prefix}{body}")
                    }
                    _ => {
                        return Err(failed(
                            "The source has markup that cannot be replaced safely.",
                        ));
                    }
                };
                replacements.push((range, 0, value));
            }
            rm::EditOp::DeleteBlock { target } => {
                let range = range_of(target.index)?;
                replacements.push((expand_delete_range(bytes, range), 0, String::new()));
            }
            rm::EditOp::InsertBlock { position, content } => {
                let rendered = source_map.with_eol(&render_markdown(
                    Block::Para(text_to_inlines(&content.text)),
                    WrapOption::WrapNone,
                )?);
                let sep = format!("{}{}", source_map.eol, source_map.eol);
                let (at, added) = match &position.after {
                    Some(b) => (range_of(b.index)?.end, format!("{sep}{rendered}")),
                    None => {
                        let start = ranges
                            .first()
                            .and_then(Option::as_ref)
                            .map_or(0, |r| r.start);
                        (start, format!("{rendered}{sep}"))
                    }
                };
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
