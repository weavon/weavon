use weavon::Context;
use weavon::document_tools::AddressedDocument;
use weavon_archive::zip::{ArchiveError, ArchiveLimits};
use weavon_ast::Text;
use weavon_core::shared::stringify_blocks;
use weavon_docx::edit::{DocxEditError, EditScope, EditTarget, TextEdit, edit_docx_text};

use super::{Edited, ambiguous, fits, no_match, over_limit};
use crate::mcp::Args;
use crate::mcp::document::parse_bytes;
use crate::mcp::tools::ToolError;
use crate::rpc::quote as q;

const PROBE: char = '\u{E000}';

pub(super) fn replace(
    path: &str,
    bytes: &[u8],
    old: &str,
    new: &str,
    a: Args<'_>,
    cx: &mut Context,
) -> Result<Edited, ToolError> {
    if a.str("address").or_else(|| a.str("analysis_id")).is_some() {
        return Err(ToolError::option(cold!(
            "`address` and `analysis_id` select a block of a text file only; for a DOCX file, give `old` with enough text for one match"
        )));
    }
    let mut edit = TextEdit::new(EditTarget::WholeDocument(EditScope::Body), old, new)
        .with_replace_all(a.flag("replace_all"));
    cx.check_deadline()?;
    let limits = ArchiveLimits {
        max_input: u64::MAX,
        ..ArchiveLimits::from_limits(&cx.limits)
    };
    let output =
        edit_docx_text(bytes, path, &edit, limits).map_err(|error| refusal(path, &error))?;
    cx.check_deadline()?;
    if !fits(output.bytes.len(), cx) {
        return Err(over_limit("edited file", cx));
    }
    let count = output.receipt.changes.len();
    const MIN_DOCX_CHANGE_BYTES: u64 = 3;
    let min_change_bytes = (count as u64)
        .saturating_mul(MIN_DOCX_CHANGE_BYTES)
        .saturating_sub(1);
    if min_change_bytes > cx.limits.max_output_size {
        return Err(over_limit("list of changes", cx));
    }
    let mut changes_json = String::new();
    if count > 0 {
        edit.new = PROBE.to_string();
        changes_json = edit_docx_text(bytes, path, &edit, limits)
            .ok()
            .and_then(|probe| changed_blocks(path, bytes, &probe.bytes, old, a, cx))
            .unwrap_or_else(|| vec!["{}"; count].join(","));
        cx.check_deadline()?;
    }
    if !fits(changes_json.len(), cx) {
        return Err(over_limit("list of changes", cx));
    }
    Ok(Edited {
        bytes: output.bytes,
        changes_json,
    })
}

fn changed_blocks(
    path: &str,
    source: &[u8],
    probe: &[u8],
    old: &str,
    a: Args<'_>,
    cx: &mut Context,
) -> Option<String> {
    let source = parse_bytes(Some(path), source, a, cx).ok()?;
    let max_input = std::mem::replace(&mut cx.limits.max_input_size, u64::MAX);
    let probe = parse_bytes(Some(path), probe, a, cx);
    cx.limits.max_input_size = max_input;
    let probe = probe.ok()?;
    let texts = |document: &AddressedDocument| -> Vec<Text> {
        let blocks = document.document().blocks.iter();
        blocks
            .map(|block| stringify_blocks(std::slice::from_ref(block)))
            .collect()
    };
    let (before, mut after) = (texts(&source), texts(&probe));
    if before.len() != after.len() && old.trim().is_empty() {
        after.retain(|text| !text.chars().all(|c| c == PROBE || c.is_whitespace()));
    }
    if before.len() != after.len() {
        return None;
    }
    let addresses: Vec<String> = (before.iter().zip(&after))
        .enumerate()
        .filter(|(_, (before, after))| before != after)
        .filter_map(|(index, _)| source.address(index))
        .map(|address| weavon_data::concat3(r#"{"address":"#, &q(&address), "}"))
        .collect();
    (!addresses.is_empty()).then(|| addresses.join(","))
}

#[cold]
#[inline(never)]
fn refusal(path: &str, error: &DocxEditError) -> ToolError {
    let code = match error {
        DocxEditError::NoMatch => return no_match(path),
        DocxEditError::ManyMatches { count, .. } => return ambiguous(path, *count),
        DocxEditError::Replace(error) => return ToolError::option(error.to_string()),
        DocxEditError::Verify { .. } => "E_INTERNAL",
        DocxEditError::Archive(
            ArchiveError::InputTooLarge { .. }
            | ArchiveError::TooManyEntries { .. }
            | ArchiveError::EntryTooLarge { .. }
            | ArchiveError::TotalTooLarge { .. }
            | ArchiveError::CompressionRatioExceeded { .. },
        ) => "E_LIMIT",
        _ => "E_PARSE",
    };
    ToolError::new(code, weavon_ast::join_text!(path, ": ", error)).untrusted()
}

#[cfg(test)]
mod tests;
