use std::collections::BTreeMap;
use std::ops::Range;

use serde::Deserialize;
use weavon::document_tools::AddressedDocument;
use weavon_ast::json::JsonWriter;
use weavon_core::locator::Locator;
use weavon_core::revision::{AddressMove, EditChange, Receipt, Sha256Digest};
use weavon_core::shared::stringify_blocks;
use weavon_core::{CompatMode, Context, FormatId, ProgressEvent, Stage, sniff_format};

use super::pipeline::input_bytes;
use super::{Failure, format_name, invalid};
use crate::base64;
use crate::session::Session;

/// The author and the date of a tracked change.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    not(feature = "office"),
    expect(dead_code, reason = "only the edit of a DOCX package reads the fields")
)]
struct TrackedChange {
    author: String,
    date: String,
}

/// The request of the `edit` operation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EditRequest {
    input: Option<String>,
    input_base64: Option<String>,
    from: Option<String>,
    source: Option<String>,
    old: String,
    new: String,
    #[serde(default)]
    replace_all: bool,
    address: Option<String>,
    expect_sha256: Option<String>,
    track_changes: Option<TrackedChange>,
}

/// Replaces the text `old` with `new` in a text document or a DOCX package,
/// and returns `{"output" or "output_base64", "receipt"}` as JSON.
///
/// `old` must occur one time, or the request sets `replace_all`. `address`
/// limits the edit of a text document to one block. `expect_sha256` refuses
/// an input with other bytes. `track_changes` makes the edit of a DOCX
/// package a tracked change.
pub(super) fn edit(request: EditRequest, session: &mut Session) -> Result<Vec<u8>, Failure> {
    let input = input_bytes(
        request.input.clone(),
        request.input_base64.as_deref(),
        session,
    )?;
    if request.old.is_empty() {
        return Err(invalid("old must not be empty."));
    }
    if let Some(expected) = &request.expect_sha256 {
        let expected: Sha256Digest = expected
            .parse()
            .map_err(|_| invalid("expect_sha256 must be 64 lowercase hexadecimal digits."))?;
        let current = Sha256Digest::of(&input);
        if expected != current {
            return Err(Failure::Convert(format!(
                "the input changed. Its SHA-256 is {current}, and the edit expects {expected}."
            )));
        }
    }
    let mut context = session.context(CompatMode::Native, None, BTreeMap::new());
    context.report_progress(&ProgressEvent::new(Stage::Read));
    context.check_deadline()?;
    let format =
        format_name(request.from.as_deref()).unwrap_or_else(|| sniff_format(&input).format);
    let (output, receipt) = if FormatId::from_name(format) == Some(FormatId::Docx) {
        edit_docx(&request, &input, &context)?
    } else {
        edit_text(&request, &input, &mut context)?
    };
    let mut writer = JsonWriter::with_capacity(output.len() + receipt.len() + 64);
    writer.object(|w| {
        match std::str::from_utf8(&output) {
            Ok(text) => w.field_str("output", text),
            Err(_) => w.field_str("output_base64", &base64::encode(&output)),
        };
        w.field("receipt", |w| {
            w.raw(receipt.trim_end());
        });
    });
    Ok(writer.into_string().into_bytes())
}

fn no_match(place: &str) -> Failure {
    invalid(format!("old does not occur in {place}."))
}

fn many_matches(place: &str, count: usize) -> Failure {
    invalid(format!(
        "old occurs {count} times in {place}. Give more text, or set replace_all."
    ))
}

#[cfg(feature = "office")]
fn edit_docx(
    request: &EditRequest,
    input: &[u8],
    context: &Context,
) -> Result<(Vec<u8>, String), Failure> {
    use weavon_archive::zip::ArchiveLimits;
    use weavon_docx::edit::{
        Attribution, DocxEditError, EditScope, EditTarget, TextEdit, edit_docx_text,
    };

    if request.address.is_some() {
        return Err(invalid(
            "address selects a block of a text document. For DOCX, give old with enough text for one match.",
        ));
    }
    let mut edit = TextEdit::new(
        EditTarget::WholeDocument(EditScope::Body),
        &request.old,
        &request.new,
    )
    .with_replace_all(request.replace_all);
    if let Some(change) = &request.track_changes {
        let by = Attribution::new(&change.author, &change.date)
            .map_err(|error| invalid(format!("track_changes: {error}.")))?;
        edit = edit.with_tracked_changes(by);
    }
    let source = request.source.as_deref().unwrap_or("-");
    let limits = ArchiveLimits::from_limits(&context.limits);
    let output = edit_docx_text(input, source, &edit, limits).map_err(|error| match error {
        DocxEditError::NoMatch => no_match("the document"),
        DocxEditError::ManyMatches { count, .. } => many_matches("the document", count),
        other => Failure::Convert(other.to_string()),
    })?;
    context.check_deadline()?;
    Ok((output.bytes, output.receipt.to_json()))
}

#[cfg(not(feature = "office"))]
fn edit_docx(_: &EditRequest, _: &[u8], _: &Context) -> Result<(Vec<u8>, String), Failure> {
    Err(invalid(
        "an edit of a DOCX file needs the \"office\" feature, and this module does not have it.",
    ))
}

