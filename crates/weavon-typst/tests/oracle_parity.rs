//! Compares Typst conversions with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use std::env;
use std::io;
use std::path::Path;

use weavon_ast::{Pandoc, json};
use weavon_core::{
    Context, FormatSpec, HighlightMethod, Reader, ReaderOptions, Source, Sources, WrapOption,
    WriterOptions,
};
use weavon_templates::Template;
use weavon_testkit::parity::{
    CommandCase, TestResult, agree, command_cases, document_difference, env_path, oracle_text,
    suite_dir, text_difference,
};

fn oracle(dir: &Path, args: &[&str], input: &str) -> TestResult<String> {
    oracle_text(args, input, dir)
}

fn text_diff(expected: &str, actual: &str) -> TestResult {
    agree(text_difference(expected, actual))
}

fn ast_diff(expected: &str, actual: &Pandoc) -> TestResult {
    agree(document_difference(expected, actual))
}

fn read(name: &str, input: String, format: &str, standalone: bool) -> TestResult<Pandoc> {
    let Some(Reader::Text(reader)) = weavon_typst::reader("typst") else {
        return Err(io::Error::other("Missing Typst reader.").into());
    };
    let mut opts = ReaderOptions::default();
    opts.extensions = FormatSpec::parse(format).extensions()?;
    opts.standalone = standalone;
    Ok(reader.read(
        &Sources(vec![Source {
            name: name.into(),
            text: input.into(),
        }]),
        &opts,
        &mut Context::native(),
    )?)
}

fn writer_options(standalone: bool) -> TestResult<WriterOptions> {
    let mut opts = WriterOptions::default();
    opts.extensions = FormatSpec::parse("typst").extensions()?;
    if standalone {
        let template = weavon_data::default_template("typst")
            .ok_or_else(|| io::Error::other("Missing Typst template."))?;
        opts.template = Some(Template::compile(
            "default.typst",
            template,
            128,
            &mut |path| {
                weavon_data::data_file(&format!("templates/{path}"))
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        io::Error::other(format!("Missing template partial {path}.").as_str())
                    })
            },
        )?);
    }
    Ok(opts)
}

