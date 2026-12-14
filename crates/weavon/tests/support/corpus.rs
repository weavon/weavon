//! Reading of `tests/diagram_corpus/manifest.json`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The expected result of one corpus entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    Ok,
    Error,
}

/// One entry of the corpus manifest.
#[derive(Debug, Clone)]
pub struct Entry {
    pub file: String,
    pub kind: String,
    pub source: String,
    pub licence: String,
    pub expect: Expect,
    pub error_contains: String,
    pub notes: String,
}

/// The directory of the corpus.
pub fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/diagram_corpus")
}

/// Reads the manifest entries in file order.
pub fn entries() -> Vec<Entry> {
    let text = fs::read_to_string(corpus_dir().join("manifest.json")).expect("read manifest");
    let manifest: Value = serde_json::from_str(&text).expect("valid manifest JSON");
    manifest["entries"]
        .as_array()
        .expect("manifest has an entries array")
        .iter()
        .map(|entry| Entry {
            file: string(entry, "file"),
            kind: string(entry, "kind"),
            source: string(entry, "source"),
            licence: string(entry, "licence"),
            expect: match string(entry, "expect").as_str() {
                "ok" => Expect::Ok,
                "error" => Expect::Error,
                other => panic!("unknown expect '{other}'"),
            },
            error_contains: optional(entry, "error_contains"),
            notes: optional(entry, "notes"),
        })
        .collect()
}

/// Reads the text of one entry.
pub fn source(entry: &Entry) -> String {
    fs::read_to_string(corpus_dir().join(&entry.file))
        .unwrap_or_else(|error| panic!("read {}: {error}", entry.file))
}

fn string(entry: &Value, key: &str) -> String {
    entry[key]
        .as_str()
        .unwrap_or_else(|| panic!("entry has no string '{key}'"))
        .to_owned()
}

fn optional(entry: &Value, key: &str) -> String {
    entry[key].as_str().unwrap_or_default().to_owned()
}
