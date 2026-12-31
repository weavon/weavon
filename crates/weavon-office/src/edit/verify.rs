use weavon_archive::xml::{XmlBudget, XmlLimits};
use weavon_archive::zip::{Archive, ArchiveLimits, OverlayOutput, RawEntry};
use weavon_core::{Context, Limits};

use super::types::EditResult;
use crate::gather::Gather as _;
use crate::package::PartXml;

pub(super) type ReadDocument = fn(&[u8], &mut Context) -> weavon_core::Result<()>;

pub(super) fn output_limits(limits: &Limits) -> Limits {
    Limits {
        max_input_size: limits.max_input_size.max(limits.max_output_size),
        ..*limits
    }
}

#[cold]
#[inline(never)]
pub(super) fn package(
    input: &[u8],
    written: &OverlayOutput,
    limits: &Limits,
    read: ReadDocument,
) -> EditResult<usize> {
    let output_limits = output_limits(limits);
    let failed = |what: &str, detail: &dyn std::fmt::Display| {
        edit_err!(VerifyFailed, "The output {}: {}", what, detail)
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
        if !entry.is_copied_by(copy) {
            return Err(failed("changed the bytes of the untouched entry", &name));
        }
        untouched += 1;
    }
    let added: Vec<&[u8]> = after_entries.map(RawEntry::name).gather();
    if !added
        .iter()
        .copied()
        .eq(written.added_parts.iter().map(String::as_bytes))
    {
        let added: Vec<_> = added
            .iter()
            .map(|name| String::from_utf8_lossy(name))
            .gather();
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
        PartXml::from_bytes(&bytes, &budget).map_err(|error| {
            failed(
                &weavon_data::concat3("part ", name, " is not valid XML"),
                &error,
            )
        })?;
    }
    if let Err(error) = read_with(read, &written.bytes, &output_limits)
        && read_with(read, input, limits).is_ok()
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

fn raw_entries<'a>(archive: &Archive<'a>) -> EditResult<Vec<RawEntry<'a>>> {
    archive.raw_entries().try_gather().map_err(|error| {
        edit_err!(
            VerifyFailed,
            "The output has an entry with no valid record: {}",
            error
        )
    })
}

fn read_with(read: ReadDocument, bytes: &[u8], limits: &Limits) -> weavon_core::Result<()> {
    let mut context = Context::pure();
    context.limits = *limits;
    read(bytes, &mut context)
}
