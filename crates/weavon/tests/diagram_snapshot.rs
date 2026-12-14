//! Geometry snapshots of the Mermaid corpus.
//!
//! Run with `WEAVON_UPDATE_SNAPSHOTS=1` to rewrite the files after an
//! intended layout change. A normal run only reads them.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use support::corpus::{self, Expect};
use support::metrics;
use weavon::diagrams::{DiagramOptions, render_diagram_svg};

fn snapshot_dir() -> PathBuf {
    corpus::corpus_dir().join("snapshots")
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
        for file in fs::read_dir(snapshot_dir()).expect("snapshot dir") {
            let path = file.expect("dir entry").path();
            assert!(
                expected.contains(&path),
                "orphan snapshot {}",
                path.display()
            );
        }
    }
}
