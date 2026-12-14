//! An overlay of a real Office or EPUB package keeps each entry that it does
//! not change byte for byte. A text edit of the main text part of a real
//! package gives a part that parses and has the expected text.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use weavon_archive::ooxml::{Dialect, extract_run_text};
use weavon_archive::opc::OpcOverlay;
use weavon_archive::xml::{XmlLimits, XmlOptions, parse};
use weavon_archive::zip::{Archive, ArchiveLimits, RawEntry};

const EXTENSIONS: [&str; 7] = ["docx", "pptx", "xlsx", "odt", "ods", "odp", "epub"];
const TEXT_PARTS: [(&str, Dialect); 2] = [
    ("word/document.xml", Dialect::Word),
    ("ppt/slides/slide1.xml", Dialect::Drawing),
];

fn packages(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            packages(&path, out)?;
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| EXTENSIONS.contains(&ext))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// The local record of an entry, and its central header without the offset
/// of the local header.
type Record = (Vec<u8>, Vec<u8>);

fn record(entry: RawEntry<'_>) -> Record {
    let mut local = entry.local_header().to_vec();
    local.extend_from_slice(entry.data());
    local.extend_from_slice(entry.data_descriptor().unwrap_or_default());
    let mut central = entry.central_header().to_vec();
    if let Some(offset) = central.get_mut(42..46)
        && offset != [0xFF; 4]
    {
        offset.fill(0);
    }
    (local, central)
}

fn records(bytes: &[u8]) -> Result<Vec<Record>, String> {
    let archive = Archive::open(bytes, ArchiveLimits::default()).map_err(|e| e.to_string())?;
    archive
        .raw_entries()
        .map(|entry| entry.map(record).map_err(|e| e.to_string()))
        .collect()
}

fn contents(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).map_err(|e| e.to_string())?;
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(String::from)
        .collect();
    names
        .into_iter()
        .map(|name| match archive.read(&name) {
            Ok(Some(bytes)) => Ok((name, bytes)),
            Ok(None) => Err(format!("{name} is missing")),
            Err(error) => Err(format!("{name}: {error}")),
        })
        .collect()
}

fn overlay(source: &[u8]) -> Result<OpcOverlay<'_>, String> {
    OpcOverlay::open(source, ArchiveLimits::default()).map_err(|e| e.to_string())
}

/// Replaces part `name` with `new` and checks that the copy changes only
/// the entry of that part.
fn check_replace(source: &[u8], name: &str, new: Vec<u8>) -> Result<(), String> {
    let mut overlay = overlay(source)?;
    overlay
        .replace(name, new.clone())
        .map_err(|e| e.to_string())?;
    let changed = overlay.write().map_err(|e| e.to_string())?;
    let before = records(source)?;
    let after = records(&changed.bytes)?;
    let changed_records = before
        .iter()
        .zip(&after)
        .filter(|(before, after)| before != after)
        .count();
    if after.len() != before.len() || changed_records != 1 {
        return Err(format!(
            "a copy that replaces {name} changes {changed_records} entry records"
        ));
    }
    let expected: Vec<_> = contents(source)?
        .into_iter()
        .map(|(entry, bytes)| {
            let bytes = if entry == name { new.clone() } else { bytes };
            (entry, bytes)
        })
        .collect();
    if contents(&changed.bytes)? != expected {
        return Err(format!("a copy that replaces {name} has other content"));
    }
    Ok(())
}

fn parses(xml: &[u8]) -> bool {
    std::str::from_utf8(xml)
        .is_ok_and(|xml| parse(xml, &XmlLimits::default(), XmlOptions::default()).is_ok())
}

