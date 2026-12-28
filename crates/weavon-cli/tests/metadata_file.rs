//! Tests of a `--metadata-file` with more than one YAML document. Pandoc
//! gives the expected results.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::process::{Command, Output, Stdio};

const NOT_AN_OBJECT: &str = "Error at \"m.yaml\" (line 1, column 1):\nexpected YAML object\n";

fn convert(name: &str, yaml: &str) -> Output {
    let folder =
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("metadata-file-{name}"));
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("m.yaml"), yaml).unwrap();
    Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--compat=pandoc", "--metadata-file=m.yaml", "-t", "json"])
        .current_dir(&folder)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn an_empty_first_document_before_another_document_is_an_error() {
    for yaml in [
        "--- \n---\n",
        "---\n---\n",
        "---\n---\na: 1\n",
        "\n---\n---\n",
        "---\n...\n---\n",
        "# c\n---\n~\n---\na: 1\n",
    ] {
        let output = convert("empty-first", yaml);
        assert_eq!(output.status.code(), Some(64), "{yaml:?}");
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            NOT_AN_OBJECT,
            "{yaml:?}"
        );
    }
}

#[test]
fn the_error_position_of_a_document_that_is_not_an_object_is_the_file_start() {
    for yaml in ["\n- a\n", "# c\n---\n- a\n", "\n!!str\n---\na: 1\n"] {
        let output = convert("position", yaml);
        assert_eq!(output.status.code(), Some(64), "{yaml:?}");
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            NOT_AN_OBJECT,
            "{yaml:?}"
        );
    }
}

#[test]
fn one_empty_document_and_the_first_object_give_the_metadata() {
    let a = r#""meta":{"a":{"t":"MetaInlines","c":[{"t":"Str","c":"1"}]}}"#;
    let none = r#""meta":{}"#;
    for (yaml, meta) in [
        ("", none),
        ("--- \n", none),
        ("~\n...\n", none),
        ("a: 1\n---\nb: 2\n", a),
        ("---\na: 1\n---\n- b\n", a),
    ] {
        let output = convert("metadata", yaml);
        assert!(output.status.success(), "{yaml:?}");
        let json = String::from_utf8(output.stdout).unwrap();
        assert!(json.contains(meta), "{yaml:?}: {json}");
    }
}
