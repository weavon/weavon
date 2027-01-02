//! Compare roff conversions with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> and the recorded baseline.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;
use std::process::Output;

use weavon_ast::Pandoc;
use weavon_core::{Context, FormatSpec, Reader, ReaderOptions, Source, Sources, WriterOptions};
use weavon_templates::{Template, Val};
use weavon_testkit::parity::{
    assert_version, command_cases, document_difference, env_path, oracle, oracle_document, passes,
    recorded_cases, suite_dir, text_difference,
};

fn run(flags: &[&str], input: &str) -> Output {
    oracle(flags, input, &suite_dir())
}

fn document(format: &str, input: &str) -> Pandoc {
    oracle_document(format, input, &suite_dir()).unwrap()
}

fn compare_text(name: &str, actual: &str, expected: &str) -> bool {
    passes(name, text_difference(expected, actual))
}

fn compare_doc(name: &str, actual: &Pandoc, expected: &Pandoc) -> bool {
    let expected = weavon_ast::json::to_json(expected);
    passes(name, document_difference(&expected, actual))
}

fn read(format: &str, text: &str, name: &str, ctx: &mut Context) -> weavon_core::Result<Pandoc> {
    let spec = FormatSpec::parse(format);
    let Reader::Text(reader) = weavon_roff::reader(&spec.name).unwrap() else {
        panic!("The reader must accept text.");
    };
    let mut options = ReaderOptions::default();
    options.extensions = spec.extensions().unwrap();
    reader.read(
        &Sources(vec![Source {
            name: name.into(),
            text: text.into(),
        }]),
        &options,
        ctx,
    )
}

fn write(format: &str, doc: &Pandoc, flags: &[&str]) -> String {
    let mut options = WriterOptions::default();
    for (i, flag) in flags.iter().enumerate() {
        match *flag {
            "--ascii" => options.prefer_ascii = true,
            "--columns=80" => options.columns = 80,
            "-s" | "--standalone" => {
                let template = weavon_data::default_template(format).unwrap();
                options.template = Some(
                    Template::compile::<()>(
                        &format!("default.{format}"),
                        template,
                        128,
                        &mut |_| Err(()),
                    )
                    .unwrap(),
                );
            }
            flag if flag.starts_with("-V") => {
                let value = flag.strip_prefix("-V").unwrap();
                let value = if value.is_empty() {
                    flags[i + 1]
                } else {
                    value
                };
                let (name, value) = value.split_once('=').unwrap();
                options.variables.insert(name, Val::text(value));
            }
            _ => {}
        }
    }
    let writer = weavon_roff::writer(format).unwrap();
    let output = writer.write(doc, &options, &mut Context::pure()).unwrap();
    let bytes = output.into_bytes();
    let text = std::str::from_utf8(&bytes).unwrap();
    if text.is_empty() || text.ends_with('\n') {
        text.into()
    } else {
        format!("{text}\n")
    }
}