/// Replaces each match of a word of the run text of part `name`, and checks
/// the new part and the copy. Returns `false` when the package has no such
/// part or the part has no word of five or more characters.
fn check_text_edit(source: &[u8], name: &str, dialect: Dialect) -> Result<bool, String> {
    let Some(xml) = overlay(source)?
        .part(name)
        .map_err(|e| e.to_string())?
        .map(Cow::into_owned)
    else {
        return Ok(false);
    };
    let fail = |error: &dyn std::fmt::Display| format!("{name}: {error}");
    let text = extract_run_text(&xml, 0..xml.len(), dialect).map_err(|e| fail(&e))?;
    let Some(old) = text
        .text()
        .split(|c: char| !c.is_alphanumeric())
        .find(|word| word.chars().count() >= 5)
    else {
        return Ok(false);
    };
    let new = "Weavon & <co>";
    let plan = text
        .plan_replace(&xml, old, new, true)
        .map_err(|e| fail(&e))?;
    let edited = plan.splices.apply(&xml).map_err(|e| fail(&e))?;
    if parses(&xml) && !parses(&edited) {
        return Err(fail(&"the part does not parse after the edit"));
    }
    let after = extract_run_text(&edited, 0..edited.len(), dialect).map_err(|e| fail(&e))?;
    if after.text() != text.text().replace(old, new) {
        return Err(fail(&format!(
            "the text after replacing {old:?} is not right"
        )));
    }
    check_replace(source, name, edited)?;
    Ok(true)
}

#[derive(Default)]
struct Totals {
    packages: usize,
    identical: usize,
    text_edits: usize,
}

/// Checks an overlay with no change, an overlay that replaces one XML part,
/// and a text edit of each main text part.
fn check(source: &[u8], totals: &mut Totals) -> Result<(), String> {
    let unchanged = overlay(source)?.write().map_err(|e| e.to_string())?;
    if records(&unchanged.bytes)? != records(source)? {
        return Err("a copy with no change has other entry records".into());
    }
    if contents(&unchanged.bytes)? != contents(source)? {
        return Err("a copy with no change has other content".into());
    }
    totals.identical += usize::from(unchanged.bytes == source);
    if let Some((name, mut xml)) = contents(source)?
        .into_iter()
        .find(|(name, _)| name.ends_with(".xml"))
    {
        xml.extend_from_slice(b"\n<!-- changed -->\n");
        check_replace(source, &name, xml)?;
    }
    for (name, dialect) in TEXT_PARTS {
        totals.text_edits += usize::from(check_text_edit(source, name, dialect)?);
    }
    Ok(())
}

/// Checks each package under `dirs`.
fn check_all(dirs: &[PathBuf]) -> Result<Totals, Vec<String>> {
    let mut paths = Vec::new();
    for dir in dirs {
        packages(dir, &mut paths).map_err(|error| vec![format!("{}: {error}", dir.display())])?;
    }
    paths.sort();
    let mut failures = Vec::new();
    let mut totals = Totals {
        packages: paths.len(),
        ..Totals::default()
    };
    for path in &paths {
        let checked = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| check(&bytes, &mut totals));
        if let Err(error) = checked {
            failures.push(format!("{}: {error}", path.display()));
        }
    }
    if failures.is_empty() {
        eprintln!(
            "{} packages, {} with the source bytes after no change, {} text edits",
            totals.packages, totals.identical, totals.text_edits
        );
        Ok(totals)
    } else {
        Err(failures)
    }
}

#[test]
fn an_overlay_of_each_tracked_package_keeps_each_unchanged_entry() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut dirs = vec![
        root.join("conformance/fixtures"),
        root.join("benchmarks/inputs"),
    ];
    for entry in std::fs::read_dir(root.join("crates")).unwrap() {
        let seeds = entry.unwrap().path().join("fuzz/seeds");
        if seeds.is_dir() {
            dirs.push(seeds);
        }
    }
    let totals = check_all(&dirs).unwrap();
    assert!(totals.packages >= 50, "only {} packages", totals.packages);
    assert!(
        totals.text_edits >= 10,
        "only {} text edits",
        totals.text_edits
    );
}

/// Runs on the packages in the directory that `WEAVON_CORPUS` names.
#[test]
#[ignore = "needs the local corpus in WEAVON_CORPUS"]
fn an_overlay_of_each_corpus_package_keeps_each_unchanged_entry() {
    let dir = std::env::var_os("WEAVON_CORPUS").expect("WEAVON_CORPUS names the corpus");
    let totals = check_all(&[PathBuf::from(dir)]).unwrap();
    assert!(totals.packages > 0, "no package in the corpus");
}
