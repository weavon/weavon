//! The outputs of each format that the build has.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::collections::BTreeMap;
use std::path::Path;
#[cfg(feature = "all-formats")]
use std::{
    io,
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};
use weavon_wasm::api::{Operation, WasmOutput, formats, run};
#[cfg(feature = "all-formats")]
use weavon_wasm::session::FetchedBody;
use weavon_wasm::session::Session;

fn convert(input: &[u8], from: &str, to: &str) -> WasmOutput {
    let mut session = Session::wasm();
    session.parts.insert("input".to_owned(), input.to_vec());
    let request = json!({ "from": from, "to": to, "standalone": true, "source_date_epoch": 5 });
    run(Operation::Convert, request.to_string().as_bytes(), session)
}

fn text_of(output: &WasmOutput) -> String {
    String::from_utf8_lossy(&output.data).to_ascii_lowercase()
}

#[test]
fn each_format_of_the_build_converts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let samples = std::fs::read(root.join("tests/formats/samples.json")).unwrap();
    let samples: Value = serde_json::from_slice(&samples).unwrap();
    let document = samples["document"].as_str().unwrap();
    let names: BTreeMap<String, Vec<String>> =
        serde_json::from_slice(&formats(b"{}").data).unwrap();

    let mut written = BTreeMap::new();
    for to in &names["output"] {
        let output = convert(document.as_bytes(), "markdown", to);
        let text = text_of(&output);
        assert!(output.is_ok(), "{to}: {text}");
        assert!(
            output.data.starts_with(b"PK") || text.contains("lighthouse"),
            "{to} has no text"
        );
        written.insert(to.as_str(), output.data);
    }
    for from in &names["input"] {
        let file = samples["files"][from].as_str();
        let input = match (samples["inputs"][from].as_str(), file) {
            (Some(text), _) => text.as_bytes().to_vec(),
            (None, Some(path)) => std::fs::read(root.join("../..").join(path)).unwrap(),
            (None, None) => written[from.as_str()].clone(),
        };
        let output = convert(&input, from, "json");
        let text = text_of(&output);
        assert!(output.is_ok(), "{from}: {text}");
        let expected = if file.is_some() {
            "\"str\""
        } else {
            "lighthouse"
        };
        assert!(text.contains(expected), "{from} gives no text: {text}");
    }
}

#[cfg(feature = "all-formats")]
#[test]
fn a_standalone_output_has_the_metadata_also_without_a_template() {
    let input = b"---\ntitle: Harbour\nabstract: Quay\n---\n\na\n";
    for to in ["native", "xml", "llm-markdown", "hugo-md"] {
        let output = convert(input, "markdown", to);
        let text = text_of(&output);
        assert!(output.is_ok(), "{to}: {text}");
        assert!(text.contains("harbour"), "{to} has no title: {text}");
    }
}

#[cfg(feature = "all-formats")]
#[test]
fn a_latex_output_keeps_an_abstract_without_a_title() {
    let input = b"---\nabstract: Quay\n---\n\na\n";
    let text = text_of(&convert(input, "markdown", "latex"));
    assert!(
        text.contains("\\begin{abstract}\nquay\n\\end{abstract}"),
        "{text}"
    );
}

#[cfg(feature = "all-formats")]
#[test]
fn the_source_date_epoch_gives_the_latex_trailer_identifier() {
    let text = text_of(&convert(b"a", "markdown", "latex"));
    assert!(
        text.contains("<dc05382add96eed532988d1ea93f056d>"),
        "{text}"
    );
}

#[cfg(feature = "all-formats")]
#[test]
fn a_fetch_callback_does_not_give_the_files_to_an_include() {
    let includes = [
        ("org", "#+INCLUDE: \"note.txt\"\n"),
        ("rst", ".. include:: note.txt\n"),
        ("asciidoc", "include::note.txt[]\n"),
        ("typst", "#read(\"note.txt\")\n"),
    ];
    for (from, input) in includes {
        let read = |fetch: bool| {
            let asked = Arc::new(Mutex::new(Vec::new()));
            let paths = Arc::clone(&asked);
            let mut session = Session::library(100);
            let files = [("input", input), ("files/note.txt", "harbour")];
            for (name, text) in files {
                session.parts.insert(name.to_owned(), text.into());
            }
            session.hooks.read_file = Some(Box::new(move |path, _| {
                paths.lock().unwrap().push(path.to_owned());
                Err(io::ErrorKind::NotFound.into())
            }));
            if fetch {
                session.hooks.fetch = Some(Box::new(|_| Ok(FetchedBody::default())));
            }
            let request = json!({ "from": from, "to": "html" }).to_string();
            let output = run(Operation::Convert, request.as_bytes(), session);
            assert!(!text_of(&output).contains("harbour"), "{from} read a file");
            let asked = std::mem::take(&mut *asked.lock().unwrap());
            (output, asked)
        };
        assert_eq!(read(true), read(false), "{from}");
    }
}
