use weavon_archive::xml::{XmlOptions, parse};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveOverlay};
use weavon_ast::SortCold as _;
use weavon_core::revision::{AddressMove, EditChange, Receipt, Revision, Sha256Digest};

use super::error::{DocxEditError, EditResult};
use super::index::{DocxParagraph, PartKind, index_part, xml_limits};
use super::output::{push_parts, push_u64};

mod central;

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
    /// The new parts, in archive order after the source entries.
    pub added_parts: Vec<String>,
    /// The number of ZIP entries that are byte copies of the source.
    pub untouched_entries: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Origin {
    pub(super) source_paragraph: Option<usize>,
    pub(super) text_sha256: Sha256Digest,
}

pub(super) struct PartEdit<'p> {
    pub(super) path: String,
    pub(super) kind: PartKind,
    pub(super) source_bytes: Option<&'p [u8]>,
    pub(super) base: &'p [DocxParagraph],
    pub(super) bytes: Vec<u8>,
    pub(super) origins: Vec<Origin>,
}

struct Written<'p> {
    path: String,
    kind: PartKind,
    base: &'p [DocxParagraph],
    digest: Sha256Digest,
    origins: Vec<Origin>,
}

pub(super) fn publish(
    source: &[u8],
    base: &Revision,
    edits: Vec<PartEdit<'_>>,
    limits: ArchiveLimits,
) -> EditResult<DocxEditOutput> {
    let edits: Vec<_> = edits
        .into_iter()
        .filter(|edit| edit.source_bytes != Some(edit.bytes.as_slice()))
        .collect();
    if edits.is_empty() {
        return Ok(DocxEditOutput {
            bytes: source.to_vec(),
            receipt: Receipt::new(base.clone(), base.clone()),
            modified_parts: Vec::new(),
            added_parts: Vec::new(),
            untouched_entries: Archive::open(source, limits)?.len(),
        });
    }
    let mut paths: Vec<String> = edits.iter().map(|edit| edit.path.clone()).collect();
    paths.sort_cold();
    paths.dedup();
    if paths.len() != edits.len() {
        return Err(DocxEditError::verify_box(
            None,
            "the edit changes one part twice",
        ));
    }
    let mut added: Vec<String> = edits
        .iter()
        .filter(|edit| edit.source_bytes.is_none())
        .map(|edit| edit.path.clone())
        .collect();
    added.sort_cold();
    let mut overlay = ArchiveOverlay::open(source, limits)?;
    let mut parts = Vec::with_capacity(edits.len());
    for edit in edits {
        let PartEdit {
            path,
            kind,
            source_bytes,
            base,
            bytes,
            origins,
        } = edit;
        let digest = Sha256Digest::of(&bytes);
        match source_bytes {
            Some(_) => overlay.replace(path.clone(), bytes)?,
            None => overlay.add(path.clone(), bytes)?,
        }
        parts.push(Written {
            path,
            kind,
            base,
            digest,
            origins,
        });
    }
    let output = overlay.write()?;
    let changed = sorted_names(&output.changed_parts);
    let new = sorted_names(&output.added_parts);
    let added = sorted_names(&added);
    let replaced: Vec<&str> = paths
        .iter()
        .map(String::as_str)
        .filter(|path| added.binary_search(path).is_err())
        .collect();
    if changed != replaced || new != added || !output.removed_parts.is_empty() {
        return Err(DocxEditError::verify_box(
            None,
            "the written package does not change exactly the edited parts",
        ));
    }
    let mut written = Archive::open(&output.bytes, limits)?;
    let untouched_entries = check_copies(source, &written, &replaced, &output.added_parts, limits)?;
    if untouched_entries != output.kept_count {
        return Err(DocxEditError::verify_box(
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
    for part in &parts {
        let paragraphs = check_part(&mut written, &base.source_id, part, limits)?;
        record_changes(&mut receipt, part.base, &paragraphs, &part.origins);
    }
    Ok(DocxEditOutput {
        bytes: output.bytes,
        receipt,
        modified_parts: output.changed_parts,
        added_parts: output.added_parts,
        untouched_entries,
    })
}

fn sorted_names(names: &[String]) -> Vec<&str> {
    let mut set: Vec<&str> = names.iter().map(String::as_str).collect();
    set.sort_cold();
    set.dedup();
    set
}

fn check_copies(
    source: &[u8],
    written: &Archive<'_>,
    changed: &[&str],
    added: &[String],
    limits: ArchiveLimits,
) -> EditResult<usize> {
    let source = Archive::open(source, limits)?;
    if source.len() + added.len() != written.len() {
        let mut msg = String::from("the written package has ");
        push_u64(&mut msg, written.len() as u64);
        msg.push_str(" entries, and the source has ");
        push_u64(&mut msg, source.len() as u64);
        msg.push_str(" and the edit adds ");
        push_u64(&mut msg, added.len() as u64);
        return Err(DocxEditError::verify_owned(None, msg));
    }
    for (entry, name) in written.raw_entries().skip(source.len()).zip(added) {
        if entry?.name() != name.as_bytes() {
            return Err(DocxEditError::verify_box(
                Some(name),
                "an added part is not after the source entries",
            ));
        }
    }
    let mut untouched = 0;
    for (old, new) in source.raw_entries().zip(written.raw_entries()) {
        let (old, new) = (old?, new?);
        let name = String::from_utf8_lossy(old.name());
        if old.name() != new.name() {
            return Err(DocxEditError::verify_box(
                Some(&name),
                "the written entry at this position has another name",
            ));
        }
        if std::str::from_utf8(old.name()).is_ok_and(|name| changed.contains(&name)) {
            continue;
        }
        let same = old.local_header() == new.local_header()
            && old.data() == new.data()
            && old.data_descriptor() == new.data_descriptor()
            && central::moved(old.central_header(), new.local_header_offset()).as_deref()
                == Some(new.central_header());
        if !same {
            return Err(DocxEditError::verify_box(
                Some(&name),
                "the written entry is not a byte copy of the source entry",
            ));
        }
        untouched += 1;
    }
    Ok(untouched)
}

fn check_part(
    written: &mut Archive<'_>,
    source_id: &str,
    part: &Written<'_>,
    limits: ArchiveLimits,
) -> EditResult<Vec<DocxParagraph>> {
    let path = part.path.as_str();
    let bytes = written.read(path)?.ok_or_else(|| {
        DocxEditError::verify_box(Some(path), "the written package has no such part")
    })?;
    if Sha256Digest::of(&bytes) != part.digest {
        return Err(DocxEditError::verify_box(
            Some(path),
            "the written part is not the edited part",
        ));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| DocxEditError::verify_box(Some(path), "the part is not UTF-8"))?;
    parse(text, &xml_limits(limits), XmlOptions::default()).map_err(|error| {
        let mut msg = String::new();
        push_parts(
            &mut msg,
            &["the part does not parse as XML (", &error.to_string(), ")"],
        );
        DocxEditError::verify_owned(Some(path), msg)
    })?;
    let (_, paragraphs) = index_part(source_id, path, part.kind, &bytes)
        .map_err(|error| DocxEditError::verify_owned(Some(path), error.to_string()))?;
    if paragraphs.len() != part.origins.len() {
        let mut msg = String::from("the part has ");
        push_u64(&mut msg, paragraphs.len() as u64);
        msg.push_str(" paragraphs, and the edit made ");
        push_u64(&mut msg, part.origins.len() as u64);
        return Err(DocxEditError::verify_owned(Some(path), msg));
    }
    for (paragraph, origin) in paragraphs.iter().zip(&part.origins) {
        if paragraph.text_sha256 != origin.text_sha256 {
            let mut msg = String::from("block ");
            push_u64(&mut msg, u64::from(paragraph.block_number.get()));
            msg.push_str(" does not have the text of the edit");
            return Err(DocxEditError::verify_owned(Some(path), msg));
        }
    }
    Ok(paragraphs)
}

fn record_changes(
    receipt: &mut Receipt,
    base: &[DocxParagraph],
    after: &[DocxParagraph],
    origins: &[Origin],
) {
    let mut kept = vec![false; base.len()];
    for (paragraph, origin) in after.iter().zip(origins) {
        let first_copy = origin.source_paragraph.and_then(|at| {
            kept.get_mut(at).and_then(|seen| {
                let first = !*seen;
                *seen = true;
                first.then(|| base.get(at)).flatten()
            })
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