fn write(doc: &Pandoc, opts: &WriterOptions) -> TestResult<String> {
    let writer =
        weavon_typst::writer("typst").ok_or_else(|| io::Error::other("Missing Typst writer."))?;
    let mut text = String::from_utf8(writer.write(doc, opts, &mut Context::pure())?.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn command_case(dir: &Path, case: &CommandCase) -> TestResult {
    let (args, input) = (case.args(), case.stdin.as_str());
    let source = case.option("-f").unwrap_or("markdown");
    let target = case.option("-t").unwrap_or("native");
    let standalone = args.contains(&"-s");
    if target == "native" {
        let mut oracle_args: Vec<_> = args.iter().copied().filter(|arg| *arg != "-s").collect();
        if let Some(output) = oracle_args.iter_mut().find(|arg| **arg == "native") {
            *output = "json";
        }
        return ast_diff(
            &oracle(dir, &oracle_args, input)?,
            &read("", input.into(), source, standalone)?,
        );
    }
    let doc = if source.starts_with("typst") {
        read("", input.into(), source, standalone)?
    } else {
        json::from_json(&oracle(dir, &["-f", source, "-t", "json"], input)?)?
    };
    let mut opts = writer_options(standalone)?;
    for arg in &args {
        if let Some(style) = arg.strip_prefix("--syntax-highlighting=") {
            opts.highlight_method = match style {
                "none" => HighlightMethod::None,
                "idiomatic" => HighlightMethod::Idiomatic,
                "default" => HighlightMethod::Default,
                name => HighlightMethod::Style(name.into()),
            };
        }
    }
    text_diff(&oracle(dir, &args, input)?, &write(&doc, &opts)?)
}

fn fixture(dir: &Path, path: &str, standalone: bool, wrap: WrapOption) -> TestResult {
    let mut args = vec![
        "-f",
        "native",
        "-t",
        "typst",
        "--columns=80",
        "-V",
        "pandoc-version=",
        path,
    ];
    if standalone {
        args.push("-s");
    }
    if wrap == WrapOption::WrapNone {
        args.push("--wrap=none");
    }
    let expected = oracle(dir, &args, "")?;
    if wrap == WrapOption::WrapAuto {
        let fixture = if standalone {
            dir.join("writer.typst")
        } else {
            dir.join(path).with_extension("typst")
        };
        text_diff(&std::fs::read_to_string(fixture)?, &expected)?;
    }
    let doc = json::from_json(&oracle(dir, &["-f", "native", "-t", "json", path], "")?)?;
    let mut opts = writer_options(standalone)?;
    opts.columns = 80;
    opts.wrap_text = wrap;
    opts.variables.insert("pandoc-version", "");
    text_diff(&expected, &write(&doc, &opts)?)
}

fn record(name: &str, result: TestResult, failures: &mut Vec<String>) {
    if let Err(error) = result {
        eprintln!("FAIL {name}\n{error}");
        failures.push(name.into());
    }
}

#[test]
#[ignore = "Requires Pandoc 3.14, its test files, and the corpus"]
fn oracle_parity() -> TestResult {
    let dir = suite_dir();
    let cases = command_cases("case.id.startswith('command/typst-')");
    assert_eq!(cases.len(), 39);
    let mut failures = Vec::new();
    for case in &cases {
        record(&case.id, command_case(&dir, case), &mut failures);
    }
    let fixture_name = dir.join("typst-reader.typ");
    let fixture_name = fixture_name.to_string_lossy();
    let doc = read(
        &fixture_name,
        std::fs::read_to_string(fixture_name.as_ref())?,
        "typst",
        false,
    );
    record(
        "old/typst/reader/typst-reader",
        doc.and_then(|doc| {
            ast_diff(
                &oracle(&dir, &["-f", "typst", "-t", "json", "typst-reader.typ"], "")?,
                &doc,
            )
        }),
        &mut failures,
    );
    for (name, file, standalone, wrap) in [
        ("basic", "testsuite.native", true, WrapOption::WrapAuto),
        ("basic#2", "testsuite.native", true, WrapOption::WrapNone),
        (
            "nordics table",
            "tables/nordics.native",
            false,
            WrapOption::WrapAuto,
        ),
        (
            "planets table",
            "tables/planets.native",
            false,
            WrapOption::WrapAuto,
        ),
        (
            "students table",
            "tables/students.native",
            false,
            WrapOption::WrapAuto,
        ),
        ("tables", "tables.native", false, WrapOption::WrapAuto),
        ("tables#2", "tables.native", false, WrapOption::WrapNone),
    ] {
        record(
            &format!("old/typst/writer/{name}"),
            fixture(&dir, file, standalone, wrap),
            &mut failures,
        );
    }
    let suite_failed = failures.len();
    let corpus = env_path("WEAVON_CORPUS");
    for name in [
        "appreciated-letter",
        "charged-ieee",
        "icicle",
        "wonderous-book",
    ] {
        let name = format!("typst-{name}-lib.typ");
        let file = corpus.join(&name);
        let doc = read(
            &file.to_string_lossy(),
            std::fs::read_to_string(&file)?,
            "typst",
            false,
        );
        record(
            &name,
            doc.and_then(|doc| {
                ast_diff(
                    &oracle(&corpus, &["-f", "typst", "-t", "json", &name], "")?,
                    &doc,
                )
            }),
            &mut failures,
        );
    }
    eprintln!(
        "Command and fixture parity {}/47. Corpus parity {}/4.",
        47 - suite_failed,
        4 - (failures.len() - suite_failed)
    );
    assert!(failures.is_empty(), "Failed cases {failures:?}");
    Ok(())
}

#[test]
#[ignore = "Requires Pandoc 3.14"]
fn review_oracle_parity() -> TestResult {
    use std::fmt::Write as _;
    use weavon_ast::{Block, Inline};

    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut functions = String::new();
    for index in 0..64 {
        writeln!(functions, "#let f{index}(x) = x")?;
    }
    functions.push_str("#f63[ok]");
    let mut lists = String::new();
    for level in 0..45 {
        writeln!(lists, "{}- x", "  ".repeat(level))?;
    }
    let emph = format!("{}x{}", "#emph[".repeat(60), "]".repeat(60));
    let sum = format!("#(1{})", " + 1".repeat(119));
    let mut failures = Vec::new();
    let reader_cases = [
        ("64 functions", functions.as_str()),
        ("60 emphasis levels", &emph),
        ("120 terms", &sum),
        ("45 list levels", &lists),
        (
            "30 recursive calls",
            "#let f(n) = if n == 0 { 0 } else { 1 + f(n - 1) }\n#f(30)",
        ),
        (
            "loop break",
            "#let i = 0\n#while true { i += 1; if i > 3 { break } }\n#i",
        ),
        (
            "loop continue",
            "#for i in range(3) { [x]; if i == 1 { continue }; [y] }",
        ),
        (
            "nested return",
            "#let f(t) = { if t { return [yes] }; [no] }\n#f(true)",
        ),
        ("string iteration", "#for c in \"aé😀\" [#c,]"),
        (
            "dictionary iteration",
            "#for (k, v) in (z: 1, a: 2) [#k=#v,]",
        ),
        ("heading label and reference", "= H\n<x>\nsee @x"),
        ("radix integers", "#(0x1F + 0o17 + 0b101)"),
    ];
    for (name, input) in reader_cases {
        record(
            name,
            (|| {
                let doc = read("", input.into(), "typst", false)?;
                ast_diff(&oracle(dir, &["-f", "typst", "-t", "json"], input)?, &doc)
            })(),
            &mut failures,
        );
    }
    let writer_cases = [
        (
            "ordered list and punctuation",
            "xx 12. y and z / w ; v ( u\n",
            "--columns=3",
            3,
            WrapOption::WrapAuto,
        ),
        (
            "list and heading markers",
            "aaa + b - c = d\n",
            "--columns=4",
            4,
            WrapOption::WrapAuto,
        ),
        (
            "preserved break",
            "a\n+ b\n",
            "--wrap=preserve",
            72,
            WrapOption::WrapPreserve,
        ),
        (
            "ordered list marker at line end",
            "xx\n12.\n",
            "--wrap=preserve",
            72,
            WrapOption::WrapPreserve,
        ),
    ];
    for (name, input, flag, columns, wrap) in writer_cases {
        record(
            name,
            (|| {
                let doc = json::from_json(&oracle(dir, &["-f", "markdown", "-t", "json"], input)?)?;
                let mut options = writer_options(false)?;
                options.columns = columns;
                options.wrap_text = wrap;
                text_diff(
                    &oracle(dir, &["-f", "markdown", "-t", "typst", flag], input)?,
                    &write(&doc, &options)?,
                )
            })(),
            &mut failures,
        );
    }
    record(
        "200 writer emphasis levels",
        (|| {
            let mut inline = Inline::Str("x".into());
            for _ in 0..200 {
                inline = Inline::Emph(vec![inline]);
            }
            let doc = Pandoc {
                blocks: vec![Block::Para(vec![inline])],
                ..Pandoc::default()
            };
            let writer = weavon_typst::writer("typst")
                .ok_or_else(|| io::Error::other("Missing Typst writer."))?;
            let mut context = Context::pure();
            context.limits.max_nesting_depth = 256;
            let output = writer.write(&doc, &writer_options(false)?, &mut context)?;
            let actual = String::from_utf8(output.into_bytes())?;
            let html = format!("{}x{}", "<em>".repeat(200), "</em>".repeat(200));
            let expected = oracle(dir, &["-f", "html", "-t", "typst"], &html)?;
            text_diff(expected.trim_end(), actual.trim_end())
        })(),
        &mut failures,
    );
    let total = reader_cases.len() + writer_cases.len() + 1;
    eprintln!(
        "Review regression parity {}/{total}.",
        total - failures.len()
    );
    assert!(failures.is_empty(), "Failed review cases {failures:?}");
    Ok(())
}
