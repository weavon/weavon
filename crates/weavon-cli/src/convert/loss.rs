//! Loss report assembly and output for `weavon` conversions.

use std::borrow::Cow;
use std::path::Path;

use weavon::ast::Pandoc;
use weavon::{Context, DiagnosticFormat, ReaderOptions};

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
    /// Reader options active for this run.
    pub(super) reader_options: Option<Box<ReaderOptions>>,
    /// `true` when the writer replayed the source Office package verbatim.
    pub(super) replayed: bool,
    /// The document that the embedded PDF engine wrote. Its warnings name
    /// a node of it (see [`weavon::audit::fold_context_messages`]).
    pub(super) doc: Option<Pandoc>,
}

pub(super) fn converted_bytes(converted: &Converted) -> Cow<'_, [u8]> {
    match converted {
        Converted::Bytes(bytes) | Converted::Ansi(bytes) | Converted::ChunkedHtml(bytes) => {
            Cow::Borrowed(bytes)
        }
        Converted::Chunks(chunks) => Cow::Owned(output::chunks_to_bytes(chunks)),
        Converted::Streamed | Converted::Targets { .. } => Cow::Borrowed(&[]),
    }
}

/// Makes the loss report of a conversion: the events of the reader and the
/// document tree, the events of the log and diagnostics, and the independent
/// source inventory verified against the actual written output bytes.
#[cold]
#[inline(never)]
pub(super) fn loss_report_of(
    loss: LossCapture,
    output_bytes: &[u8],
    context: &Context,
) -> Result<weavon::audit::LossReport> {
    let LossCapture {
        source,
        target,
        mut events,
        sources,
        reader_options,
        replayed,
        doc,
        ..
    } = loss;
    events.extend(weavon::audit::fold_context_messages(context, doc.as_ref()));
    let source_inputs: Vec<weavon::audit::SourceInput<'_>> = sources
        .iter()
        .map(|(name, format, bytes)| weavon::audit::SourceInput {
            name,
            format,
            bytes,
        })
        .collect();
    let artifact = weavon::audit::OutputArtifact {
        format: &target,
        bytes: output_bytes,
        replayed_package: replayed,
        layout_verified: false,
    };
    let opts = reader_options.map(|b| *b).unwrap_or_default();
    let (inventory, extra_events) =
        weavon::audit::inspect_conversion(&source_inputs, &artifact, &opts, &events, context)?;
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
