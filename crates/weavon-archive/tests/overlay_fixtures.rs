//! An overlay of a real Office or EPUB package keeps each entry that it does
//! not change byte for byte.

use std::path::{Path, PathBuf};

use weavon_archive::opc::OpcOverlay;
use weavon_archive::zip::{Archive, ArchiveLimits, RawEntry};

const EXTENSIONS: [&str; 7] = ["docx", "pptx", "xlsx", "odt", "ods", "odp", "epub"];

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

/// Checks an overlay with no change and an overlay that replaces one XML
/// part. Returns `true` when the copy with no change has the source bytes.
fn check(source: &[u8]) -> Result<bool, String> {
    let open = || OpcOverlay::open(source, ArchiveLimits::default()).map_err(|e| e.to_string());
    let unchanged = open()?.write().map_err(|e| e.to_string())?;
    if records(&unchanged.bytes)? != records(source)? {
        return Err("a copy with no change has other entry records".into());
    }
    if contents(&unchanged.bytes)? != contents(source)? {
        return Err("a copy with no change has other content".into());
    }

    let source_contents = contents(source)?;
    let Some((name, xml)) = source_contents
        .iter()
        .find(|(name, _)| name.ends_with(".xml"))
    else {
        return Ok(unchanged.bytes == source);
    };
    let mut overlay = open()?;
    let mut new = xml.clone();
    new.extend_from_slice(b"\n<!-- changed -->\n");
    overlay
        .replace(name.as_str(), new.clone())
        .map_err(|e| e.to_string())?;
    let changed = overlay.write().map_err(|e| e.to_string())?;
    let after = records(&changed.bytes)?;
    let before = records(source)?;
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
    let expected: Vec<_> = source_contents
        .iter()
        .map(|(entry, bytes)| {
            (
                entry.clone(),
                if entry == name { &new } else { bytes }.clone(),
            )
        })
        .collect();
    if contents(&changed.bytes)? != expected {
        return Err(format!("a copy that replaces {name} has other content"));
    }
    Ok(unchanged.bytes == source)
}

/// Checks each package under `dirs` and returns the number of packages and
/// the number whose copy with no change has the source bytes.
fn check_all(dirs: &[PathBuf]) -> Result<(usize, usize), Vec<String>> {
    let mut paths = Vec::new();
    for dir in dirs {
        packages(dir, &mut paths).map_err(|error| vec![format!("{}: {error}", dir.display())])?;
    }
    paths.sort();
    let mut failures = Vec::new();
    let mut identical = 0;
    for path in &paths {
        match std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| check(&bytes))
        {
            Ok(same) => identical += usize::from(same),
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }
    if failures.is_empty() {
        Ok((paths.len(), identical))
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
    let (count, identical) = check_all(&dirs).unwrap();
    eprintln!("{count} packages, {identical} with the source bytes after no change");
    assert!(count >= 50, "only {count} packages");
}

/// Runs on the packages in the directory that `WEAVON_CORPUS` names.
#[test]
#[ignore = "needs the local corpus in WEAVON_CORPUS"]
fn an_overlay_of_each_corpus_package_keeps_each_unchanged_entry() {
    let dir = std::env::var_os("WEAVON_CORPUS").expect("WEAVON_CORPUS names the corpus");
    let (count, identical) = check_all(&[PathBuf::from(dir)]).unwrap();
    eprintln!("{count} packages, {identical} with the source bytes after no change");
    assert!(count > 0, "no package in the corpus");
}
