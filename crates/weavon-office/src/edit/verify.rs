use weavon_archive::xml::{XmlBudget, XmlLimits};
use weavon_archive::zip::{Archive, ArchiveLimits, OverlayOutput, RawEntry};
use weavon_core::{BinaryReader, Context, Limits, ReaderOptions};

use super::types::{EditResult, verify_failed};
use crate::package::PartXml;

/// The ZIP64 extended information extra field (APPNOTE.TXT 4.5.3).
const ZIP64_EXTRA_ID: u16 = 0x0001;
/// A 32-bit field with this value has its value in the ZIP64 extra field.
const SENTINEL32: u32 = u32::MAX;
const CENTRAL_LEN: usize = 46;
const VERSION_NEEDED_AT: usize = 6;
const COMPRESSED_AT: usize = 20;
const UNCOMPRESSED_AT: usize = 24;
const NAME_LEN_AT: usize = 28;
const EXTRA_LEN_AT: usize = 30;
const COMMENT_LEN_AT: usize = 32;
const LOCAL_HEADER_OFFSET_AT: usize = 42;
const ZIP64_VERSION: u16 = 45;

pub(super) fn output_limits(limits: &Limits) -> Limits {
    Limits {
        max_input_size: limits.max_input_size.max(limits.max_output_size),
        ..*limits
    }
}

pub(super) fn package(
    input: &[u8],
    written: &OverlayOutput,
    limits: &Limits,
    reader: &dyn BinaryReader,
) -> EditResult<usize> {
    let output_limits = output_limits(limits);
    let failed = |what: &str, detail: &dyn std::fmt::Display| {
        verify_failed(format!("The output {what}: {detail}"))
    };
    let source = Archive::open(input, ArchiveLimits::from_limits(limits))
        .map_err(|error| failed("source does not open", &error))?;
    let mut output = Archive::open(&written.bytes, ArchiveLimits::from_limits(&output_limits))
        .map_err(|error| failed("does not open as an archive", &error))?;
    let before = raw_entries(&source)?;
    let after = raw_entries(&output)?;
    let mut after_entries = after.iter();
    let mut untouched = 0;
    let named = |list: &[String], entry: &RawEntry<'_>| {
        list.iter().any(|name| name.as_bytes() == entry.name())
    };
    for entry in &before {
        let name = String::from_utf8_lossy(entry.name());
        if named(&written.removed_parts, entry) {
            continue;
        }
        let copy = after_entries
            .next()
            .filter(|copy| copy.name() == entry.name())
            .ok_or_else(|| failed("lost the entry", &name))?;
        if named(&written.changed_parts, entry) {
            continue;
        }
        if copy.local_header() != entry.local_header()
            || copy.data() != entry.data()
            || copy.data_descriptor() != entry.data_descriptor()
            || !same_central_header(entry, copy)
        {
            return Err(failed("changed the bytes of the untouched entry", &name));
        }
        untouched += 1;
    }
    let added: Vec<&[u8]> = after_entries.map(RawEntry::name).collect();
    if !added
        .iter()
        .copied()
        .eq(written.added_parts.iter().map(String::as_bytes))
    {
        let added: Vec<_> = added
            .iter()
            .map(|name| String::from_utf8_lossy(name))
            .collect();
        return Err(failed(
            "has other added entries than the edit",
            &added.join(", "),
        ));
    }
    let budget = XmlBudget::new(XmlLimits::from_limits(&output_limits));
    for name in written.changed_parts.iter().chain(&written.added_parts) {
        if !(has_extension(name, ".xml") || has_extension(name, ".rels")) {
            continue;
        }
        let bytes = output
            .read(name)
            .map_err(|error| failed("part does not read", &error))?
            .unwrap_or_default();
        PartXml::from_bytes(&bytes, &budget)
            .map_err(|error| failed(&format!("part {name} is not valid XML"), &error))?;
    }
    if let Err(error) = read_with(reader, &written.bytes, &output_limits)
        && read_with(reader, input, limits).is_ok()
    {
        return Err(failed("does not read", &error));
    }
    Ok(untouched)
}

/// OPC compares part names without case of ASCII letters, so `.XML` is an
/// XML part too.
fn has_extension(name: &str, extension: &str) -> bool {
    name.len()
        .checked_sub(extension.len())
        .and_then(|at| name.get(at..))
        .is_some_and(|end| end.eq_ignore_ascii_case(extension))
}

