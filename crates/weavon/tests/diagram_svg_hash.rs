//! SVG byte hashes of the Mermaid corpus.
//!
//! Run with `WEAVON_UPDATE_SNAPSHOTS=1` to rewrite the file after an
//! intended change. A normal run only reads it.

mod support;

use std::fs;
use std::path::PathBuf;

use support::corpus::{self, Expect};
use weavon::diagrams::{DiagramOptions, render_diagram_svg};
use weavon::shared::sha256_hex;

fn snapshot_dir() -> PathBuf {
    corpus::corpus_dir().join("snapshots")
}

#[test]
fn corpus_svg_hashes_match_their_snapshot() {
    let update = std::env::var_os("WEAVON_UPDATE_SNAPSHOTS").is_some();
    let options = DiagramOptions::default();
    let mut entries = Vec::new();
    for entry in corpus::entries() {
        let source = corpus::source(&entry);
        let result = render_diagram_svg(&entry.kind, &source, &options);
        let (sha256, bytes) = match entry.expect {
            Expect::Ok => {
                let svg = result.unwrap_or_else(|error| panic!("{}: {error}", entry.file));
                (sha256_hex(svg.as_bytes()), svg.len())
            }
            Expect::Error => {
                result.expect_err(&format!("{}: expected an error", entry.file));
                ("error".to_owned(), 0)
            }
        };
        entries.push(serde_json::json!({
            "file": entry.file,
            "sha256": sha256,
            "bytes": bytes,
        }));
    }
    let actual = serde_json::to_string_pretty(&serde_json::json!({ "entries": entries }))
        .expect("SVG hash JSON");
    let path = snapshot_dir().join("svg-hashes.json");
    if update {
        fs::create_dir_all(snapshot_dir()).expect("create snapshot dir");
        fs::write(&path, actual).expect("write SVG hash snapshot");
    } else {
        let saved = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        assert_eq!(
            saved, actual,
            "SVG bytes changed; rerun with WEAVON_UPDATE_SNAPSHOTS=1 if intended"
        );
    }
}
