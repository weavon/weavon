//! Geometry snapshots of the Mermaid corpus.
//!
//! Run with `WEAVON_UPDATE_SNAPSHOTS=1` to rewrite the files after an
//! intended layout change. A normal run only reads them.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use support::corpus::{self, Expect};
use support::metrics;
use weavon::diagrams::{DiagramOptions, render_diagram_svg};

const SIBLING_SNAPSHOTS: &[&str] = &["behavior.json", "svg-hashes.json"];

fn snapshot_dir() -> PathBuf {
    corpus::corpus_dir().join("snapshots")
}

fn orphan_snapshots(
    dir: &Path,
    expected_geometry: &BTreeSet<PathBuf>,
    actual: impl IntoIterator<Item = PathBuf>,
) -> BTreeSet<PathBuf> {
    let siblings: BTreeSet<PathBuf> = SIBLING_SNAPSHOTS
        .iter()
        .map(|name| dir.join(name))
        .collect();
    actual
        .into_iter()
        .filter(|path| !expected_geometry.contains(path) && !siblings.contains(path))
        .collect()
}

#[test]
fn corpus_geometry_matches_its_snapshot() {
    let update = std::env::var_os("WEAVON_UPDATE_SNAPSHOTS").is_some();
    if update {
        fs::create_dir_all(snapshot_dir()).expect("create snapshot dir");
    }
    let options = DiagramOptions::default();
    let mut expected = BTreeSet::new();
    for entry in corpus::entries() {
        let name = entry.file.trim_end_matches(".mmd");
        let snapshot = snapshot_dir().join(format!("{name}.json"));
        if entry.expect == Expect::Error {
            assert!(
                !snapshot.exists(),
                "{}: a snapshot for an error entry",
                entry.file
            );
            continue;
        }
        expected.insert(snapshot.clone());
        let source = corpus::source(&entry);
        let svg = render_diagram_svg(&entry.kind, &source, &options)
            .unwrap_or_else(|error| panic!("{}: {error}", entry.file));
        let actual = metrics::geometry(&svg).to_json();
        if update {
            fs::write(&snapshot, actual).expect("write snapshot");
        } else {
            let saved = fs::read_to_string(&snapshot)
                .unwrap_or_else(|error| panic!("read {}: {error}", snapshot.display()));
            assert_eq!(
                saved, actual,
                "{}: geometry changed; rerun with WEAVON_UPDATE_SNAPSHOTS=1 if intended",
                entry.file
            );
        }
    }
    if !update {
        let dir = snapshot_dir();
        let actual = fs::read_dir(&dir)
            .expect("snapshot dir")
            .map(|file| file.expect("dir entry").path());
        let orphans = orphan_snapshots(&dir, &expected, actual);
        assert!(
            orphans.is_empty(),
            "orphan snapshot {}",
            orphans
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

#[test]
fn orphan_check_allows_sibling_snapshots_and_rejects_unknown_files() {
    let dir = Path::new("snapshots");
    let expected = BTreeSet::from([dir.join("flowchart-basic.json")]);
    let actual = [
        dir.join("flowchart-basic.json"),
        dir.join("behavior.json"),
        dir.join("svg-hashes.json"),
        dir.join("stale.json"),
    ];
    assert_eq!(
        orphan_snapshots(dir, &expected, actual),
        BTreeSet::from([dir.join("stale.json")])
    );
}
