//! Loss report assembly and output for `weavon` conversions.

use std::path::Path;

use weavon::ast::Pandoc;
use weavon::{Context, DiagnosticFormat, TrackChanges};

use super::output::{self, create_parent_dirs};
use super::{Converted, write_error};
use crate::Result;

/// The loss events and raw source snapshots that a conversion collects before
/// the writer runs.
#[derive(Default)]
pub(super) struct LossCapture {
    pub(super) source: String,
    pub(super) target: String,
    /// The writer that makes the output: the target, or for PDF output
    /// the intermediate writer of the PDF engine (`embedded` for the
    /// embedded engine).
    pub(super) writer: String,
    pub(super) events: Vec<weavon::audit::LossEvent>,
    /// Raw source snapshots `(name, format, bytes)` for independent inventory.
    pub(super) sources: Vec<(String, String, Vec<u8>)>,
    /// Reader flags relevant to inventory (`track_changes`, `x_hidden`, `x_notes`).
    pub(super) reader_flags: (TrackChanges, bool, bool),
    /// `true` when the writer replayed the source Office package verbatim.
    pub(super) replayed: bool,
    /// `true` when standalone output was requested (or implied by target).
    pub(super) standalone: bool,
    /// The document that the embedded PDF engine wrote. Its warnings name
    /// a node of it (see [`weavon::audit::fold_context_messages`]).
    pub(super) doc: Option<Pandoc>,
}

/// Makes the loss report of a conversion: the events of the reader and the
/// document tree, the events of the log and diagnostics, and the independent
/// source inventory verified against the actual written output bytes.
#[cold]
#[inline(never)]
pub(super) fn loss_report_of(
    loss: LossCapture,
    converted: &Converted,
    context: &Context,
) -> Result<weavon::audit::LossReport> {
    let LossCapture {
        source,
        target,
        mut events,
        sources,
        reader_flags: (track_changes, include_hidden, include_notes),
        replayed,
        standalone,
        doc,
        ..
    } = loss;
    events.extend(weavon::audit::fold_context_messages(context, doc.as_ref()));
    let owned_chunks;
    let output_bytes: &[u8] = match converted {
        Converted::Bytes(bytes) | Converted::Ansi(bytes) | Converted::ChunkedHtml(bytes) => bytes,
        Converted::Chunks(chunks) => {
            owned_chunks = output::chunks_to_bytes(chunks);
            &owned_chunks
        }
        Converted::Streamed | Converted::Targets { .. } => &[],
    };
    let mut source_inputs = Vec::with_capacity(sources.len());
    for (name, format, bytes) in &sources {
        source_inputs.push(weavon::audit::SourceInput {
            name,
            format,
            bytes,
        });
    }
    let artifact = weavon::audit::OutputArtifact {
        format: &target,
        bytes: output_bytes,
        replayed_package: replayed,
        layout_verified: false,
    };
    let (inventory, extra_events) = weavon::audit::inspect_conversion_flags(
        &source_inputs,
        &artifact,
        track_changes,
        include_hidden,
        include_notes,
        standalone,
        &events,
        context,
    )?;
    events.extend(extra_events);
    Ok(weavon::audit::LossReport::new(source, target, events).with_inventory(inventory))
}

/// Writes the loss report to the file of `--loss-report-file`, else to
/// standard error.
#[cold]
#[inline(never)]
pub(super) fn emit_loss_report(
    report: &weavon::audit::LossReport,
    format: DiagnosticFormat,
    native: &crate::native::NativeSettings,
) -> Result<()> {
    match &native.loss_report_file {
        Some(path) => {
            let text = report.render(format, false, weavon::WEAVON_VERSION);
            crate::memory::child::record_output(Path::new(path));
            create_parent_dirs(path)?;
            std::fs::write(path, text).map_err(|error| write_error(path, "withFile", &error))
        }
        None => {
            let _ = if format == DiagnosticFormat::Human {
                crate::stderr::styled(
                    &report.render_terminal(crate::terminal::stderr_surface().styled()),
                )
            } else {
                crate::stderr::text(&report.render(format, false, weavon::WEAVON_VERSION))
            };
            Ok(())
        }
    }
}
