//! Checks wiki readers and writers against the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> oracle.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use weavon_ast::{Pandoc, json};
use weavon_core::{
    Context, FormatSpec, Reader, ReaderOptions, Source, Sources, WrapOption, WriterOptions,
};

const FORMATS: [&str; 4] = ["mediawiki", "dokuwiki", "jira", "creole"];

struct Oracle {
    path: PathBuf,
    fixtures: PathBuf,
}

impl Oracle {
    fn run(&self, args: &[&str], input: &str) -> Output {
        let mut child = Command::new(&self.path)
            .current_dir(&self.fixtures)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the Pandoc oracle");
        let mut stdin = child.stdin.take().expect("open oracle input");
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let _ = stdin.write_all(input.as_bytes());
            });
            child.wait_with_output().expect("read oracle output")
        })
    }

    fn ast(&self, format: &str, input: &str) -> Pandoc {
        let output = self.run(&["-f", format, "-t", "json"], input);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        json::from_json(&String::from_utf8_lossy(&output.stdout)).expect("decode oracle JSON")
    }
}

fn read(format: &str, name: &str, text: &str) -> weavon_core::Result<Pandoc> {
    let spec = FormatSpec::parse(format);
    let Some(Reader::Text(reader)) = weavon_wiki::reader(&spec.name) else {
        panic!("missing reader for {format}");
    };
    let mut options = ReaderOptions::default();
    options.extensions = spec.extensions()?;
    let sources = Sources(vec![Source {
        name: name.into(),
        text: text.into(),
    }]);
    reader.read(&sources, &options, &mut Context::pure())
}

