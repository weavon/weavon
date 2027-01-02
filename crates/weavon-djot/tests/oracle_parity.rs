//! Parity tests for Djot.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;

use weavon_ast::{Block, Pandoc, json};
use weavon_core::{Context, FormatSpec, Reader, ReaderOptions, Sources, WriterOptions};
use weavon_testkit::parity::{
    self, document_difference, env_path, success, suite_dir, text_difference,
};

fn oracle(args: &[&str], input: &str) -> (String, String) {
    let output = parity::oracle(args, input, &suite_dir());
    let stderr = String::from_utf8(output.stderr.clone()).unwrap();
    (success(output).unwrap(), stderr)
}

fn ast(expected: &str, actual: &Pandoc) {
    assert_eq!(document_difference(expected, actual), None);
}

fn equal_text(expected: &str, actual: &str) {
    assert_eq!(text_difference(expected, actual), None);
}

fn read(input: &str, context: &mut Context) -> Pandoc {
    let Reader::Text(reader) = weavon_djot::reader("djot").unwrap() else {
        unreachable!()
    };
    reader
        .read(
            &Sources::from_text(input),
            &ReaderOptions::default(),
            context,
        )
        .unwrap()
}

fn write(doc: &Pandoc, options: &WriterOptions) -> String {
    let bytes = weavon_djot::writer("djot")
        .unwrap()
        .write(doc, options, &mut Context::pure())
        .unwrap()
        .into_bytes();
    String::from_utf8(bytes).unwrap()
}

