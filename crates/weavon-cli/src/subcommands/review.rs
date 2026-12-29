//! Send a Word copy and reconcile its changes against the authenticated local source.
mod package;
mod store;
use super::document::{
    LoadOptions, load_bytes, native_context, read_input, refuse_output_over_input, write_new_output,
};
use crate::{BoxError, Result};
use rm::{BlockKind, ReadBackBlock, Sha256Digest};
use weavon::ast::{Block, Pandoc};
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
fn send(input: &str, source: &[u8], output: &str) -> Result<i32> {
    let mut cx = native_context();
    let loaded = load_bytes(source, input, &LoadOptions::default(), &mut cx)?;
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
    let mut sent = blocks(&read_docx(candidate, TrackChanges::AcceptChanges)?);
    package::annotate(candidate, &mut sent)?;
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
    store::save(&bound, &key)?;
    write_new_output(output, &bytes)?;
    Ok(0)
}

fn collect_comments(docx: &[u8], returned: &mut [ReadBackBlock]) -> Result<()> {
    let marked = read_docx(docx, TrackChanges::AllChanges)?;
    if marked.blocks.len() == returned.len() {
        for (block, item) in marked.blocks.iter().zip(returned) {
            weavon::ast::walk::query_inlines(block, |inline| {
                if let weavon::ast::Inline::Span(span) = inline
                    && span.0.classes.as_slice() == ["comment-start"]
                {
                    let author = span
                        .0
                        .attributes
                        .iter()
                        .find(|(key, _)| key == "author")
                        .map(|(_, s)| s.to_string())
                        .unwrap_or_default();
                    item.comments.push(rm::Comment {
                        author,
                        text: weavon::shared::stringify(&span.1).into_string(),
                    });
                }
            });
        }
    }
    Ok(())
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
    let original = load_bytes(
        &bytes,
        source,
        &LoadOptions::default(),
        &mut native_context(),
    )?
    .doc;
    let accepted = read_docx(docx, TrackChanges::AcceptChanges)?;
    let comparison =
        weavon_align::doc_diff::diff(&original, &accepted, &Default::default(), &mut || true)
            .map_err(failed)?;
    if !comparison.complete {
        return Err(failed("The comparison budget ended."));
    }
    let mut local = blocks(&original);
    for (i, b) in local.iter_mut().enumerate() {
        b.source_locator = Some(format!("{source}#b{}", i + 1).parse().map_err(failed)?);
    }
    let mut returned = blocks(&accepted);
    if package::annotate(docx, &mut returned)? {
        collect_comments(docx, &mut returned)?;
    }
    let has_revisions = returned.iter().any(|b| !b.revision_ids.is_empty());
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
        splice(&bytes, &local, edits)?
    };
    super::document::write_regular_output(output, &edited, "-o takes")?;
    Ok(0)
}

fn splice(
    bytes: &[u8],
    blocks: &[ReadBackBlock],
    edits: Vec<&rm::EditProposal>,
) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(bytes).map_err(failed)?;
    let mut ranges = Vec::with_capacity(blocks.len());
    let mut start = 0;
    for block in blocks {
        let tail = &text[start..];
        let at = tail
            .find(&block.text)
            .ok_or_else(|| failed("The source anchor is missing."))?
            + start;
        let end = at + block.text.len();
        if block.text.is_empty()
            || !text[start..at].trim().is_empty() && block.kind != BlockKind::Heading
        {
            return Err(failed(
                "The source has markup that cannot be replaced safely.",
            ));
        }
        ranges.push(at..end);
        start = end;
    }
    let mut replacements = Vec::with_capacity(edits.len());
    for edit in edits {
        match &edit.op {
            rm::EditOp::ReplaceBlock { target, content } => {
                replacements.push((ranges[target.index].clone(), 0, content.text.clone()))
            }
            rm::EditOp::DeleteBlock { target } => {
                replacements.push((ranges[target.index].clone(), 0, String::new()))
            }
            rm::EditOp::InsertBlock { position, content } => {
                let at = position.after.as_ref().map_or(0, |b| ranges[b.index].end);
                let added = if at == 0 {
                    format!("{}\n\n", content.text)
                } else {
                    format!("\n\n{}", content.text)
                };
                replacements.push((at..at, position.sequence, added));
            }
        }
    }
    replacements.sort_by_key(|(r, seq, _)| (r.start, r.end, *seq));
    let mut out = Vec::with_capacity(bytes.len());
    let mut start = 0;
    for (range, _, value) in replacements {
        if range.start < start {
            return Err(failed("Two changes overlap."));
        }
        out.extend_from_slice(&bytes[start..range.start]);
        out.extend_from_slice(value.as_bytes());
        start = range.end;
    }
    out.extend_from_slice(&bytes[start..]);
    Ok(out)
}

pub(super) fn run(args: &[String]) -> Result<i32> {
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