fn write(format: &str, doc: &Pandoc, standalone: bool, wrap: WrapOption) -> String {
    let spec = FormatSpec::parse(format);
    let writer = weavon_wiki::writer(&spec.name).expect("wiki writer");
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions().expect("writer extensions");
    options.wrap_text = wrap;
    if standalone {
        let name = format!("default.{}", spec.name);
        let source = weavon_data::default_template(&spec.name).expect("wiki template");
        options.template = Some(
            weavon_templates::Template::compile(&name, source, 128, &mut |_: &str| -> Result<
                String,
                (),
            > { Err(()) })
            .expect("compile wiki template"),
        );
    }
    let bytes = writer
        .write(doc, &options, &mut Context::pure())
        .expect("render wiki text")
        .into_bytes();
    let mut text = String::from_utf8(bytes).expect("UTF-8 wiki text");
    if !standalone && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn from_file(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

type Report = BTreeMap<(String, &'static str), (usize, usize)>;

fn record(
    report: &mut Report,
    format: &str,
    group: &'static str,
    id: &str,
    actual: &str,
    expected: &str,
) {
    let (passed, total) = report.entry((format.into(), group)).or_default();
    *total += 1;
    if actual == expected {
        *passed += 1;
    } else {
        let offset = actual
            .as_bytes()
            .iter()
            .zip(expected.as_bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let snippet = |text: &str| {
            String::from_utf8_lossy(
                &text.as_bytes()[offset.saturating_sub(35)..(offset + 110).min(text.len())],
            )
            .into_owned()
        };
        eprintln!(
            "{group}/{id} differs at byte {offset}\n  want {:?}\n  got  {:?}",
            snippet(expected),
            snippet(actual)
        );
        panic!("Unexpected wiki difference in {group}/{id}");
    }
}

fn corpus(oracle: &Oracle, report: &mut Report) {
    let root = PathBuf::from(
        std::env::var_os("WEAVON_CORPUS").expect("Set WEAVON_CORPUS and WEAVON_ORACLE_PANDOC"),
    );
    let mut files: Vec<_> = fs::read_dir(root)
        .expect("list wiki corpus")
        .map(|entry| entry.expect("read corpus entry").path())
        .collect();
    files.sort();
    for file in files {
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let format = if name.starts_with("wp-") && name.ends_with(".wiki") {
            "mediawiki"
        } else if name.starts_with("creole-") && name.ends_with(".creole") {
            "creole"
        } else {
            continue;
        };
        let path = file.to_str().expect("UTF-8 corpus path");
        let expected = oracle.run(&["-f", format, "-t", "json", path], "");
        let text = from_file(&file);
        let actual = read(format, path, &text);
        let expected = if expected.status.success() {
            json::to_json(
                &json::from_json(&String::from_utf8_lossy(&expected.stdout))
                    .expect("oracle corpus AST"),
            )
        } else {
            assert_eq!(
                expected.status.code(),
                Some(64),
                "unexpected oracle error for {name}"
            );
            format!(
                "64\n{}",
                String::from_utf8_lossy(&expected.stderr).trim_end_matches('\n')
            )
        };
        let actual = match actual {
            Ok(doc) => json::to_json(&doc),
            Err(error) => format!("{}\n{}", error.exit_code(), error),
        };
        record(report, format, "corpus", name, &actual, &expected);
    }
}

fn old(oracle: &Oracle, report: &mut Report) {
    for (format, input, expected) in [
        (
            "mediawiki",
            "mediawiki-reader.wiki",
            "mediawiki-reader.native",
        ),
        ("jira", "jira-reader.jira", "jira-reader.native"),
        ("creole", "creole-reader.txt", "creole-reader.native"),
    ] {
        let input = from_file(&oracle.fixtures.join(input));
        let expected = oracle.ast("native", &from_file(&oracle.fixtures.join(expected)));
        let actual =
            read(format, "", &input).map_or_else(|err| err.to_string(), |doc| json::to_json(&doc));
        record(
            report,
            format,
            "old",
            "reader",
            &actual,
            &json::to_json(&expected),
        );
    }

    // The inventory gives duplicate MediaWiki case names. Test both writer
    // entry points with the same public fixture and the default template.
    let cases = [
        (
            "mediawiki",
            "writer/basic",
            "writer.native",
            "writer.mediawiki",
            false,
        ),
        (
            "mediawiki",
            "writer/basic#2",
            "writer.native",
            "writer.mediawiki",
            true,
        ),
        (
            "mediawiki",
            "writer/tables",
            "tables.native",
            "tables.mediawiki",
            false,
        ),
        (
            "mediawiki",
            "writer/tables#2",
            "tables.native",
            "tables.mediawiki",
            true,
        ),
        (
            "mediawiki",
            "writer/nordics table",
            "tables/nordics.native",
            "tables/nordics.mediawiki",
            false,
        ),
        (
            "mediawiki",
            "writer/planets table",
            "tables/planets.native",
            "tables/planets.mediawiki",
            false,
        ),
        (
            "mediawiki",
            "writer/students table",
            "tables/students.native",
            "tables/students.mediawiki",
            false,
        ),
        ("jira", "writer/basic", "writer.native", "writer.jira", true),
        (
            "jira",
            "writer/tables",
            "tables.native",
            "tables.jira",
            false,
        ),
        (
            "dokuwiki",
            "writer/basic",
            "writer.native",
            "writer.dokuwiki",
            false,
        ),
        (
            "dokuwiki",
            "writer/tables",
            "tables.native",
            "tables.dokuwiki",
            false,
        ),
    ];
    for (format, id, input, expected, standalone) in cases {
        let doc = oracle.ast("native", &from_file(&oracle.fixtures.join(input)));
        let actual = write(format, &doc, standalone, WrapOption::WrapAuto);
        let expected = from_file(&oracle.fixtures.join(expected));
        record(report, format, "old", id, &actual, &expected);
    }
    for (id, file) in [
        ("external images", "dokuwiki_external_images"),
        ("inline_formatting", "dokuwiki_inline_formatting"),
        ("multiblock table", "dokuwiki_multiblock_table"),
    ] {
        let doc = oracle.ast(
            "native",
            &from_file(&oracle.fixtures.join(format!("{file}.native"))),
        );
        let input = from_file(&oracle.fixtures.join(format!("{file}.dokuwiki")));
        let (actual, expected) = if id == "external images" {
            (
                read("dokuwiki", "", &input)
                    .map_or_else(|err| err.to_string(), |doc| json::to_json(&doc)),
                json::to_json(&doc),
            )
        } else {
            (write("dokuwiki", &doc, false, WrapOption::WrapAuto), input)
        };
        record(report, "dokuwiki", "old", id, &actual, &expected);
    }
}

fn commands(oracle: &Oracle, report: &mut Report) {
    let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/pandoc-testsuite");
    let discovery = Command::new("python3")
        .args([
            "-B",
            "-c",
            r#"
import json, re, sys
sys.path.insert(0, sys.argv[1])
import suite
found = suite.Discovery()
suite.discover_commands(sys.argv[2], found)
wiki = re.compile(r"\b(mediawiki|dokuwiki|jira|creole)\b", re.I)
print(json.dumps([vars(case) for case in found.cases if wiki.search(case.command)]))
"#,
        ])
        .arg(tools)
        .arg(&oracle.fixtures)
        .output()
        .expect("discover wiki command fixtures");
    assert!(
        discovery.status.success(),
        "{}",
        String::from_utf8_lossy(&discovery.stderr)
    );
    let cases: Vec<Value> =
        serde_json::from_slice(&discovery.stdout).expect("decode command fixtures");
    assert_eq!(cases.len(), 64);
    for case in cases {
        let field = |name: &str| case[name].as_str().expect("command fixture field");
        let command = field("command");
        let args: Vec<_> = command.split_whitespace().collect();
        let argument = |short, default| {
            args.windows(2)
                .find_map(|pair| (pair[0] == short).then_some(pair[1]))
                .unwrap_or(default)
        };
        let from = argument("-f", "markdown");
        let to = argument("-t", "html");
        let wiki = |spec: &str| {
            FORMATS
                .into_iter()
                .find(|format| FormatSpec::parse(spec).name == *format)
        };
        let input = field("stdin");
        let document = if wiki(from).is_some() {
            read(from, "", input)
        } else {
            Ok(oracle.ast(from, input))
        };
        let actual = match document {
            Err(error) => error.to_string(),
            Ok(doc) if wiki(to).is_some() => {
                let wrapping = if args.contains(&"--wrap=preserve") {
                    WrapOption::WrapPreserve
                } else {
                    WrapOption::WrapAuto
                };
                write(to, &doc, args.contains(&"-s"), wrapping)
            }
            Ok(doc) => {
                let output = oracle.run(&["-f", "json", "-t", to], &json::to_json(&doc));
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                String::from_utf8(output.stdout).expect("UTF-8 command output")
            }
        };
        record(
            report,
            wiki(from).or_else(|| wiki(to)).expect("wiki command"),
            "command",
            field("id"),
            &actual,
            field("expected"),
        );
    }
}

#[test]
#[ignore = "Requires the installed Pandoc oracle, fixtures, and corpus"]
fn oracle_parity() {
    let oracle = Oracle {
        path: PathBuf::from(
            std::env::var_os("WEAVON_ORACLE_PANDOC")
                .expect("Set WEAVON_ORACLE_PANDOC to the Pandoc executable"),
        ),
        fixtures: PathBuf::from(
            std::env::var_os("WEAVON_PANDOC_SRC")
                .expect("Set WEAVON_PANDOC_SRC and WEAVON_ORACLE_PANDOC"),
        )
        .join("test"),
    };
    let mut report = Report::new();
    corpus(&oracle, &mut report);
    old(&oracle, &mut report);
    commands(&oracle, &mut report);
    for format in FORMATS {
        for group in ["corpus", "old", "command"] {
            let (passed, count) = report
                .get(&(format.into(), group))
                .copied()
                .unwrap_or_default();
            eprintln!("{format} {group} {passed}/{count}");
        }
    }
    assert_eq!(report.values().map(|(_, total)| total).sum::<usize>(), 100);
    assert_eq!(
        report.values().map(|(passed, _)| passed).sum::<usize>(),
        100
    );
}

#[test]
#[ignore = "Requires the Pandoc 3.14 executable."]
fn wave_10_wiki_regressions() {
    let oracle = Oracle {
        path: PathBuf::from(
            std::env::var_os("WEAVON_ORACLE_PANDOC")
                .expect("Set WEAVON_ORACLE_PANDOC to the Pandoc executable"),
        ),
        fixtures: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
    };
    let table = concat!(
        "<table><thead><tr><th rowspan='2'>Long</th><th>B</th></tr>",
        "<tr><th>C</th></tr></thead><tbody><tr><td colspan='2'>wide</td></tr></tbody></table>"
    );
    let fenced = [
        "~~~{.foo .numberLines startFrom=3}",
        "<&>",
        "~~~",
        "",
        "~~~{.python .numberLines startFrom=3}",
        "<&>",
        "~~~",
    ]
    .join("\n");
    let cases = [
        ("markdown", "jira", r"[g](h) [s](dir/page.html) [e]()"),
        (
            "markdown",
            "jira",
            "\\* star\n\n\\+ plus\n\n\\| pipe | x\n\nsnake_case\n",
        ),
        ("native", "jira", r#"[Para [Str "a\\b"]]"#),
        ("html", "jira", table),
        ("html", "dokuwiki", table),
        (
            "markdown",
            "dokuwiki",
            "1. Item:\n\n   | a | b |\n   |---|---|\n   | 1 | 2 |\n\n2. Code:\n\n   ~~~\n   x\n   ~~~\n",
        ),
        (
            "markdown",
            "dokuwiki",
            "- ~~~\n  code\n  ~~~\n\nTerm\n: One\n: Two\n",
        ),
        (
            "markdown",
            "dokuwiki",
            "[lbl](mailto:a@b.c) <a@b.c> [a@b.c](mailto:a@b.c) [x](mailto:a@b.c?subject=hi) [a&b](mailto:a@b.c) [mail me](mailto:a@b.c) [*x* y](mailto:a@b.c) [a](MAILTO:a@b.c)",
        ),
        ("markdown", "mediawiki", fenced.as_str()),
    ];
    let images =
        "![a](a.png){width=50%} ![b](b.png){width=300px height=2in} ![c](c.png){width=10em}";
    for (from, to, input) in cases.into_iter().chain([
        ("markdown", "mediawiki", images),
        ("markdown", "dokuwiki", images),
        ("markdown", "dokuwiki", "![a](a.png){width=10em}"),
    ]) {
        let doc = oracle.ast(from, input);
        let output = oracle.run(&["-f", from, "-t", to, "--wrap=none"], input);
        assert!(output.status.success());
        let expected = String::from_utf8(output.stdout).unwrap();
        let actual = write(to, &doc, false, WrapOption::WrapNone);
        assert_eq!(actual, expected, "{to}: {input}");
    }
    let input = "||H1||H2||H3||\n||Row|x|y|\n|a|b|c|\n";
    assert_eq!(read("jira", "", input).unwrap(), oracle.ast("jira", input));
}

#[test]
#[ignore = "Requires the Pandoc 3.14 executable."]
fn medium_wiki_cases() {
    let oracle = Oracle {
        path: PathBuf::from(
            std::env::var_os("WEAVON_ORACLE_PANDOC")
                .expect("Set WEAVON_ORACLE_PANDOC to the Pandoc executable."),
        ),
        fixtures: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
    };
    for (format, input) in [
        (
            "dokuwiki",
            "a <user@example.com> <bad@x> <not an email> x<a@b.com>y",
        ),
        ("creole", "[[https://x.test|{{cat.png|A cat}}]]\n"),
        ("creole", "|=A|=B\n|x|y\n|z|\nEnd\n"),
        (
            "creole",
            "The <<<plugin foo>>> after.\n\nx<<<skip>>>y\n\n<<<a\nb>>>\n",
        ),
        (
            "twiki",
            "<pre id=\"sample\">\nabc &amp; xyz\n  two\n</pre> suffix",
        ),
        (
            "twiki",
            "<blockquote>Some *bold* text.</blockquote>\n\n<blockquote>\nAnother one.\n</blockquote>",
        ),
    ] {
        assert_eq!(
            read(format, "", input).unwrap(),
            oracle.ast(format, input),
            "{format}: {input}"
        );
    }
    for (from, format, input) in [
        (
            "html",
            "xwiki",
            "<table><tr><td><p>one</p><p>two</p></td><td>x</td></tr></table>",
        ),
        (
            "markdown",
            "xwiki",
            "| one\n| two\n\n`x`{.python} `y`{.unknown}",
        ),
        (
            "markdown",
            "jira",
            "Before.\n\n$$\\begin{aligned}a&=b\\\\c&=d\\end{aligned}$$\n\nAfter.",
        ),
        (
            "markdown",
            "jira",
            "[Small Caps]{.smallcaps} <https://x.test> <a@b.com> [mail](mailto:a@b.com) ![*alt*](i.png){width=2in} ![alt](i.png){.thumbnail}",
        ),
        (
            "markdown",
            "jira",
            "> outer\n>\n>> inner\n>>\n>> two paragraphs\n>\n> end\n",
        ),
        ("markdown", "jira", "> outer\n>\n>> last quote\n"),
        (
            "markdown",
            "mediawiki",
            "[]{} [text]{}\n\n::: {#refs .references .csl-bib-body entry-spacing=1 line-spacing=2}\nText.\n:::",
        ),
    ] {
        let doc = oracle.ast(from, input);
        let output = oracle.run(&["-f", from, "-t", format, "--wrap=none"], input);
        assert!(output.status.success());
        assert_eq!(
            write(format, &doc, false, WrapOption::WrapNone),
            String::from_utf8(output.stdout).unwrap(),
            "{format}: {input}"
        );
    }
}
