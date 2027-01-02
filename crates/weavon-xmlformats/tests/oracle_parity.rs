//! Compares the XML formats with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> without loading Haskell sources.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::{fs, io, path::Path, process::Output};

use weavon_ast::{Pandoc, json};
use weavon_core::{Context, Reader, ReaderOptions, Sources, WrapOption, WriterOptions};
use weavon_templates::Template;
use weavon_testkit::parity::{
    TestResult, command_cases, env_path, json_difference, oracle, oracle_document, recorded_cases,
    suite_dir, text_difference,
};

fn run(args: &[&str], input: &[u8]) -> Output {
    oracle(args, input, &suite_dir())
}

fn read_json(format: &str, input: &[u8]) -> TestResult<Pandoc> {
    oracle_document(format, input, &suite_dir())
}

fn read_case(format: &str, input: &str, quiet: bool) -> TestResult<Option<String>> {
    let expected = run(&["-f", format, "-t", "json"], input.as_bytes());
    let (actual_exit, actual, stderr) = read(format, input, quiet)?;
    Ok(compare_reader(&expected, actual_exit, &actual, &stderr))
}

fn write_case(from: &str, format: &str, input: &[u8], args: &[&str]) -> TestResult<Option<String>> {
    let doc = read_json(from, input)?;
    let mut command = vec!["-f", "json", "-t", format];
    command.extend(args);
    let output = run(&command, json::to_json(&doc).as_bytes());
    compare_write(&doc, format, args, &output)
}

