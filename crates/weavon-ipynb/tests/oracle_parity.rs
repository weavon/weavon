//! Parity tests for Jupyter notebooks.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;

use serde_json::Value;
use weavon_ast::{Pandoc, json};
use weavon_core::{
    Context, IpynbOutput, Reader, ReaderOptions, Sources, WrapOption, WriterOptions,
    default_extensions,
};
use weavon_testkit::parity::{self, command_cases, env_path, json_difference, success, suite_dir};

fn oracle(args: &[&str], input: &str) -> String {
    let output = parity::oracle(args, input, &suite_dir());
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    success(output).unwrap()
}

fn read(input: &str, mode: IpynbOutput, output_format: &str) -> Pandoc {
    let Reader::Text(reader) = weavon_ipynb::reader("ipynb").unwrap() else {
        unreachable!()
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("ipynb");
    options.ipynb_output = mode;
    options.output_format = Some(output_format.into());
    reader
        .read(&Sources::from_text(input), &options, &mut Context::pure())
        .unwrap()
}

fn ast(input: &str, mode: IpynbOutput, output_format: &str, expected: &str) {
    let doc = read(input, mode, output_format);
    let actual: Value = serde_json::from_str(&json::to_json(&doc)).unwrap();
    let mut expected: Value = serde_json::from_str(expected).unwrap();
    if mode == IpynbOutput::All
        && output_format == "native"
        && expected["meta"] == serde_json::json!({})
    {
        expected["meta"] = actual["meta"].clone();
    }
    assert_eq!(json_difference(&expected, &actual), None);
}

#[test]
#[ignore = "Requires the Pandoc oracle"]
fn markdown_cells_use_the_notebook_extensions() {
    let sources = [
        "see www.example.org and http://x.org",
        "a\n- b",
        "x<span>y</span>",
        "Term\n: def",
        "H~2~O and 2^10^",
        "[x]{.c}",
        "see <b>x</b>",
    ];
    let cells: Vec<_> = sources
        .into_iter()
        .map(|source| serde_json::json!({"cell_type":"markdown","metadata":{},"source":source}))
        .collect();
    let input = serde_json::json!({"nbformat":4,"nbformat_minor":0,"metadata":{},"cells":cells})
        .to_string();

    for format in ["ipynb", "ipynb-raw_html"] {
        let expected: Value =
            serde_json::from_str(&oracle(&["-f", format, "-t", "json"], &input)).unwrap();
        let mut options = ReaderOptions::default();
        options.extensions = weavon_core::FormatSpec::parse(format).extensions().unwrap();
        let Reader::Text(reader) = weavon_ipynb::reader("ipynb").unwrap() else {
            unreachable!()
        };
        let doc = reader
            .read(&Sources::from_text(&input), &options, &mut Context::pure())
            .unwrap();
        let actual = serde_json::from_str(&json::to_json(&doc)).unwrap();
        assert_eq!(json_difference(&expected, &actual), None, "{format}");
    }
}

#[test]
#[ignore = "Requires the Pandoc oracle and corpus"]
fn corpus() {
    let root = env_path("WEAVON_CORPUS");
    let mut failed = Vec::new();
    for name in [
        "connecting-with-the-qt-console",
        "custom-keyboard-shortcuts",
        "importing-notebooks",
        "notebook-basics",
        "running-code",
        "typesetting-equations",
        "what-is-the-jupyter-notebook",
        "working-with-markdown-cells",
    ] {
        let input = fs::read_to_string(root.join(format!("jupyter-{name}.ipynb"))).unwrap();
        let expected = oracle(&["-f", "ipynb", "-t", "json"], &input);
        if std::panic::catch_unwind(|| ast(&input, IpynbOutput::Best, "json", &expected)).is_err() {
            failed.push(name);
        } else {
            println!("PASS {name}");
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn simple_reader() {
    let dir = suite_dir().join("ipynb");
    let input = fs::read_to_string(dir.join("simple.ipynb")).unwrap();
    let native = fs::read_to_string(dir.join("simple.out.native")).unwrap();
    ast(
        &input,
        IpynbOutput::Best,
        "native",
        &oracle(&["-f", "native", "-t", "json"], &native),
    );
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn mime_reader() {
    let dir = suite_dir().join("ipynb");
    let input = fs::read_to_string(dir.join("mime.ipynb")).unwrap();
    let native = fs::read_to_string(dir.join("mime.native")).unwrap();
    ast(
        &input,
        IpynbOutput::All,
        "native",
        &oracle(&["-f", "native", "-t", "json"], &native),
    );
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn rank_reader() {
    let input = fs::read_to_string(suite_dir().join("ipynb/rank.ipynb")).unwrap();
    let expected = fs::read_to_string(suite_dir().join("ipynb/rank.out.html")).unwrap();
    let actual = read(&input, IpynbOutput::Best, "html");
    assert_eq!(
        oracle(&["-f", "json", "-t", "html"], &json::to_json(&actual)),
        expected
    );
}

fn write_fixture(name: &str, expected_file: Option<&str>) {
    let dir = suite_dir().join("ipynb");
    let native = fs::read_to_string(dir.join(name)).unwrap();
    let doc = json::from_json(&oracle(&["-f", "native", "-t", "json"], &native)).unwrap();
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("ipynb");
    options.wrap_text = WrapOption::WrapNone;
    let expected = expected_file.map_or_else(
        || oracle(&["-f", "native", "-t", "ipynb", "--wrap=none"], &native),
        |name| fs::read_to_string(dir.join(name)).unwrap(),
    );
    let mut context = Context::native();
    context
        .state
        .resource_path
        .insert(0, suite_dir().to_string_lossy().into());
    let actual = weavon_ipynb::writer("ipynb")
        .unwrap()
        .write(&doc, &options, &mut context)
        .unwrap()
        .into_bytes();
    let actual = String::from_utf8(actual).unwrap();
    let normalize = |text: &str| {
        text.lines()
            .map(|line| {
                if line.starts_with("   \"id\": \"") && line.trim().len() == 44 {
                    let id = &line[10..46];
                    assert_eq!(&id[14..15], "4");
                    assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
                    "   \"id\": \"UUID\""
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(actual.ends_with('\n'));
    let expected = normalize(&expected);
    let actual = normalize(&actual);
    let difference = expected
        .lines()
        .zip(actual.lines())
        .position(|(a, b)| a != b);
    assert!(difference.is_none(), "{difference:?}");
    assert_eq!(expected.len(), actual.len());
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn mime_writer() {
    write_fixture("mime.native", Some("mime.out.ipynb"));
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn simple_writer() {
    write_fixture("simple.in.native", None);
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn command_6367_reader() {
    let cases = command_cases("case.id == 'command/6367.md#1'");
    assert_eq!(cases.len(), 1);
    let (input, expected) = (&cases[0].stdin, &cases[0].expected);
    assert_eq!(&oracle(&["-f", "ipynb", "-t", "org"], input), expected);
    ast(
        input,
        IpynbOutput::Best,
        "org",
        &oracle(&["-f", "ipynb", "-t", "json"], input),
    );
}
