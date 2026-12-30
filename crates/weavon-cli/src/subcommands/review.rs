//! Send a Word copy and reconcile its changes against the authenticated local source.
mod package;
mod splice;
mod store;
use self::splice::{SourceMap, normalize_lf, splice};
use super::document::{
    LoadOptions, load_bytes, native_context, read_input, refuse_output_over_input, write_new_output,
};
use crate::{BoxError, Result};
use rm::{BlockKind, ReadBackBlock, Sha256Digest};
use weavon::ast::{Attr, Block, Inline, Pandoc};
use weavon::shared::stringify_blocks;
use weavon::{Reader, ReaderOptions, TrackChanges, Writer, WriterOptions};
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
fn context_for_source(source: &str) -> weavon::Context {
    let mut cx = native_context();
    if let Some(parent) = std::path::Path::new(source).parent()
        && !parent.as_os_str().is_empty()
        && parent != std::path::Path::new(".")
    {
        cx.state
            .resource_path
            .insert(0, parent.to_string_lossy().as_ref().into());
    }
    cx
}

#[inline(never)]
fn send(input: &str, source: &[u8], output: &str) -> Result<i32> {
    let mut cx = context_for_source(input);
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
    let sent = package::read_annotated(candidate, TrackChanges::AcceptChanges)?;
    let path = std::fs::canonicalize(input).map_err(failed)?;
    let name = path
        .to_str()
        .ok_or_else(|| failed("The source path must be UTF-8."))?;
    let entries = sent
        .blocks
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
    if let Err(error) = store::save(&bound, &key, &sent.doc) {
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
    block_has_non_plain_inlines(block)
}

fn sent_doc_for_review(
    format: rm::SourceFormat,
    original: &Pandoc,
    source_bytes: &[u8],
    source_path: &str,
) -> Result<Pandoc> {
    let written;
    let candidate = if format == rm::SourceFormat::Docx {
        source_bytes
    } else {
        let Some(Writer::Binary(writer)) = weavon_docx::writer("docx") else {
            return Err(failed("No Word writer."));
        };
        let mut cx = context_for_source(source_path);
        written = writer.write(original, &WriterOptions::default(), &mut cx)?;
        &written
    };
    Ok(package::read_annotated(candidate, TrackChanges::AcceptChanges)?.doc)
}

fn collect_footnotes(doc: &Pandoc) -> Vec<Vec<Block>> {
    let mut out = Vec::new();
    weavon::ast::walk::query_inlines(doc, |inline| {
        if let Inline::Note(blocks) = inline {
            out.push(blocks.clone());
        }
    });
    out
}

fn same_multiset<T: PartialEq>(left: &[T], right: &[T]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut used = vec![false; right.len()];
    left.iter().all(|item| {
        if let Some(pos) = right
            .iter()
            .enumerate()
            .position(|(i, cand)| !used[i] && cand == item)
        {
            used[pos] = true;
            true
        } else {
            false
        }
    })
}

fn collect_images(block: &Block) -> Vec<(Attr, Vec<Inline>, String, String)> {
    let mut out = Vec::new();
    weavon::ast::walk::query_inlines(block, |inline| {
        if let Inline::Image(img) = inline {
            out.push((
                img.0.clone(),
                img.1.clone(),
                img.2.url.to_string(),
                img.2.title.to_string(),
            ));
        }
    });
    out
}

fn collect_code_blocks(doc: &Pandoc) -> Vec<(Attr, String)> {
    let mut out = Vec::new();
    weavon::ast::walk::query_blocks(doc, |block| {
        if let Block::CodeBlock(code) = block {
            out.push((
                code.0.clone(),
                normalize_lf(&code.1).trim_end_matches('\n').to_owned(),
            ));
        }
    });
    out
}

fn collect_link_targets(block: &Block) -> Vec<(String, String)> {
    let mut out = Vec::new();
    weavon::ast::walk::query_inlines(block, |inline| {
        if let Inline::Link(link) = inline {
            out.push((link.2.url.to_string(), link.2.title.to_string()));
        }
    });
    out
}

fn block_has_non_plain_inlines(block: &Block) -> bool {
    let mut found = false;
    weavon::ast::walk::query_inlines(block, |inline| {
        if !matches!(
            inline,
            Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::Quoted(..)
        ) {
            found = true;
        }
    });
    found
}

fn detect_unhandled_review_changes(
    sent: &Pandoc,
    returned: &Pandoc,
    manifest: &rm::LocalSidecarManifest,
    changes: &rm::Pullback,
) -> Option<&'static str> {
    for (key, message) in [
        (
            "title",
            "Title changed in the returned Word copy and requires manual review.",
        ),
        (
            "subtitle",
            "Subtitle changed in the returned Word copy and requires manual review.",
        ),
        (
            "author",
            "Author changed in the returned Word copy and requires manual review.",
        ),
        (
            "date",
            "Date changed in the returned Word copy and requires manual review.",
        ),
    ] {
        if sent.meta.0.get(key) != returned.meta.0.get(key) {
            return Some(message);
        }
    }
    if sent.meta != returned.meta {
        return Some("Metadata changed in the returned Word copy and requires manual review.");
    }
    if !same_multiset(&collect_footnotes(sent), &collect_footnotes(returned)) {
        return Some("Footnote changed in the returned Word copy and requires manual review.");
    }
    if !same_multiset(&collect_code_blocks(sent), &collect_code_blocks(returned)) {
        return Some("Code block changed in the returned Word copy and requires manual review.");
    }
    for outcome in changes.outcomes() {
        match (&outcome.block_id, outcome.returned_index) {
            (Some(id), Some(r)) => {
                let Some(s) = manifest.blocks().iter().position(|b| &b.block_id == id) else {
                    continue;
                };
                let (Some(s_block), Some(r_block)) = (sent.blocks.get(s), returned.blocks.get(r))
                else {
                    continue;
                };
                if s_block == r_block {
                    continue;
                }
                if let (Block::Header(sh), Block::Header(rh)) = (s_block, r_block)
                    && sh.0 != rh.0
                {
                    return Some(
                        "Heading level changed in the returned Word copy and requires manual review.",
                    );
                }
                if std::mem::discriminant(s_block) != std::mem::discriminant(r_block) {
                    return Some(
                        "Block type changed in the returned Word copy and requires manual review.",
                    );
                }
                if collect_images(s_block) != collect_images(r_block) {
                    return Some(
                        "Image changed in the returned Word copy and requires manual review.",
                    );
                }
                if collect_link_targets(s_block) != collect_link_targets(r_block) {
                    return Some(
                        "Link target changed in the returned Word copy and requires manual review.",
                    );
                }
                if !matches!(s_block, Block::Para(_) | Block::Plain(_) | Block::Header(_)) {
                    return Some(
                        "Block structure changed in the returned Word copy and requires manual review.",
                    );
                }
                if block_has_non_plain_inlines(s_block) || block_has_non_plain_inlines(r_block) {
                    return Some(
                        "Inline formatting changed in the returned Word copy and requires manual review.",
                    );
                }
            }
            (None, Some(r)) => {
                let Some(r_block) = returned.blocks.get(r) else {
                    continue;
                };
                if !matches!(r_block, Block::Para(_)) {
                    return Some(
                        "Block type changed in the returned Word copy and requires manual review.",
                    );
                }
                if !collect_link_targets(r_block).is_empty() {
                    return Some(
                        "Link target changed in the returned Word copy and requires manual review.",
                    );
                }
                if block_has_non_plain_inlines(r_block) {
                    return Some(
                        "Inline formatting changed in the returned Word copy and requires manual review.",
                    );
                }
            }
            _ => {}
        }
    }
    None
}

#[inline(never)]
fn pull(docx: &[u8], output: Option<&str>) -> Result<i32> {
    let embedded = package::embedded(docx)?;
    let (manifest, key, stored_sent) = store::load(embedded.review_id())?;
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
    let sent_doc = match stored_sent {
        Some(doc) => doc,
        None => sent_doc_for_review(record.source_format, &original, &bytes, source)?,
    };
    if let Some(reason) =
        detect_unhandled_review_changes(&sent_doc, &annotations.doc, &manifest, &changes)
    {
        super::document::note(reason);
        return Ok(2);
    }
    if !has_revisions
        && returned.iter().all(|b| b.comments.is_empty())
        && annotations.doc == sent_doc
    {
        super::document::write_regular_output(output, &bytes, "-o takes")?;
        return Ok(0);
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
        splice(
            &bytes,
            source,
            map,
            &original.blocks,
            &ranges,
            changes.outcomes(),
        )?
    };
    super::document::write_regular_output(output, &edited, "-o takes")?;
    Ok(0)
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
