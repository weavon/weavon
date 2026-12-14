//! Error messages and cache keys of the Mermaid corpus.
//!
//! Run with `WEAVON_UPDATE_SNAPSHOTS=1` to rewrite the file after an
//! intended change. A normal run only reads it.

mod support;

use std::fs;
use std::path::PathBuf;

use support::corpus::{self, Expect};
use weavon::diagrams::{
    DiagramOptions, DiagramOutput, diagram_ids, persistent_diagram_key, render_diagram_svg,
};

fn snapshot_dir() -> PathBuf {
    corpus::corpus_dir().join("snapshots")
}

#[test]
fn corpus_errors_and_cache_keys_match_their_snapshot() {
    let update = std::env::var_os("WEAVON_UPDATE_SNAPSHOTS").is_some();
    let options = DiagramOptions::default();
    let mut entries = Vec::new();
    for entry in corpus::entries() {
        let source = corpus::source(&entry);
        let result = render_diagram_svg(&entry.kind, &source, &options);
        let result = match entry.expect {
            Expect::Ok => {
                result.unwrap_or_else(|error| panic!("{}: {error}", entry.file));
                "ok".to_owned()
            }
            Expect::Error => result.expect_err(&format!("{}: expected an error", entry.file)),
        };
        let persistent: Vec<String> = [
            DiagramOutput::InlineSvg,
            DiagramOutput::DataUriImage,
            DiagramOutput::MediaBagSvg,
        ]
        .into_iter()
        .map(|output| {
            let mut per_mode = options.clone();
            per_mode.output = output;
            persistent_diagram_key(&entry.kind, &source, &per_mode)
        })
        .collect();
        entries.push(serde_json::json!({
            "file": entry.file,
            "ids": diagram_ids(&entry.kind, &source, &options),
            "persistent": persistent,
            "result": result,
        }));
    }
    let actual = serde_json::to_string_pretty(&serde_json::json!({ "entries": entries }))
        .expect("behavior JSON");
    let path = snapshot_dir().join("behavior.json");
    if update {
        fs::create_dir_all(snapshot_dir()).expect("create snapshot dir");
        fs::write(&path, actual).expect("write behavior snapshot");
    } else {
        let saved = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        assert_eq!(
            saved, actual,
            "behavior changed; rerun with WEAVON_UPDATE_SNAPSHOTS=1 if intended"
        );
    }
}