/// A byte copy of an entry at another position has another local header
/// offset in its central header. An offset that is too large for its field
/// moves into the ZIP64 extra field, and the version needed to extract
/// becomes 4.5.
fn same_central_header(entry: &RawEntry<'_>, copy: &RawEntry<'_>) -> bool {
    let (before, after) = (entry.central_header(), copy.central_header());
    let in_zip64 = |header| le_u32(header, LOCAL_HEADER_OFFSET_AT) == Some(SENTINEL32);
    if !in_zip64(before) && !in_zip64(after) {
        let offset_end = LOCAL_HEADER_OFFSET_AT + 4;
        return before.get(..LOCAL_HEADER_OFFSET_AT) == after.get(..LOCAL_HEADER_OFFSET_AT)
            && before.get(offset_end..) == after.get(offset_end..);
    }
    let promoted = !in_zip64(before);
    without_offset(before, promoted)
        .is_some_and(|kept_before| without_offset(after, false) == Some(kept_before))
}

/// Returns the fields of a central header that a byte copy keeps. The
/// offset and the length of the extra field become zero, and the ZIP64
/// extra field loses the offset value (APPNOTE.TXT 4.3.12, 4.5.3).
fn without_offset(header: &[u8], promoted: bool) -> Option<Vec<u8>> {
    let name_end = CENTRAL_LEN.checked_add(usize::from(le_u16(header, NAME_LEN_AT)?))?;
    let extra_end = name_end.checked_add(usize::from(le_u16(header, EXTRA_LEN_AT)?))?;
    let comment_end = extra_end.checked_add(usize::from(le_u16(header, COMMENT_LEN_AT)?))?;
    let offset_in_zip64 = le_u32(header, LOCAL_HEADER_OFFSET_AT)? == SENTINEL32;
    let sizes_in_zip64 = [COMPRESSED_AT, UNCOMPRESSED_AT]
        .into_iter()
        .filter(|&at| le_u32(header, at) == Some(SENTINEL32))
        .count();
    let mut kept = header.get(..name_end)?.to_vec();
    kept.get_mut(EXTRA_LEN_AT..EXTRA_LEN_AT + 2)?.fill(0);
    kept.get_mut(LOCAL_HEADER_OFFSET_AT..LOCAL_HEADER_OFFSET_AT + 4)?
        .fill(0);
    if promoted {
        let needed = le_u16(header, VERSION_NEEDED_AT)?.max(ZIP64_VERSION);
        kept.get_mut(VERSION_NEEDED_AT..VERSION_NEEDED_AT + 2)?
            .copy_from_slice(&needed.to_le_bytes());
    }
    let mut extra = header.get(name_end..extra_end)?;
    while !extra.is_empty() {
        let id = le_u16(extra, 0)?;
        let data_end = usize::from(le_u16(extra, 2)?).checked_add(4)?;
        let mut data = extra.get(4..data_end)?.to_vec();
        extra = extra.get(data_end..)?;
        if id == ZIP64_EXTRA_ID && offset_in_zip64 {
            let at = 8 * sizes_in_zip64;
            data.drain(at..at.checked_add(8).filter(|&end| end <= data.len())?);
            if data.is_empty() {
                continue;
            }
        }
        kept.extend_from_slice(&id.to_le_bytes());
        kept.extend_from_slice(&u16::try_from(data.len()).ok()?.to_le_bytes());
        kept.extend_from_slice(&data);
    }
    kept.extend_from_slice(header.get(extra_end..comment_end)?);
    Some(kept)
}

fn le_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn raw_entries<'a>(archive: &Archive<'a>) -> EditResult<Vec<RawEntry<'a>>> {
    archive
        .raw_entries()
        .collect::<Result<_, _>>()
        .map_err(|error| {
            verify_failed(format!(
                "The output has an entry with no valid record: {error}"
            ))
        })
}

fn read_with(reader: &dyn BinaryReader, bytes: &[u8], limits: &Limits) -> weavon_core::Result<()> {
    let mut context = Context::pure();
    context.limits = *limits;
    reader
        .read(bytes, &ReaderOptions::default(), &mut context)
        .map(drop)
}
