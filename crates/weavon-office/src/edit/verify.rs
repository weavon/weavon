use weavon_archive::xml::{XmlBudget, XmlLimits};
use weavon_archive::zip::{Archive, ArchiveLimits, OverlayOutput, RawEntry};
use weavon_core::{BinaryReader, Context, Limits, ReaderOptions};

use super::types::{EditResult, verify_failed};
use crate::package::PartXml;

pub(super) fn package(
    input: &[u8],
    written: &OverlayOutput,
    limits: &Limits,
    reader: &dyn BinaryReader,
) -> EditResult<usize> {
    let archive_limits = ArchiveLimits::from_limits(limits);
    let failed = |what: &str, detail: &dyn std::fmt::Display| {
        verify_failed(format!("The output {what}: {detail}"))
    };
    let source = Archive::open(input, archive_limits)
        .map_err(|error| failed("source does not open", &error))?;
    let mut output = Archive::open(&written.bytes, archive_limits)
        .map_err(|error| failed("does not open as an archive", &error))?;
    let before = raw_entries(&source)?;
    let after = raw_entries(&output)?;
    let mut after_entries = after.iter();
    let mut untouched = 0;
    for entry in &before {
        let name = String::from_utf8_lossy(entry.name());
        if written.removed_parts.iter().any(|removed| *removed == name) {
            continue;
        }
        let copy = after_entries
            .next()
            .filter(|copy| copy.name() == entry.name())
            .ok_or_else(|| failed("lost the entry", &name))?;
        if written.changed_parts.iter().any(|changed| *changed == name) {
            continue;
        }
        if copy.local_header() != entry.local_header()
            || copy.data() != entry.data()
            || copy.data_descriptor() != entry.data_descriptor()
        {
            return Err(failed("changed the bytes of the untouched entry", &name));
        }
        untouched += 1;
    }
    let added: Vec<String> = after_entries
        .map(|entry| String::from_utf8_lossy(entry.name()).into_owned())
        .collect();
    if added != written.added_parts {
        return Err(failed(
            "has other added entries than the edit",
            &added.join(", "),
        ));
    }
    let budget = XmlBudget::new(XmlLimits::from_limits(limits));
    for name in written.changed_parts.iter().chain(&written.added_parts) {
        if !(name.ends_with(".xml") || name.ends_with(".rels")) {
            continue;
        }
        let bytes = output
            .read(name)
            .map_err(|error| failed("part does not read", &error))?
            .unwrap_or_default();
        PartXml::from_bytes(&bytes, &budget)
            .map_err(|error| failed(&format!("part {name} is not valid XML"), &error))?;
    }
    if let Err(error) = read_with(reader, &written.bytes, limits)
        && read_with(reader, input, limits).is_ok()
    {
        return Err(failed("does not read", &error));
    }
    Ok(untouched)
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
