use weavon_plugin_kit::doc::Cell;
use weavon_plugin_kit::work::{Kept, check_fuel, push};
use weavon_plugin_sdk::{Failure, Input, Output, fueled, has_room};

use super::manifest;
use super::verify::{Check, FileReport, Summary, verify};
use crate::digest::Budget;
use crate::page::{Page, count, text_units};

/// The measured fuel to read one line of a manifest and to write its row,
/// without the path.
const UNITS_PER_ENTRY: u64 = 22_000;
/// The measured fuel for one byte of a manifest with its output. No manifest needs
/// less.
const UNITS_PER_MANIFEST_BYTE: u64 = 100;

pub(crate) fn write(input: &Input, output: &mut Output) -> Result<(), Failure> {
    // The run ends after the report, so it uses no fuel to release the report.
    let report = Kept::new(verify(input, &mut Budget::plugin(input))?);
    let title = report
        .info
        .iter()
        .find(|(label, _)| label == "External-Identifier")
        .map_or("BagIt package", |(_, value)| value);
    let mut page = Page::start(output, title)?;
    page.para(match report.summary() {
        Summary::Valid => "The bag is valid. Each digest matches.",
        Summary::NotFullyChecked => {
            "The bag has no error, and the plugin did not check each digest."
        }
        Summary::NotValid => "The bag is not valid.",
    })?;
    let (files, bytes) = report.payload_size();
    let algorithms: Vec<&str> = report.algorithms.iter().map(|known| known.name()).collect();
    let facts = [
        ("BagIt version", Cell::text(&report.version)),
        (
            "Payload",
            Cell::text(&format!("{}, {bytes} bytes", count(files, "file", "files"))),
        ),
        ("Algorithms", Cell::text(&algorithms.join(", "))),
    ];
    let info = report.info.iter();
    let info = info.map(|(label, value)| (label.as_str(), Cell::text(value)));
    page.facts(facts.into_iter().chain(info))?;
    page.findings(&report.findings)?;
    write_files("Payload files", &report.payload, &mut page)?;
    write_files("Tag files", &report.tags, &mut page)?;
    if !report.fetch.is_empty() {
        page.heading(1, "Files to fetch")?;
        let rows = report.fetch.iter().map(|file| {
            let len = file.len.map(|len| len.to_string());
            vec![
                Cell::code(&file.path),
                Cell::text(&len.unwrap_or_default()),
                Cell::code(&file.url),
            ]
        });
        page.table(&["File", "Bytes", "Address"], rows)?;
    }
    page.finish()
}

fn write_files(title: &str, files: &[FileReport], page: &mut Page<'_>) -> Result<(), Failure> {
    const MAX_CHECK_BYTES: usize = 64;
    if files.is_empty() {
        return Ok(());
    }
    page.heading(1, title)?;
    let rows = files.iter().map(|file| {
        let mut checks = String::new();
        for (algorithm, check) in fueled(file.checks.iter()) {
            let result = match check {
                Check::Match => "matches",
                Check::Mismatch => "does not match",
                Check::Missing => "no file",
                Check::Unreadable => "cannot be read",
                Check::NotChecked => "not checked",
            };
            let separator = if checks.is_empty() { "" } else { ", " };
            if !has_room(checks.try_reserve(MAX_CHECK_BYTES)) {
                break;
            }
            checks.extend([separator, algorithm.name(), " ", result]);
        }
        let len = file.len.map(|len| len.to_string());
        vec![
            Cell::code(&file.path),
            Cell::text(&len.unwrap_or_default()),
            Cell::text(&checks),
        ]
    });
    page.table(&["File", "Bytes", "Fixity"], rows)
}

/// Writes a manifest that is not in a bag. There are no files to check.
pub(crate) fn write_manifest(
    text: &str,
    budget: &mut Budget,
    output: &mut Output,
) -> Result<(), Failure> {
    check_fuel(text.len() as u64 * UNITS_PER_MANIFEST_BYTE)?;
    let mut entries = Kept::new(Vec::new());
    for entry in manifest::entries(text) {
        let entry = entry?;
        budget.spend_output(UNITS_PER_ENTRY + text_units(&entry.path))?;
        push(&mut entries, entry)?;
    }
    let algorithm = manifest::detect(text).ok_or(Failure::UnknownFormat)?;
    let mut page = Page::start(output, "BagIt manifest")?;
    page.facts([
        ("Algorithm", Cell::text(algorithm.name())),
        ("Files", Cell::text(&entries.len().to_string())),
    ])?;
    let rows = entries.iter().map(|entry| {
        vec![
            Cell::code(&entry.path),
            Cell::code(&entry.digest.to_string()),
        ]
    });
    page.table(&["File", "Digest"], rows)?;
    page.finish()
}
