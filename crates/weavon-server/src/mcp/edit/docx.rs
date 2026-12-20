use weavon::Context;
use weavon::document_tools::AddressedDocument;
use weavon_archive::zip::{ArchiveError, ArchiveLimits};
use weavon_core::shared::stringify_blocks;
use weavon_docx::edit::{DocxEditError, EditScope, EditTarget, TextEdit, edit_docx_text};

use super::{Edited, ambiguous, fits, no_match, over_limit};
use crate::mcp::Args;
use crate::mcp::document::parse_bytes;
use crate::mcp::tools::ToolError;
use crate::rpc::quote as q;

pub(super) fn replace(
    path: &str,
    bytes: &[u8],
    old: &str,
    new: &str,
    a: Args<'_>,
    cx: &mut Context,
) -> Result<Edited, ToolError> {
    if a.str("address").or_else(|| a.str("analysis_id")).is_some() {
        return Err(ToolError::option(
            "`address` and `analysis_id` select a block of a text file only; for a DOCX file, give `old` with enough text for one match",
        ));
    }
    let edit = TextEdit::new(EditTarget::WholeDocument(EditScope::Body), old, new)
        .with_replace_all(a.flag("replace_all"));
    cx.check_deadline()?;
    let output = edit_docx_text(bytes, path, &edit, ArchiveLimits::from_limits(&cx.limits))
        .map_err(|error| refusal(path, &error))?;
    cx.check_deadline()?;
    if !fits(output.bytes.len(), cx) {
        return Err(over_limit("edited file", cx));
    }
    let before = parse_bytes(Some(path), bytes, a, cx).ok();
    let after = parse_bytes(Some(path), &output.bytes, a, cx).ok();
    cx.check_deadline()?;
    let changes_json = addressed_changes(before.as_ref(), after.as_ref())
        .unwrap_or_else(|| vec!["{}"; output.receipt.changes.len()].join(","));
    if !fits(changes_json.len(), cx) {
        return Err(over_limit("list of changes", cx));
    }
    Ok(Edited {
        bytes: output.bytes,
        changes_json,
    })
}

fn addressed_changes(
    before: Option<&AddressedDocument>,
    after: Option<&AddressedDocument>,
) -> Option<String> {
    let before = before?;
    let (old, new) = (&before.document().blocks, &after?.document().blocks);
    if old.len() != new.len() {
        return None;
    }
    let text = |block| stringify_blocks(std::slice::from_ref(block));
    let addresses: Vec<String> = (old.iter().zip(new))
        .enumerate()
        .filter(|(_, (old, new))| text(old) != text(new))
        .filter_map(|(index, _)| before.address(index))
        .map(|address| format!(r#"{{"address":{}}}"#, q(&address)))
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
    ToolError::new(code, format!("{path}: {error}")).untrusted()
}

#[cfg(test)]
mod tests;