fn edit_text(
    request: &EditRequest,
    input: &[u8],
    context: &mut Context,
) -> Result<(Vec<u8>, String), Failure> {
    if request.track_changes.is_some() {
        return Err(invalid("track_changes needs a DOCX input."));
    }
    let text = std::str::from_utf8(input)
        .ok()
        .filter(|_| !weavon_core::is_binary_input(input))
        .ok_or_else(|| invalid("edit changes UTF-8 text documents and DOCX files only."))?;
    let before = read(request, input, context)?;
    let range = match &request.address {
        Some(address) => block_range(&before, address, text)?,
        None => 0..text.len(),
    };
    let place = request.address.as_deref().unwrap_or("the document");
    let selection = text
        .get(range.clone())
        .ok_or_else(|| invalid("the block has no source range."))?;
    match selection.matches(&request.old).count() {
        0 => return Err(no_match(place)),
        count if count > 1 && !request.replace_all => return Err(many_matches(place, count)),
        count => {
            let added = request.new.len().saturating_mul(count);
            if added.saturating_add(text.len()) as u64 > context.limits.max_output_size {
                return Err(Failure::Convert(format!(
                    "the output is larger than the limit of {} bytes.",
                    context.limits.max_output_size
                )));
            }
        }
    }
    let mut edited = String::with_capacity(text.len());
    edited.push_str(&text[..range.start]);
    edited.push_str(&selection.replace(&request.old, &request.new));
    edited.push_str(&text[range.end..]);
    let after = read(request, edited.as_bytes(), context)?;
    let receipt = receipt(&before, &after);
    Ok((edited.into_bytes(), receipt.to_json()))
}

fn read(
    request: &EditRequest,
    input: &[u8],
    context: &mut Context,
) -> Result<AddressedDocument, Failure> {
    let mut read = |from| {
        AddressedDocument::read(
            input,
            request.source.as_deref(),
            from,
            false,
            false,
            context,
        )
    };
    Ok(read(format_name(request.from.as_deref()))?)
}

/// Returns the bytes of the block at `address` in the source text. The
/// ranges of a document count neither a byte order mark nor the `\r` of a
/// `\r\n` line end.
fn block_range(
    document: &AddressedDocument,
    address: &str,
    text: &str,
) -> Result<Range<usize>, Failure> {
    let index = document.resolve_block(address)?;
    let range = document
        .block_range(index)
        .ok_or_else(|| invalid("the block has no source range."))?;
    let mark = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut raw = range.start + mark..range.end + mark;
    for (at, _) in text.match_indices("\r\n") {
        if at >= raw.end {
            break;
        }
        if at < raw.start {
            raw.start += 1;
        }
        raw.end += 1;
    }
    Ok(raw)
}

/// Compares the blocks of the two revisions. The blocks before the first
/// change and after the last change keep their text.
fn receipt(before: &AddressedDocument, after: &AddressedDocument) -> Receipt {
    type Block = (Option<Locator>, Sha256Digest);
    let blocks = |document: &AddressedDocument| -> Vec<Block> {
        let blocks = document.document().blocks.iter().enumerate();
        blocks
            .map(|(index, block)| {
                let address = document.address(index).and_then(|text| text.parse().ok());
                let text = document
                    .block_range(index)
                    .and_then(|range| document.text()?.get(range).map(str::to_owned))
                    .unwrap_or_else(|| stringify_blocks(std::slice::from_ref(block)).into_string());
                (address, Sha256Digest::of(text.as_bytes()))
            })
            .collect()
    };
    let (old, new) = (blocks(before), blocks(after));
    let same = |(a, b): &(&Block, &Block)| a.1 == b.1;
    let start = old.iter().zip(&new).take_while(same).count();
    let rest = old.len().min(new.len()) - start;
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(rest)
        .take_while(same)
        .count();
    let (old_changed, new_changed) = (&old[start..old.len() - end], &new[start..new.len() - end]);

    let mut receipt = Receipt::new(before.revision().clone(), after.revision().clone());
    for index in 0..old_changed.len().max(new_changed.len()) {
        receipt
            .changes
            .extend(match (old_changed.get(index), new_changed.get(index)) {
                (Some((_, before)), Some((_, after))) if before == after => None,
                (Some((Some(locator), before)), Some((_, after))) => Some(EditChange::Replaced {
                    locator: locator.clone(),
                    before: *before,
                    after: *after,
                }),
                (Some((Some(locator), before)), None) => Some(EditChange::Removed {
                    locator: locator.clone(),
                    before: *before,
                }),
                (None, Some((Some(locator), after))) => Some(EditChange::Inserted {
                    locator: locator.clone(),
                    after: *after,
                }),
                _ => None,
            });
    }
    let tail = old[old.len() - end..].iter().zip(&new[new.len() - end..]);
    for ((old, _), (new, _)) in tail {
        if let (Some(old), Some(new)) = (old, new)
            && old != new
        {
            receipt
                .moves
                .push(AddressMove::new(old.clone(), new.clone()));
        }
    }
    receipt
}
