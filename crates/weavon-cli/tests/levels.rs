//! Replays the level matrix of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> (`tests/data/levels.json`, made
//! by `tools/level_matrix.py`): each probe provokes one log message kind, and
//! the level in the log of Weavon must be the level in the log of Pandoc.

#![allow(
    clippy::expect_used,
    reason = "a broken fixture of the replay stops the test"
)]

mod fixtures;

use serde_json::Value;
use std::collections::BTreeMap;

/// The level of each message type of a log. Pandoc and Weavon spell some
/// types with other capitals (`CouldNotConvertTeXMath`).
fn levels(pairs: impl Iterator<Item = (String, String)>) -> BTreeMap<String, String> {
    pairs
        .map(|(kind, level)| (kind.to_lowercase(), level))
        .collect()
}

#[test]
fn each_emitted_message_has_the_level_of_pandoc() {
    let records: Vec<Value> =
        serde_json::from_str(include_str!("data/levels.json")).expect("the matrix is JSON");
    let base = std::env::temp_dir().join(format!("weavon-cli-levels-{}", std::process::id()));
    let mut differences = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let root = base.join(index.to_string());
        std::fs::create_dir_all(&root).expect("the probe folder is made");
        for (name, bytes) in record["files"].as_object().expect("files") {
            fixtures::write_hex_file(&root.join(name), bytes.as_str().expect("hex"));
        }
        let mut args: Vec<String> = record["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|a| a.as_str().expect("text").to_owned())
            .collect();
        // On Windows, `same.sh` (a Unix shell script running `cat`) cannot be
        // executed directly. Provide a native `.cmd` identity JSON filter so
        // the `RunningFilter` and `FilterCompleted` probes execute on Windows.
        if cfg!(windows) && args.iter().any(|arg| arg == "same.sh") {
            let script = format!("@\"{}\" -f json -t json\r\n", env!("CARGO_BIN_EXE_weavon"));
            std::fs::write(root.join("same.cmd"), script).expect("write Windows filter");
            for arg in &mut args {
                if arg == "same.sh" {
                    *arg = "same.cmd".to_owned();
                }
            }
        }
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(&args)
            .args(["--log=log.json", "-o", "out"])
            // ADR 28: the expected results are the results of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
            .env("WEAVON_COMPAT", "pandoc-3.14")
            .current_dir(&root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the program starts");
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().expect("standard input");
            let _ = stdin.write_all(record["stdin"].as_str().unwrap_or_default().as_bytes());
        }
        child.wait().expect("the program ends");
        let log: Vec<Value> = std::fs::read(root.join("log.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let got = levels(log.iter().map(|m| {
            (
                m["type"].as_str().unwrap_or_default().to_owned(),
                m["verbosity"].as_str().unwrap_or_default().to_owned(),
            )
        }));
        let expected = levels(
            record["oracle"]
                .as_array()
                .expect("oracle")
                .iter()
                .map(|p| {
                    (
                        p[0].as_str().unwrap_or_default().to_owned(),
                        p[1].as_str().unwrap_or_default().to_owned(),
                    )
                }),
        );
        let target = record["target"].as_str().expect("target").to_lowercase();
        if !got.contains_key(&target) {
            differences.push(format!("probe {index} {args:?}: no {target} in {got:?}"));
        }
        for (kind, level) in &got {
            if expected.get(kind).is_some_and(|wanted| wanted != level) {
                differences.push(format!(
                    "probe {index} {args:?}: {kind} is {level}, Pandoc {:?}",
                    expected[kind]
                ));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        differences.is_empty(),
        "{} differences in {} probes:\n{}",
        differences.len(),
        records.len(),
        differences.join("\n")
    );
}
