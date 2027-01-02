//! Compares the additional wiki formats with their reference fixtures.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;
use std::path::Path;

use serde_json::Value;
use weavon_ast::{Pandoc, json};
use weavon_core::{Context, FormatSpec, Reader, ReaderOptions, Sources, WriterOptions};
use weavon_testkit::parity::{document_difference, oracle, success, suite_dir, text_difference};

const READERS: [&str; 3] = ["tikiwiki", "twiki", "vimwiki"];
const WRITERS: [&str; 2] = ["xwiki", "zimwiki"];

fn read(format: &str, text: &str, context: &mut Context) -> weavon_core::Result<Pandoc> {
    let spec = FormatSpec::parse(format);
    let Some(Reader::Text(reader)) = weavon_wiki::reader(&spec.name) else {
        panic!("Missing reader for {format}");
    };
    let mut options = ReaderOptions::default();
    options.extensions = spec.extensions()?;
    reader.read(&Sources::from_text(text), &options, context)
}

fn write(
    format: &str,
    doc: &Pandoc,
    standalone: bool,
    context: &mut Context,
) -> weavon_core::Result<String> {
    let writer = weavon_wiki::writer(format).expect("Get wiki writer");
    let template = standalone.then(|| {
        let name = format!("default.{format}");
        let source = weavon_data::default_template(format).expect("Get wiki template");
        weavon_templates::Template::compile(
            &name,
            source,
            128,
            &mut |_: &str| -> Result<String, ()> { Err(()) },
        )
        .expect("Compile wiki template")
    });
    let mut options = WriterOptions::default();
    options.template = template;
    let output = writer.write(doc, &options, context)?;
    let mut text = String::from_utf8(output.into_bytes()).expect("Decode wiki output");
    if !standalone && !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn load(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path.as_ref())
        .unwrap_or_else(|err| panic!("{}: {err}", path.as_ref().display()))
}