fn compare_write(
    doc: &Pandoc,
    format: &str,
    args: &[&str],
    output: &Output,
) -> TestResult<Option<String>> {
    let mut options = WriterOptions::default();
    options.extensions = weavon_core::default_extensions(format);
    options.prefer_ascii = args.contains(&"--ascii");
    options.wrap_text = if args.contains(&"--wrap=preserve") {
        WrapOption::WrapPreserve
    } else if args.contains(&"--wrap=none") {
        WrapOption::WrapNone
    } else {
        WrapOption::WrapAuto
    };
    if args.contains(&"-s") && format != "fb2" {
        let source = weavon_data::default_template(format)
            .ok_or_else(|| io::Error::other("Missing template."))?;
        options.template = Some(Template::compile(
            &format!("default.{format}"),
            source,
            128,
            &mut |name| {
                let filename = Path::new(name)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(name);
                let filename = filename
                    .trim_end_matches(".jats_archiving")
                    .trim_end_matches(".jats_publishing");
                let candidates = [format!("templates/{name}"), format!("templates/{filename}")];
                candidates
                    .iter()
                    .find_map(|candidate| weavon_data::data_file(candidate))
                    .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                    .ok_or_else(|| io::Error::other(format!("Missing template partial {name}.")))
            },
        )?);
    }
    let writer =
        weavon_xmlformats::writer(format).ok_or_else(|| io::Error::other("Missing writer."))?;
    let mut context = Context::native();
    context.state.resource_path = vec![weavon_ast::Text::new(
        suite_dir().to_string_lossy().as_ref(),
    )];
    let (exit, actual, err) = match writer.write(doc, &options, &mut context) {
        Ok(output) => {
            let mut text = output.into_bytes();
            if !text.ends_with(b"\n") {
                text.push(b'\n');
            }
            (0, text, log(&context))
        }
        Err(error) => (error.exit_code(), Vec::new(), format!("{error}\n")),
    };
    if output.status.code() != Some(exit) || output.stderr != err.as_bytes() {
        return Ok(Some(format!(
            "exit {exit}, expected {:?}; stderr {err:?}, expected {:?}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(text_difference(&output.stdout, &actual))
}

#[test]
#[ignore = "Requires the external command fixtures and Pandoc 3.14 oracle."]
fn wave9_xmlformats() -> TestResult {
    let readers = [
        "10594.md#1",
        "5885.md#1",
        "6541.md#1",
        "6719.md#1",
        "6719.md#2",
        "6791.md#1",
        "8365.md#1",
        "8437.md#3",
        "8867.md#1",
        "bits-book.md#1",
    ];
    let writers = [
        "10152.md#4",
        "11342.md#1",
        "5119.md#1",
        "7041.md#1",
        "8344.md#1",
        "ascii.md#5",
        "ascii.md#6",
    ];
    let wanted = readers.iter().chain(&writers);
    let wanted: Vec<String> = wanted.map(|id| format!("command/{id}")).collect();
    let cases = command_cases(&format!("case.id in {wanted:?}"));
    let mut reader_report = Report::default();
    let mut writer_report = Report::default();
    for case in &cases {
        let (id, input, args) = (case.id.as_str(), case.stdin.as_str(), case.args());
        let from = case.option("-f").unwrap_or("markdown");
        let to = case
            .option("-t")
            .ok_or_else(|| io::Error::other("Missing output format."))?;
        let flags: Vec<_> = args
            .iter()
            .copied()
            .filter(|arg| matches!(*arg, "-s" | "--ascii"))
            .collect();
        if id
            .strip_prefix("command/")
            .is_some_and(|id| readers.contains(&id))
        {
            reader_report.record(
                id,
                (|| {
                    let quiet = args.contains(&"--quiet");
                    let mut json_args = vec!["-f", from, "-t", "json"];
                    if quiet {
                        json_args.push("--quiet");
                    }
                    let expected = run(&json_args, input.as_bytes());
                    let (exit, actual, stderr) = read(from, input, quiet)?;
                    if (flags.contains(&"-s")
                        || expected.status.code() != Some(exit)
                        || expected.stderr != stderr.as_bytes())
                        && let Some(diff) = compare_reader(&expected, exit, &actual, &stderr)
                    {
                        return Ok(Some(diff));
                    }
                    let expected = run(&args, input.as_bytes());
                    let mut render = vec!["-f", "json", "-t", to];
                    render.extend(flags);
                    let actual = run(&render, &actual);
                    Ok(
                        (!actual.status.success() || actual.stdout != expected.stdout).then(|| {
                            format!(
                                "Expected output {:?}, got {:?}",
                                String::from_utf8_lossy(&expected.stdout),
                                String::from_utf8_lossy(&actual.stdout)
                            )
                        }),
                    )
                })(),
            );
        } else {
            writer_report.record(
                id,
                (|| {
                    let expected = run(&args, input.as_bytes());
                    let doc = read_json(from, input.as_bytes())?;
                    compare_write(&doc, to, &flags, &expected)
                })(),
            );
        }
    }
    reader_report.finish("X-R", readers.len());
    writer_report.finish("X-W", writers.len());

    let mut ids = Report::default();
    let input = b"# Title {#a:b}\n\n[Label]{#c.d} [See](#a:b) ![](a.png){#g:h}\n";
    for format in ["jats_archiving", "jats_publishing", "jats_articleauthoring"] {
        ids.record(format, write_case("markdown", format, input, &[]));
    }
    ids.finish("JATS XML identifiers", 3);
    Ok(())
}

fn log(context: &Context) -> String {
    context
        .log()
        .iter()
        .filter(|message| message.level() == weavon_core::Verbosity::Warning)
        .map(|message| format!("[WARNING] {}\n", message.text()))
        .collect()
}

fn read(format: &str, input: &str, quiet: bool) -> TestResult<(i32, Vec<u8>, String)> {
    let Some(Reader::Text(reader)) = weavon_xmlformats::reader(format) else {
        return Err(io::Error::other("Missing reader.").into());
    };
    let mut context = Context::pure();
    let mut opts = ReaderOptions::default();
    opts.extensions = weavon_core::default_extensions(format);
    Ok(
        match reader.read(&Sources::from_text(input), &opts, &mut context) {
            Ok(doc) => (
                0,
                json::to_json(&doc).into_bytes(),
                if quiet { String::new() } else { log(&context) },
            ),
            Err(err) => (err.exit_code(), Vec::new(), format!("{err}\n")),
        },
    )
}

fn compare_reader(
    expected: &Output,
    actual_exit: i32,
    actual: &[u8],
    stderr: &str,
) -> Option<String> {
    if expected.status.code() != Some(actual_exit) || expected.stderr != stderr.as_bytes() {
        return Some(format!(
            "exit {actual_exit}, expected {:?}; stderr {stderr:?}, expected {:?}",
            expected.status.code(),
            String::from_utf8_lossy(&expected.stderr)
        ));
    }
    if actual_exit != 0 {
        return (actual != expected.stdout).then(|| "Different output on failure.".into());
    }
    json_difference(
        &serde_json::from_slice(&expected.stdout).unwrap(),
        &serde_json::from_slice(actual).unwrap(),
    )
}

#[derive(Default)]
struct Report {
    count: usize,
    failures: Vec<String>,
}

impl Report {
    fn record(&mut self, id: &str, result: TestResult<Option<String>>) {
        self.count += 1;
        match result {
            Ok(None) => {}
            Ok(Some(diff)) => self.failures.push(format!("{id}: {diff}")),
            Err(error) => self.failures.push(format!("{id}: {error}")),
        }
    }

    fn finish(self, name: &str, count: usize) {
        assert_eq!(self.count, count);
        println!(
            "{name}: {}/{} passed",
            self.count - self.failures.len(),
            self.count
        );
        assert!(self.failures.is_empty(), "{}", self.failures.join("\n"));
    }
}

#[test]
#[ignore = "Requires external Pandoc fixtures and oracle."]
fn testsuite() -> TestResult {
    let cases = command_cases(
        "case.id.split('/')[-1].split('#')[0] in (
            'docbook-bibliography.md', 'figures-jats.md', 'jats-figure-alt-text.md', 'figures-fb2.md')",
    );
    let mut report = Report::default();
    for case in &cases {
        let (id, input) = (case.id.as_str(), case.stdin.as_str());
        let from = case.option("-f").unwrap_or_default();
        let to = case.option("-t").unwrap_or_default();
        let result = if to == "native" {
            read_case(from, input, case.args().contains(&"--quiet"))
        } else {
            write_case(from, to, input.as_bytes(), &[])
        };
        report.record(id, result);
    }

    for (format, files) in [
        (
            "docbook",
            &[
                "docbook-reader.docbook",
                "docbook-chapter.docbook",
                "docbook-xref.docbook",
            ][..],
        ),
        ("jats", &["jats-reader.xml"][..]),
        (
            "fb2",
            &[
                "fb2/reader/emphasis.fb2",
                "fb2/reader/epigraph.fb2",
                "fb2/reader/meta.fb2",
                "fb2/reader/notes.fb2",
                "fb2/reader/poem.fb2",
                "fb2/reader/titles.fb2",
            ][..],
        ),
    ] {
        for file in files {
            let input = fs::read_to_string(suite_dir().join(file))?;
            report.record(file, read_case(format, &input, false));
        }
    }
    for format in [
        "docbook4",
        "docbook5",
        "jats_archiving",
        "jats_publishing",
        "jats_articleauthoring",
        "tei",
    ] {
        for (file, args) in [("writer.native", &["-s"][..]), ("tables.native", &[][..])] {
            let input = fs::read(suite_dir().join(file))?;
            report.record(
                &format!("{format}/{file}"),
                write_case("native", format, &input, args),
            );
        }
    }
    for file in ["nordics", "planets", "students"] {
        let input = fs::read(suite_dir().join(format!("tables/{file}.native")))?;
        report.record(file, write_case("native", "jats_archiving", &input, &[]));
    }
    for (name, from, file, args) in [
        (
            "basic",
            "markdown",
            "fb2/basic.markdown",
            &["--wrap=preserve"][..],
        ),
        ("images", "markdown", "fb2/images.markdown", &[][..]),
        (
            "images-embedded",
            "html",
            "fb2/images-embedded.html",
            &[][..],
        ),
        ("math", "markdown", "fb2/math.markdown", &[][..]),
        ("meta", "markdown", "fb2/meta.markdown", &[][..]),
        ("tables", "native", "tables.native", &[][..]),
        ("testsuite", "native", "writer.native", &[][..]),
        ("titles", "markdown", "fb2/titles.markdown", &[][..]),
    ] {
        let input = fs::read(suite_dir().join(file))?;
        report.record(
            &format!("fb2/{name}"),
            write_case(from, "fb2", &input, args),
        );
    }
    report.finish("Testsuite", 38);
    Ok(())
}

#[test]
#[ignore = "Requires the external corpus and oracle."]
fn corpus() -> TestResult {
    let path = env_path("WEAVON_CORPUS");
    let mut report = Report::default();
    for entry in fs::read_dir(path)? {
        let path = entry?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("xml") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let format = if name.starts_with("systemd-") {
            "docbook"
        } else if name.starts_with("jats-pmc") {
            "jats"
        } else {
            continue;
        };
        let input = fs::read_to_string(&path)?;
        report.record(name, read_case(format, &input, false));
    }
    report.finish("Corpus", 12);
    Ok(())
}

#[test]
#[ignore = "Requires the BITS conformance fixtures and oracle."]
fn bits() -> TestResult {
    let mut report = Report::default();
    for (id, input, stored) in &recorded_cases("bits") {
        report.record(
            id,
            (|| {
                let result = run(&["-f", "bits", "-t", "json"], input.as_bytes());
                let (exit, actual, stderr) = read("bits", input, false)?;
                if stored["exit"].as_i64() != Some(i64::from(exit))
                    || stored["stderr"].as_str() != Some(&stderr)
                {
                    return Ok(Some(format!(
                        "Different exit status or diagnostics: {exit}, {stderr}"
                    )));
                }
                Ok(compare_reader(&result, exit, &actual, &stderr).or_else(|| {
                    json_difference(
                        &serde_json::from_str(stored["stdout"].as_str().unwrap()).unwrap(),
                        &serde_json::from_slice(&actual).unwrap(),
                    )
                }))
            })(),
        );
    }
    report.finish("BITS", 40);
    Ok(())
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn docbook_review_cases() -> TestResult {
    let mut report = Report::default();
    for tag in [
        "note",
        "tip",
        "caution",
        "warning",
        "important",
        "example",
        "informalexample",
        "figure",
        "informalfigure",
        "mediaobject",
        "literallayout",
        "bridgehead",
        "formalpara",
        "abstract",
        "glosslist",
        "epigraph",
        "calloutlist",
        "procedure",
        "substeps",
    ] {
        let xml = format!("<para>a<{tag}><para>n</para></{tag}>b</para>");
        report.record(tag, read_case("docbook", &xml, false));
    }
    for (id, xml) in [
        (
            "mediaobject image",
            "<para>a<mediaobject><imageobject><imagedata fileref='image.png'/></imageobject></mediaobject>b</para>",
        ),
        (
            "abstract metadata",
            "<article><abstract><title>T</title><para>x</para></abstract></article>",
        ),
        (
            "literal layout inline formatting",
            "<literallayout> a  b\n\t c\n\n<emphasis> x </emphasis> y\n</literallayout>",
        ),
        (
            "literal layout monospaced",
            "<literallayout class='monospaced' id='code' language='rust'>\na\n  b\n</literallayout>",
        ),
        (
            "question and answer",
            "<qandaset><qandadiv><title>D</title><qandaentry><question><para>q</para><para>r</para></question><answer><para><emphasis>a</emphasis></para></answer></qandaentry></qandadiv></qandaset>",
        ),
        (
            "author order",
            "<info><authorgroup><author><firstname>J</firstname><surname>D</surname></author></authorgroup><author><personname><firstname>K</firstname><surname>B</surname></personname></author></info>",
        ),
    ] {
        report.record(id, read_case("docbook", xml, false));
    }
    report.finish("DocBook review cases", 25);
    Ok(())
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn docbook_link_roles_follow_classes() -> TestResult {
    let input = b"<https://a.test> [https://b.test](https://b.test) [label](https://c.test){.uri}";
    for format in ["docbook4", "docbook5"] {
        assert_eq!(
            write_case("markdown", format, input, &[])?,
            None,
            "{format}"
        );
    }
    Ok(())
}
