//! Each cold table in `data/cold` has a reader: some crate of the
//! workspace names its constant in `weavon_data::cold`.

#![allow(
    clippy::expect_used,
    reason = "a file that cannot be read stops the test"
)]

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, in_src: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if (!in_src && (name == "target" || name == "fuzz"))
            || name.to_string_lossy().starts_with('.')
        {
            continue;
        }
        if path.is_dir() {
            rust_files(&path, in_src || name == "src", out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn each_cold_table_has_a_reader() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates = manifest.parent().expect("the crate is in a folder");
    let mut files = Vec::new();
    rust_files(crates, false, &mut files);
    let sources: Vec<String> = files
        .iter()
        .filter(|path| !path.ends_with("tests/cold_tables.rs"))
        .map(|path| std::fs::read_to_string(path).expect("the source is read"))
        .collect();
    let mut unread = Vec::new();
    for entry in std::fs::read_dir(manifest.join("data/cold")).expect("the folder is read") {
        let name = entry.expect("the entry is read").file_name();
        let name = name.to_string_lossy();
        let Some(stem) = name.strip_suffix(".txt") else {
            continue;
        };
        let constant = stem.to_ascii_uppercase();
        if !sources.iter().any(|source| source.contains(&constant)) {
            unread.push(name.into_owned());
        }
    }
    unread.sort();
    assert!(unread.is_empty(), "cold tables with no reader: {unread:?}");
}