#[test]
#[ignore = "Uses the local conformance fixtures"]
fn reader_baselines() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    let mut failures = Vec::new();
    for format in READERS {
        let cases = load(root.join(format!("cases/reader-baseline/{format}.toml")));
        let expected = load(root.join(format!("expected/reader-baseline/{format}.json")));
        let expected: Value = serde_json::from_str(&expected).expect("Decode baseline");
        let units = expected["units"].as_object().expect("Get baseline units");
        assert_eq!(units.len(), 40);
        let (header, cases) = cases
            .split_once("\n[[case]]\n")
            .expect("Read baseline header");
        assert_eq!(header.trim(), format!("from = \"{format}\""));
        let mut total = 0;
        let mut passed = 0;
        // These fixtures use one literal multiline input and one ID per case.
        for case in cases.split("\n[[case]]\n") {
            let (id, data) = case.split_once("\ninput = ").expect("Read baseline input");
            let id = id
                .strip_prefix("id = \"")
                .and_then(|s| s.strip_suffix('"'))
                .expect("Read baseline ID");
            let input = data
                .trim_end()
                .strip_prefix("'''\n")
                .and_then(|s| s.strip_suffix("'''"))
                .expect("Read literal block");
            let expected = &units[&format!("{id}#read")];
            let doc = read(format, input, &mut Context::pure());
            let (code, stdout, stderr) = match doc {
                Ok(doc) => (0, json::to_json(&doc), String::new()),
                Err(err) => (err.exit_code(), String::new(), format!("{err}\n")),
            };
            let json_value = |s: &str| serde_json::from_str::<Value>(s).ok();
            total += 1;
            if expected["exit"] == code
                && expected["stderr"] == stderr
                && json_value(expected["stdout"].as_str().unwrap()) == json_value(&stdout)
            {
                passed += 1;
            } else {
                failures.push(format!(
                    "{format}/{id}\nexpected: {}\nactual: {stdout}{stderr}",
                    expected["stdout"].as_str().unwrap()
                ));
            }
        }
        assert_eq!(total, 40);
        eprintln!("{format} baseline {passed}/{total}");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn run(args: &[&str], input: &str) -> String {
    let output = oracle(args, input, &suite_dir());
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    success(output).expect("Run the oracle")
}

fn native(source: &str) -> Pandoc {
    json::from_json(&run(&["-f", "native", "-t", "json"], source)).expect("Decode reference AST")
}

fn command_cases(text: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    text.split("```\n").filter_map(|block| {
        let (command, rest) = block.strip_prefix("% pandoc ")?.split_once('\n')?;
        let (input, expected) = rest.split_once("^D\n")?;
        Some((
            command,
            input,
            if expected.ends_with("\n\n") {
                &expected[..expected.len() - 1]
            } else {
                expected
            },
        ))
    })
}

#[test]
#[ignore = "Uses the upstream reference fixtures and Pandoc oracle"]
fn reader_oracle() {
    let mut failures = Vec::new();
    for (format, suffix) in [
        ("tikiwiki", "tikiwiki"),
        ("twiki", "twiki"),
        ("vimwiki", "wiki"),
    ] {
        let input = load(suite_dir().join(format!("{format}-reader.{suffix}")));
        let expected = native(&load(suite_dir().join(format!("{format}-reader.native"))));
        let actual = read(format, &input, &mut Context::pure()).expect("Read wiki fixture");
        let pass = actual == expected;
        eprintln!("{format} old {}/1", usize::from(pass));
        if !pass {
            let difference = document_difference(&json::to_json(&expected), &actual);
            failures.push(format!("{format} {difference:?}"));
        }
    }
    let mut commands = 0;
    let fixture = load(suite_dir().join("command/4722.md"));
    assert_eq!(command_cases(&fixture).count(), 2);
    for (command, input, expected) in command_cases(&fixture) {
        assert_eq!(command, "-f tikiwiki -t native");
        let actual =
            read("tikiwiki", input, &mut Context::pure()).expect("Read TikiWiki command input");
        if actual == native(expected) {
            commands += 1;
        } else {
            failures.push(format!("TikiWiki command differs for {input:?}"));
        }
    }
    eprintln!("tikiwiki command {commands}/2");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[ignore = "Uses the upstream reference fixtures and Pandoc oracle"]
fn writer_oracle() {
    let mut failures = Vec::new();
    for format in WRITERS {
        let mut old = 0;
        for (input, expected, standalone) in [
            ("testsuite.native", "writer", true),
            ("tables.native", "tables", false),
        ] {
            let source = load(suite_dir().join(input));
            let doc = native(&source);
            let mut args = vec![
                "-f",
                "native",
                "-t",
                format,
                "--columns=80",
                "-V",
                "pandoc-version=",
            ];
            if standalone {
                args.push("-s");
            }
            let expected = load(suite_dir().join(format!("{expected}.{format}")));
            assert_eq!(run(&args, &source), expected);
            let actual =
                write(format, &doc, standalone, &mut Context::pure()).expect("Write wiki fixture");
            if actual == expected {
                old += 1;
            } else {
                let difference = text_difference(&expected, &actual);
                failures.push(format!("{format}/{input} {difference:?}"));
            }
        }
        eprintln!("{format} old {old}/2");
        let fixture = load(suite_dir().join(format!("command/figures-{format}.md")));
        assert_eq!(command_cases(&fixture).count(), 1);
        for (command, input, expected) in command_cases(&fixture) {
            assert_eq!(command, format!("-f native -t {format}"));
            assert_eq!(run(&["-f", "native", "-t", format], input), expected);
            let actual = write(format, &native(input), false, &mut Context::pure())
                .expect("Write wiki command input");
            eprintln!("{format} command {}/1", usize::from(actual == expected));
            if actual != expected {
                failures.push(format!("{format} command: {actual:?} != {expected:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn zimwiki_truncates_fractional_image_dimensions() {
    use weavon_ast::{Attr, Block, Inline, Meta, Target};
    use weavon_core::CompatMode;

    let img_px = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![Inline::image(
            Attr::new(
                "",
                vec![],
                vec![
                    ("width".into(), "150.5".into()),
                    ("height".into(), "0.7".into()),
                ],
            ),
            vec![Inline::Str("a".into())],
            Target::new("i.png", ""),
        )])],
    };
    let img_in = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::image(
                Attr::new("", vec![], vec![("width".into(), "1.3in".into())]),
                vec![Inline::Str("a".into())],
                Target::new("i.png", ""),
            ),
            Inline::Space,
            Inline::Str("b".into()),
        ])],
    };

    for compat in [CompatMode::Pandoc, CompatMode::Native] {
        let mut context = Context::pure();
        context.set_compat_mode(compat);
        assert_eq!(
            write("zimwiki", &img_px, false, &mut context).expect("Write zimwiki px image"),
            "{{i.png?150x0|a}}\n"
        );
        assert_eq!(
            write("zimwiki", &img_in, false, &mut context).expect("Write zimwiki inch image"),
            "a {{i.png?124|a}} b\n"
        );
    }
}