#[test]
#[ignore = "Requires the Pandoc oracle and corpus"]
fn corpus() {
    let root = env_path("WEAVON_CORPUS");
    let mut failures = Vec::new();
    for name in ["advanced", "cli", "corelang", "formats", "intro"] {
        let source = fs::read_to_string(root.join(format!("jaq-{name}.dj"))).unwrap();
        let (expected, stderr) = oracle(&["-f", "djot", "-t", "json"], &source);
        let mut context = Context::pure();
        let actual = read(&source, &mut context);
        let warnings = context
            .log()
            .iter()
            .map(|msg| format!("{}\n", msg.render()))
            .collect::<String>();
        if std::panic::catch_unwind(|| {
            ast(&expected, &actual);
            assert_eq!(warnings, stderr);
        })
        .is_err()
        {
            failures.push(name);
        } else {
            println!("PASS {name}");
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn fixture_reader() {
    let input = fs::read_to_string(suite_dir().join("djot-reader.djot")).unwrap();
    let native = fs::read_to_string(suite_dir().join("djot-reader.native")).unwrap();
    let (expected, _) = oracle(&["-f", "native", "-t", "json"], &native);
    ast(&expected, &read(&input, &mut Context::pure()));
}

fn writer_fixture(name: &str, standalone: bool) {
    let native = fs::read_to_string(suite_dir().join(format!("{name}.native"))).unwrap();
    let (json, _) = oracle(&["-f", "native", "-t", "json"], &native);
    let doc = json::from_json(&json).unwrap();
    let mut options = WriterOptions::default();
    options.columns = 80;
    if standalone {
        options.template = Some(
            weavon_templates::Template::compile(
                "default.djot",
                weavon_data::default_template("djot").unwrap(),
                128,
                &mut |_| Ok::<_, std::io::Error>(String::new()),
            )
            .unwrap(),
        );
    }
    let expected = fs::read_to_string(suite_dir().join(format!("{name}.djot"))).unwrap();
    let actual = write(&doc, &options);
    equal_text(&expected, &actual);
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn fixture_writer() {
    writer_fixture("writer", true);
}

#[test]
#[ignore = "Requires the Pandoc oracle and fixtures"]
fn fixture_tables() {
    writer_fixture("tables", false);
}

#[test]
#[ignore = "Requires the Pandoc oracle and command fixtures"]
fn command_cases() {
    let names = "'10459.md', '10984.md', '11014.md', '5793.md', 'mdoc-Bl-column.md'";
    let cases = parity::command_cases(&format!(
        "case.id.split('/')[-1].split('#')[0] in {{{names}}}"
    ));
    assert_eq!(cases.len(), 7);
    let mut failed = Vec::new();
    for case in cases {
        let (id, input, expected) = (&case.id, case.stdin.as_str(), &case.expected);
        let args = case.args();
        let (oracle_output, stderr) = oracle(&args, input);
        assert!(stderr.is_empty());
        assert_eq!(&oracle_output, expected);
        if std::panic::catch_unwind(|| {
            let from = args[args.iter().position(|arg| *arg == "-f").unwrap() + 1];
            let to = args[args.iter().position(|arg| *arg == "-t").unwrap() + 1];
            if to == "djot" {
                let doc = json::from_json(&oracle(&["-f", from, "-t", "json"], input).0).unwrap();
                let actual = write(&doc, &WriterOptions::default());
                equal_text(expected, &actual);
            } else {
                let mut doc = read(input, &mut Context::pure());
                let expected_json = if args.contains(&"--shift-heading-level-by=-1") {
                    if let [Block::Div(div_b)] = doc.blocks.as_mut_slice()
                        && let [Block::Header(hdr_b)] = div_b.1.as_mut_slice()
                        && hdr_b.0 == 1
                    {
                        doc.meta.insert(
                            "title",
                            weavon_ast::MetaValue::MetaInlines(std::mem::take(&mut hdr_b.2)),
                        );
                        div_b.1.clear();
                    }
                    oracle(&["-f", "native", "-t", "json"], expected).0
                } else {
                    oracle(&["-f", from, "-t", "json"], input).0
                };
                ast(&expected_json, &doc);
                if to == "html" {
                    let (rendered, _) = oracle(&["-f", "json", "-t", "html"], &json::to_json(&doc));
                    equal_text(expected, &rendered);
                }
            }
        })
        .is_err()
        {
            failed.push(id.to_string());
        } else {
            println!("PASS {id}");
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
#[ignore = "Requires the Pandoc oracle"]
fn extension_flags() {
    for (extension, input) in [
        ("sourcepos", "日\n本\n"),
        ("sourcepos", "é *é*  \n日\n"),
        ("sourcepos", "# Heading\n\nA *bold* word.\n"),
        ("sourcepos", "A\n\n- x\n- y\n\nB\n"),
        ("sourcepos", "| a | b |\n|---|---|\n| c | d |\n"),
        ("east_asian_line_breaks", "日\n本\n"),
    ] {
        let format = format!("djot+{extension}");
        let spec = FormatSpec::parse(&format);
        let mut options = ReaderOptions::default();
        options.extensions = spec.extensions().unwrap();
        let Reader::Text(reader) = weavon_djot::reader("djot").unwrap() else {
            unreachable!()
        };
        let actual = reader
            .read(&Sources::from_text(input), &options, &mut Context::pure())
            .unwrap();
        ast(&oracle(&["-f", &format, "-t", "json"], input).0, &actual);
    }
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn longtail_block_quote_positions() {
    let mut options = ReaderOptions::default();
    options.extensions = FormatSpec::parse("djot+sourcepos").extensions().unwrap();
    let Reader::Text(reader) = weavon_djot::reader("djot").unwrap() else {
        unreachable!();
    };
    for source in [
        "> A",
        "> A\n> B",
        "> - a",
        "> - a\n> - b",
        "a\nb",
        "- a\n- b",
    ] {
        let (expected, _) = oracle(&["-f", "djot+sourcepos", "-t", "json"], source);
        let actual = reader
            .read(&Sources::from_text(source), &options, &mut Context::pure())
            .unwrap();
        ast(&expected, &actual);
    }
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn paragraph_rules_and_attribute_comments() {
    for input in [
        "text\n---\nmore\n\n---\n",
        "text\n- - -\n\n***\n",
        "![alt](image.png){width=50% height=3in}",
        "![alt](image.png){width=50% ignored % height=\"3in\"}",
        "![alt](image.png){width=\"50%\" height=3in}",
    ] {
        let (expected, _) = oracle(&["-f", "djot", "-t", "json"], input);
        ast(&expected, &read(input, &mut Context::pure()));
    }
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn longtail_writer_parity() {
    for (format, input) in [
        ("markdown", "| one\n|   two\n\n[link](https://x/a(b))"),
        (
            "html",
            "<table><tr><td colspan=\"2\"><p>A</p><p>B</p></td></tr><tr><td>C</td><td>D</td></tr></table>",
        ),
        (
            "html",
            "<table><tr><td colspan=\"2\">A</td></tr><tr><td>B</td><td>C</td></tr></table>",
        ),
        (
            "html",
            "<table><thead><tr><th>A</th><th>B</th></tr></thead><tr><td>one<br>two</td><td>C</td></tr></table>",
        ),
    ] {
        let (tree, _) = oracle(&["-f", format, "-t", "json"], input);
        let (expected, _) = oracle(&["-f", "json", "-t", "djot"], &tree);
        let actual = write(&json::from_json(&tree).unwrap(), &WriterOptions::default());
        assert_eq!(expected, actual, "{input}");
    }
}
