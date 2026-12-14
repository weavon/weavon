use std::collections::BTreeSet;
use std::num::NonZeroU32;

use weavon_archive::ooxml::{Dialect, extract_run_text};
use weavon_archive::xml::{XmlLimits, XmlOptions, parse};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveOverlay, RawEntry};
use weavon_core::revision::{AddressMove, EditChange, Receipt, Revision, Sha256Digest};

use super::error::DocxEditError;
use super::index::{DocxParagraph, index_part};

/// The byte offset of the local header offset in a central directory header
/// (APPNOTE.TXT 4.3.12).
const LOCAL_HEADER_OFFSET_AT: usize = 42;

/// The result of an edit that passed the check before publish.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocxEditOutput {
    /// The ZIP bytes of the edited package.
    pub bytes: Vec<u8>,
    /// The revisions before and after the edit, each changed paragraph, and
    /// each paragraph with a new block number.
    pub receipt: Receipt,
    /// The changed parts, in archive order.
    pub modified_parts: Vec<String>,
    /// The number of ZIP entries that are byte copies of the source.
    pub untouched_entries: usize,
}

/// The text that a scope of a written part must have.
pub(super) enum TextScope {
    /// The run text of the whole part.
    Part,
    /// The run text of one paragraph of the part.
    Block(NonZeroU32),
}

/// The text that the check before publish expects in a written part.
pub(super) struct ExpectedText {
    pub(super) scope: TextScope,
    pub(super) text: String,
}

/// The new bytes of one part.
pub(super) struct PartEdit<'p> {
    pub(super) path: String,
    /// The bytes of the part in the source.
    pub(super) base_bytes: &'p [u8],
    /// The paragraphs of the part in the source.
    pub(super) base: &'p [DocxParagraph],
    pub(super) bytes: Vec<u8>,
    /// For each paragraph of the new part, in document order, the position
    /// in `base` of the paragraph that it comes from. `None` is a new
    /// paragraph. A position that occurs again is a copy.
    pub(super) origins: Vec<Option<usize>>,
    pub(super) expected: Vec<ExpectedText>,
}

/// Writes the parts of `edits` over a copy of `source`, checks the copy, and
/// returns it with its receipt. An edit with the bytes of the source part
/// changes nothing.
///
/// The check opens the written package again. Each entry that the edit does
/// not change must have the local header, the data, the data descriptor, and
/// the central header of the source entry, with only the local header offset
/// moved. Each changed part must parse as XML, have one origin for each
/// paragraph, and hold each expected text.
pub(super) fn publish(
    source: &[u8],
    base: &Revision,
    edits: Vec<PartEdit<'_>>,
    limits: ArchiveLimits,
) -> Result<DocxEditOutput, DocxEditError> {
    let edits: Vec<_> = edits
        .into_iter()
        .filter(|edit| edit.bytes != edit.base_bytes)
        .collect();
    let paths: BTreeSet<&str> = edits.iter().map(|edit| edit.path.as_str()).collect();
    if paths.len() != edits.len() {
        return Err(DocxEditError::verify(
            None,
            "the edit changes one part twice",
        ));
    }
    let mut overlay = ArchiveOverlay::open(source, limits)?;
    for edit in &edits {
        overlay.replace(edit.path.clone(), edit.bytes.clone())?;
    }
    let output = overlay.write()?;
    let changed: BTreeSet<&str> = output.changed_parts.iter().map(String::as_str).collect();
    if changed != paths || !output.added_parts.is_empty() || !output.removed_parts.is_empty() {
        return Err(DocxEditError::verify(
            None,
            "the written package does not change exactly the edited parts",
        ));
    }
    let mut written = Archive::open(&output.bytes, limits)?;
    let untouched_entries = check_copies(source, &written, &paths, limits)?;
    if untouched_entries != output.kept_count {
        return Err(DocxEditError::verify(
            None,
            "the count of copied entries is not the count of the writer",
        ));
    }
    let result = Revision::new(
        base.source_id.clone(),
        Sha256Digest::of(&output.bytes),
        base.analysis.clone(),
    );
    let mut receipt = Receipt::new(base.clone(), result);
    for edit in &edits {
        let paragraphs = check_part(&mut written, &base.source_id, edit)?;
        record_changes(&mut receipt, edit.base, &paragraphs, &edit.origins);
    }
    Ok(DocxEditOutput {
        bytes: output.bytes,
        receipt,
        modified_parts: output.changed_parts,
        untouched_entries,
    })
}

/// Checks that each entry of `written` outside `changed` is a byte copy of
/// the source entry at the same position, and returns the number of these
/// entries.
fn check_copies(
    source: &[u8],
    written: &Archive<'_>,
    changed: &BTreeSet<&str>,
    limits: ArchiveLimits,
) -> Result<usize, DocxEditError> {
    let source = Archive::open(source, limits)?;
    if source.len() != written.len() {
        return Err(DocxEditError::verify(
            None,
            format!(
                "the written package has {} entries, and the source has {}",
                written.len(),
                source.len()
            ),
        ));
    }
    let mut untouched = 0;
    for (old, new) in source.raw_entries().zip(written.raw_entries()) {
        let (old, new) = (old?, new?);
        let name = String::from_utf8_lossy(old.name());
        if old.name() != new.name() {
            return Err(DocxEditError::verify(
                Some(&name),
                "the written entry at this position has another name",
            ));
        }
        if changed.contains(name.as_ref()) {
            continue;
        }
        let same = old.local_header() == new.local_header()
            && old.data() == new.data()
            && old.data_descriptor() == new.data_descriptor()
            && same_central_header(&old, &new);
        if !same {
            return Err(DocxEditError::verify(
                Some(&name),
                "the written entry is not a byte copy of the source entry",
            ));
        }
        untouched += 1;
    }
    Ok(untouched)
}