fn commands() -> (usize, usize) {
    let formats = r#"("man", "mdoc", "ms")"#;
    let option = |flag| format!(r#"(args[args.index("{flag}") + 1] if "{flag}" in args else "")"#);
    let (from, to) = (option("-f"), option("-t"));
    let cases = command_cases(&format!(
        r#"args and args[0] == "pandoc" and "|" not in args
        and (re.split("[+-]", {from})[0] in {formats} or {to} in {formats})"#
    ));
    let mut matched = 0;
    let mut total = 0;
    for case in &cases {
        let (name, input, golden) = (&case.id, &case.stdin, &case.expected);
        let from = case.option("-f").unwrap_or("markdown");
        let to = case.option("-t").unwrap_or("html");
        total += 1;
        let flags = case.args();
        let expected = run(&flags, input);
        assert!(expected.status.success(), "{name}");
        let expected = std::str::from_utf8(&expected.stdout).unwrap();
        assert_eq!(
            expected.trim_end_matches('\n'),
            golden.trim_end_matches('\n'),
            "{name}"
        );
        let passed = if matches!(to, "man" | "ms") {
            compare_text(name, &write(to, &document(from, input), &flags), expected)
        } else {
            match read(from, input, "", &mut Context::pure()) {
                Ok(doc) => compare_doc(name, &doc, &document(from, input)),
                Err(err) => {
                    eprintln!("{name}: {err}");
                    false
                }
            }
        };
        matched += usize::from(passed);
    }
    (matched, total)
}

fn legacy() -> usize {
    let mut passed = 0;
    let input = fs::read_to_string(suite_dir().join("man-reader.man")).unwrap();
    let expected = fs::read_to_string(suite_dir().join("man-reader.native")).unwrap();
    let expected = document("native", &expected);
    let actual = read("man", &input, "", &mut Context::pure()).unwrap();
    passed += usize::from(compare_doc("old/man/reader", &actual, &expected));
    for (format, input, target, standalone) in [
        ("man", "testsuite.native", "writer.man", true),
        ("man", "tables.native", "tables.man", false),
        ("ms", "testsuite.native", "writer.ms", true),
        ("ms", "tables.native", "tables.ms", false),
    ] {
        let mut flags = vec!["--columns=80", "-Vpandoc-version="];
        if standalone {
            flags.push("-s");
            if format == "ms" {
                flags.push("-Vpdf-engine=pdfroff");
            }
        }
        let input = fs::read_to_string(suite_dir().join(input)).unwrap();
        let expected = fs::read_to_string(suite_dir().join(target)).unwrap();
        let actual = write(format, &document("native", &input), &flags);
        passed += usize::from(compare_text(target, &actual, &expected));
    }
    passed
}

fn corpus() -> usize {
    let corpus = env_path("WEAVON_CORPUS");
    let mut passed = 0;
    for name in [
        "man-jq",
        "man-lz4",
        "man-pandoc-citeproc",
        "man-zstd",
        "openbsd-doas",
        "openbsd-httpd-conf",
        "openbsd-ksh",
        "openbsd-mg",
        "openbsd-ssh",
        "openbsd-tmux",
    ] {
        let path = corpus.join(format!("{name}.1"));
        let path = path.to_str().unwrap();
        let format = if name.starts_with("man-") {
            "man"
        } else {
            "mdoc"
        };
        let expected = run(&["-f", format, "-t", "json", path], "");
        let input = fs::read_to_string(path).unwrap();
        let mut ctx = Context::pure();
        let actual = read(format, &input, path, &mut ctx);
        let ok = match actual {
            Ok(doc) if expected.status.success() => {
                let other =
                    weavon_ast::json::from_json(std::str::from_utf8(&expected.stdout).unwrap())
                        .unwrap();
                ctx.log().is_empty()
                    && expected.stderr.is_empty()
                    && compare_doc(name, &doc, &other)
            }
            Err(err) if expected.status.code() == Some(err.exit_code()) => {
                expected.stdout.is_empty()
                    && compare_text(
                        name,
                        &format!("{err}\n"),
                        std::str::from_utf8(&expected.stderr).unwrap(),
                    )
            }
            other => {
                eprintln!(
                    "{name}: expected exit {}, Weavon result {}",
                    expected.status,
                    if let Err(err) = other {
                        err.to_string()
                    } else {
                        "success".into()
                    }
                );
                false
            }
        };
        passed += usize::from(ok);
    }
    passed
}

fn conformance() -> usize {
    let mut exact = 0;
    for (id, input, reference) in &recorded_cases("mdoc") {
        let output = run(&["-f", "mdoc", "-t", "json"], input);
        assert_eq!(
            output.status.code(),
            Some(reference["exit"].as_i64().unwrap() as i32),
            "{id}"
        );
        assert_eq!(
            output.stdout,
            reference["stdout"].as_str().unwrap().as_bytes(),
            "{id}"
        );
        assert_eq!(
            output.stderr,
            reference["stderr"].as_str().unwrap().as_bytes(),
            "{id}"
        );
        let mut ctx = Context::pure();
        let actual = read("mdoc", input, "", &mut ctx).unwrap();
        let reference =
            weavon_ast::json::from_json(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
        exact += usize::from(ctx.log().is_empty() && compare_doc(id, &actual, &reference));
    }
    exact
}

#[test]
#[ignore = "Requires the Pandoc oracle, its text fixtures, and the local corpus."]
fn oracle_parity() {
    assert_version();
    let (commands, count) = commands();
    assert_eq!(count, 29);
    let legacy = legacy();
    let corpus = corpus();
    let mdoc = conformance();
    eprintln!(
        "Testsuite {}/34 ({commands}/29 commands and {legacy}/5 legacy fixtures)",
        commands + legacy
    );
    eprintln!("Corpus {corpus}/10");
    eprintln!("Mdoc conformance {mdoc}/40 exact");
    check_man_regressions();
    check_ms_highlighting();
    check_synopsis_subsection();
    assert_eq!((commands, legacy, corpus, mdoc), (29, 5, 10, 40));
}

fn check_man_regressions() {
    let page = "one line of text\n".repeat(300);
    let mut host = weavon_core::PureHost::default();
    host.files
        .insert("./big.man".into(), page.as_bytes().to_vec());
    let mut ctx = Context::new(Box::new(host));
    let actual = read("man", ".so big.man\n", "", &mut ctx).unwrap();
    assert!(ctx.log().is_empty());
    assert!(compare_doc(
        "man include stub",
        &actual,
        &document("man", &page)
    ));

    let input = ".TH X 1\n.TS\nc c\nl l.\nA\tB\n1\t2\n.TE\n";
    let actual = read("man", input, "", &mut Context::pure()).unwrap();
    assert!(compare_doc(
        "man multiline tbl format",
        &actual,
        &document("man", input)
    ));
}

fn check_ms_highlighting() {
    let flags = ["-s", "-Vpandoc-version="];
    let input = "A value of $x^2$.\n\n```rust\nlet n = 1;\n```\n";
    let expected = run(&["-t", "ms", flags[0], flags[1]], input);
    assert!(expected.status.success() && expected.stderr.is_empty());
    assert!(compare_text(
        "ms with math and syntax highlighting",
        &write("ms", &document("markdown", input), &flags),
        std::str::from_utf8(&expected.stdout).unwrap(),
    ));

    // The default registry highlights Python, as the oracle does.
    let input = "```python\nprint(1)\n```\n";
    let expected = run(&["-t", "ms"], input);
    assert!(expected.status.success() && expected.stderr.is_empty());
    assert!(compare_text(
        "ms with Python highlighting",
        &write("ms", &document("markdown", input), &[]),
        std::str::from_utf8(&expected.stdout).unwrap(),
    ));
}

fn check_synopsis_subsection() {
    let input = ".Sh SYNOPSIS\n.Nm x\n.Ss Sub\ntext\n";
    let expected = run(&["-f", "mdoc", "-t", "json"], input);
    assert_eq!(expected.status.code(), Some(64));
    assert!(expected.stdout.is_empty());
    let error = read("mdoc", input, "", &mut Context::pure()).unwrap_err();
    assert_eq!(error.exit_code(), 64);
    let diagnostic = std::str::from_utf8(&expected.stderr).unwrap();
    assert_eq!(format!("{error}\n"), diagnostic);
}

#[test]
#[ignore = "Requires the Pandoc 3.14 executable."]
fn predefined_strings_and_spanned_tables() {
    assert_version();
    let source = concat!(
        ".TH X 1\n.PP\n",
        r#"Say \*(lqhi\*(rq and \*(Tm and \*[lq]x\*[rq] \*R. [\*S] [\*(HF]"#,
        "\n",
        r#".BR \-v ", " \-\-verbose"#,
        "\n",
    );
    let actual = read("man", source, "", &mut Context::pure()).unwrap();
    assert_eq!(actual, document("man", source));

    let source = concat!(
        "<table><thead><tr><th rowspan='2'>A</th><th>B</th></tr>",
        "<tr><th>C</th></tr></thead><tbody>",
        "<tr><td colspan='2'><p>one</p><p>two</p></td></tr>",
        "</tbody></table>"
    );
    let doc = document("html", source);
    for format in ["man", "ms"] {
        let output = run(&["-f", "html", "-t", format], source);
        assert!(output.status.success());
        let expected = String::from_utf8(output.stdout).unwrap();
        assert!(compare_text(format, &write(format, &doc, &[]), &expected));
    }
}

#[test]
#[ignore = "Requires the Pandoc 3.14 executable."]
fn medium_highlighting_and_ms_bibliography() {
    assert_version();
    for (finding, format, input) in [
        (
            "M1 man block",
            "man",
            "~~~python\ndef f(x):\n    return x # note\n~~~",
        ),
        ("M1 ms inline", "ms", "`x = 1`{.python} and `plain`"),
        (
            "M1 ms small caps",
            "ms",
            "[Small CAPS *mixed* foo-bar]{.smallcaps}",
        ),
        (
            "W10-W11 ms bibliography",
            "ms",
            concat!(
                "::: {.references .csl-bib-body .hanging-indent entry-spacing=1 line-spacing=2}\n",
                "::: {#ref-a .csl-entry}\nFirst. Second.\n\nThird. Fourth.\n:::\n",
                "::: {#ref-b .csl-entry}\n[2 ]{.csl-left-margin}[Fifth. Sixth.]{.csl-right-inline}\n:::\n",
                ":::\n"
            ),
        ),
    ] {
        let doc = document("markdown", input);
        let expected = run(&["-t", format], input);
        assert!(expected.status.success());
        assert!(compare_text(
            finding,
            &write(format, &doc, &[]),
            std::str::from_utf8(&expected.stdout).unwrap(),
        ));
    }
}