/// Returns `true` when the central headers of `old` and `new` differ only in
/// the field that holds the local header offset. That field is the 32-bit
/// field at byte 42, or an 8-byte value of the ZIP64 extra field.
fn same_central_header(old: &RawEntry<'_>, new: &RawEntry<'_>) -> bool {
    let (a, b) = (old.central_header(), new.central_header());
    if a.len() != b.len() {
        return false;
    }
    let differ: Vec<usize> = a
        .iter()
        .zip(b)
        .enumerate()
        .filter(|(_, (x, y))| x != y)
        .map(|(at, _)| at)
        .collect();
    let (Some(&first), Some(&last)) = (differ.first(), differ.last()) else {
        return true;
    };
    let old_offset = old.local_header_offset().to_le_bytes();
    let new_offset = new.local_header_offset().to_le_bytes();
    let holds_offsets = |start: usize, width: usize| {
        first >= start
            && last < start + width
            && a.get(start..start + width) == old_offset.get(..width)
            && b.get(start..start + width) == new_offset.get(..width)
    };
    holds_offsets(LOCAL_HEADER_OFFSET_AT, 4)
        || (LOCAL_HEADER_OFFSET_AT + 4..a.len()).any(|start| holds_offsets(start, 8))
}

/// Reads the written part of `edit`, checks it, and returns its paragraphs.
fn check_part(
    written: &mut Archive<'_>,
    source_id: &str,
    edit: &PartEdit<'_>,
) -> Result<Vec<DocxParagraph>, DocxEditError> {
    let path = edit.path.as_str();
    let fail = |detail: String| DocxEditError::verify(Some(path), detail);
    let bytes = written
        .read(path)?
        .ok_or_else(|| fail("the written package has no such part".to_owned()))?;
    if bytes != edit.bytes {
        return Err(fail("the written part is not the edited part".to_owned()));
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| fail("the part is not UTF-8".to_owned()))?;
    parse(text, &XmlLimits::default(), XmlOptions::default())
        .map_err(|error| fail(format!("the part does not parse as XML ({error})")))?;
    let (_, paragraphs) =
        index_part(source_id, path, &bytes).map_err(|error| fail(error.to_string()))?;
    if paragraphs.len() != edit.origins.len() {
        return Err(fail(format!(
            "the part has {} paragraphs, and the edit made {}",
            paragraphs.len(),
            edit.origins.len()
        )));
    }
    for expected in &edit.expected {
        let actual = match expected.scope {
            TextScope::Part => extract_run_text(&bytes, 0..bytes.len(), Dialect::Word)
                .map(|run_text| run_text.text().to_owned())
                .map_err(|error| fail(error.to_string()))?,
            TextScope::Block(block) => paragraphs
                .iter()
                .find(|paragraph| paragraph.block_number == block)
                .map(|paragraph| paragraph.text.clone())
                .ok_or_else(|| fail(format!("the part has no block {block}")))?,
        };
        if actual != expected.text {
            return Err(fail("the text of the part is not the new text".to_owned()));
        }
    }
    Ok(paragraphs)
}

/// Adds the changes and the moves of one part to `receipt`. A paragraph that
/// comes from a source paragraph replaces it when its text changed, and moves
/// it when its block number changed. A second copy of a source paragraph and
/// a paragraph with no origin are inserted. A source paragraph with no copy
/// is removed.
fn record_changes(
    receipt: &mut Receipt,
    base: &[DocxParagraph],
    after: &[DocxParagraph],
    origins: &[Option<usize>],
) {
    let mut kept = vec![false; base.len()];
    for (paragraph, origin) in after.iter().zip(origins) {
        let first_copy = origin.and_then(|at| {
            let seen = kept.get_mut(at)?;
            let first = !*seen;
            *seen = true;
            first.then(|| base.get(at)).flatten()
        });
        match first_copy {
            Some(old) => {
                if old.text_sha256 != paragraph.text_sha256 {
                    receipt.changes.push(EditChange::Replaced {
                        locator: old.locator.clone(),
                        before: old.text_sha256,
                        after: paragraph.text_sha256,
                    });
                }
                if old.block_number != paragraph.block_number {
                    receipt.moves.push(AddressMove::new(
                        old.locator.clone(),
                        paragraph.locator.clone(),
                    ));
                }
            }
            None => receipt.changes.push(EditChange::Inserted {
                locator: paragraph.locator.clone(),
                after: paragraph.text_sha256,
            }),
        }
    }
    for (old, kept) in base.iter().zip(kept) {
        if !kept {
            receipt.changes.push(EditChange::Removed {
                locator: old.locator.clone(),
                before: old.text_sha256,
            });
        }
    }
}

#[cfg(test)]
mod tests;
