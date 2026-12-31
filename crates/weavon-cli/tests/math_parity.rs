//! The math torture suite: differential parity of TeX math with Pandoc.
//!
//! `tests/data/math/cases.txt` holds the Markdown cases: delimiters, currency
//! signs, fractions, roots, scripts, environments, fonts, accents, macros and
//! malformed TeX. `tools/math-parity/make_golden.py` runs the oracle on each
//! case for each target and writes `tests/data/math/golden.json`. The targets
//! are each HTML math method (MathML, plain, MathJax, KaTeX, WebTeX,
//! GladTeX), LaTeX, Typst, Markdown, the native AST, the round trips through
//! LaTeX and HTML back to Markdown, and the math parts of ODT and EPUB.
//!
//! This test runs Weavon in Pandoc compat mode on the same cases and
//! compares the exit code, the standard output and the standard error.
//! `tests/data/math/known-differences.txt` lists the differences that stay,
//! each with a reason. A listed difference that no longer occurs also fails
//! the test, so the list stays current.
//!
//! Native checks follow: `--math-svg` gives valid inline SVG for each case in
//! native mode and is an unknown option in compat mode, and each case gives
//! a PDF preview with the embedded engine.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a broken fixture or a failed conversion stops the test"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;
use weavon_archive::zip::{Archive, ArchiveLimits};

/// The result of one conversion.
#[derive(Debug, PartialEq)]
struct Outcome {
    code: i64,
    stdout: Value,
    stderr: String,
}

/// Runs Weavon with `args` on `input` and returns the exit code and the outputs.
fn weavon(args: &[String], input: &[u8], compat: bool) -> (i64, Vec<u8>, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
    command.args(args);
    if compat {
        // ADR 28: the expected results are the results of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
        command.env("WEAVON_COMPAT", "pandoc-3.14");
    } else {
        command.env("WEAVON_COMPAT", "native");
    }
    run_with_input(&mut command, input)
}

fn run_with_input(command: &mut Command, input: &[u8]) -> (i64, Vec<u8>, String) {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("the program starts");
    let mut stdin = child.stdin.take().expect("standard input");
    let input = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child.wait_with_output().expect("the program ends");
    let _ = writer.join();
    (
        i64::from(output.status.code().unwrap_or(-1)),
        output.stdout,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(|item| item.as_str().expect("a string").to_owned())
        .collect()
}

/// The math parts of an ODT or EPUB package, as `make_golden.py` finds them.
fn math_parts(target: &str, package: &[u8]) -> Vec<String> {
    let mut archive = Archive::open(package, ArchiveLimits::default()).expect("a package");
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut parts = Vec::new();
    for name in names {
        let formula = name
            .strip_prefix("Formula-")
            .and_then(|rest| rest.strip_suffix("/content.xml"))
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
        let mut text = || {
            String::from_utf8(archive.read(&name).expect("an entry").expect("an entry"))
                .expect("UTF-8")
        };
        if target == "odt-formulas" && formula {
            parts.push(text());
        } else if target == "epub-math"
            && name.starts_with("EPUB/text/")
            && name.ends_with(".xhtml")
        {
            let text = text();
            let mut rest = text.as_str();
            while let Some(start) = rest.find("<math") {
                let Some(length) = rest[start..].find("</math>") else {
                    break;
                };
                let end = start + length + "</math>".len();
                parts.push(rest[start..end].to_owned());
                rest = &rest[end..];
            }
        }
    }
    parts
}

/// Runs one target of one case in compat mode, as `make_golden.py` runs Pandoc.
fn actual(golden: &Value, case: &Value, target: &str) -> Outcome {
    let source = vec![
        "-f".to_owned(),
        case["from"].as_str().expect("from").to_owned(),
    ];
    let input = case["input"].as_str().expect("input").as_bytes().to_vec();
    if let Some(args) = golden["packages"].get(target) {
        let mut args = [source, strings(args)].concat();
        args.extend(["-o".to_owned(), "-".to_owned()]);
        let (code, stdout, stderr) = weavon(&args, &input, true);
        let parts = if code == 0 {
            math_parts(target, &stdout)
        } else {
            Vec::new()
        };
        return Outcome {
            code,
            stdout: Value::from(parts),
            stderr,
        };
    }
    let mut data = input;
    let mut result = (0, String::new());
    for (index, step) in golden["targets"][target]
        .as_array()
        .expect("steps")
        .iter()
        .enumerate()
    {
        let mut args = if index == 0 {
            [source.clone(), strings(step)].concat()
        } else {
            strings(step)
        };
        // The recorded math golden outputs were captured on Unix with LF line endings.
        if cfg!(windows) {
            args.push("--eol=lf".to_owned());
        }
        let (code, stdout, stderr) = weavon(&args, &data, true);
        data = stdout;
        result = (code, stderr);
        if code != 0 {
            break;
        }
    }
    Outcome {
        code: result.0,
        stdout: Value::from(String::from_utf8_lossy(&data).into_owned()),
        stderr: result.1,
    }
}

fn golden() -> Value {
    serde_json::from_str(include_str!("data/math/golden.json")).expect("the golden file is JSON")
}

/// The listed differences: `CASE<TAB>TARGET<TAB>REASON`.
fn known_differences() -> BTreeSet<(String, String)> {
    include_str!("data/math/known-differences.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let mut fields = line.split('\t');
            let case = fields.next().expect("a case").to_owned();
            let target = fields.next().expect("a target").to_owned();
            assert!(
                fields.next().is_some_and(|reason| !reason.is_empty()),
                "{line}: no reason"
            );
            (case, target)
        })
        .collect()
}

/// Runs `jobs` on a few threads and returns the results in order.
fn parallel<T: Send + Sync, R: Send>(jobs: Vec<T>, work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(6));
    let queue = Mutex::new(jobs.iter().enumerate());
    let results = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().unwrap().next();
                    let Some((index, job)) = next else {
                        break;
                    };
                    let result = work(job);
                    results.lock().unwrap().insert(index, result);
                }
            });
        }
    });
    results.into_inner().unwrap().into_values().collect()
}

/// Shows the first line where two texts differ.
fn first_difference(expected: &Value, actual: &Value) -> String {
    let render = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    let (expected, actual) = (render(expected), render(actual));
    let mut expected_lines = expected.lines();
    let mut actual_lines = actual.lines();
    for number in 1.. {
        match (expected_lines.next(), actual_lines.next()) {
            (None, None) => break,
            (left, right) if left == right => {}
            (left, right) => {
                return format!(
                    "line {number}:\n    pandoc: {}\n    weavon: {}",
                    left.unwrap_or("<end>"),
                    right.unwrap_or("<end>")
                );
            }
        }
    }
    "the texts differ only in line ends".to_owned()
}

#[test]
fn each_math_case_matches_pandoc_for_each_target() {
    let golden = golden();
    let known = known_differences();
    let mut jobs = Vec::new();
    for case in golden["cases"].as_array().expect("cases") {
        for target in case["expected"].as_object().expect("targets").keys() {
            jobs.push((case, target.clone()));
        }
    }
    let outcomes = parallel(jobs.clone(), |(case, target)| actual(&golden, case, target));
    let mut failures = Vec::new();
    let mut found = BTreeSet::new();
    for ((case, target), actual) in jobs.iter().zip(outcomes) {
        let name = case["name"].as_str().expect("name").to_owned();
        let expected = &case["expected"][target];
        let expected = Outcome {
            code: expected["code"].as_i64().expect("code"),
            stdout: expected["stdout"].clone(),
            stderr: expected["stderr"].as_str().expect("stderr").to_owned(),
        };
        if actual == expected {
            continue;
        }
        let key = (name.clone(), target.clone());
        found.insert(key.clone());
        if known.contains(&key) {
            continue;
        }
        let detail = if actual.code != expected.code {
            format!(
                "exit code {} (pandoc) and {} (weavon)",
                expected.code, actual.code
            )
        } else if actual.stdout != expected.stdout {
            first_difference(&expected.stdout, &actual.stdout)
        } else {
            format!(
                "standard error:\n    pandoc: {:?}\n    weavon: {:?}",
                expected.stderr, actual.stderr
            )
        };
        failures.push(format!("{name} / {target}: {detail}"));
    }
    for stale in known.difference(&found) {
        failures.push(format!(
            "{} / {}: listed in known-differences.txt, but Weavon matches Pandoc now",
            stale.0, stale.1
        ));
    }
    assert!(
        failures.is_empty(),
        "{} math parity failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// True when the TeX in the `<title>` of an SVG element has only `\tag` and
/// `\label` commands, which draw nothing.
fn only_labels(svg: &str) -> bool {
    let Some(title) = svg
        .split_once("<title>")
        .and_then(|(_, rest)| rest.split_once("</title>"))
        .map(|(title, _)| title)
    else {
        return false;
    };
    let mut rest = title.trim();
    while let Some(after) = rest
        .strip_prefix("\\tag{")
        .or_else(|| rest.strip_prefix("\\label{"))
    {
        let Some((_, tail)) = after.split_once('}') else {
            return false;
        };
        rest = tail.trim();
    }
    rest.is_empty()
}

#[test]
fn math_svg_gives_inline_svg_in_native_mode_and_is_unknown_in_compat_mode() {
    let golden = golden();
    let cases: Vec<&Value> = golden["cases"].as_array().expect("cases").iter().collect();
    let args: Vec<String> = ["-t", "html", "--math-svg"].map(str::to_owned).to_vec();
    let results = parallel(cases.clone(), |case| {
        let mut args = args.clone();
        args.extend([
            "-f".to_owned(),
            case["from"].as_str().expect("from").to_owned(),
        ]);
        let input = case["input"].as_str().expect("input").as_bytes();
        let start = Instant::now();
        let result = weavon(&args, input, false);
        (result, start.elapsed())
    });
    let mut failures = Vec::new();
    for (case, ((code, stdout, stderr), elapsed)) in cases.iter().zip(results) {
        let name = case["name"].as_str().expect("name");
        let html = String::from_utf8_lossy(&stdout);
        if code != 0 || stderr.contains("panicked") {
            failures.push(format!("{name}: exit code {code}: {stderr}"));
            continue;
        }
        if elapsed > Duration::from_secs(30) {
            failures.push(format!("{name}: {elapsed:?}"));
        }
        // Each formula that the native AST shows becomes one SVG element or,
        // when the TeX has an error, the TeX in a fallback element.
        let native = case["expected"]["native"]["stdout"]
            .as_str()
            .expect("native");
        let formulas =
            native.matches("Math InlineMath").count() + native.matches("Math DisplayMath").count();
        let svgs = html.matches("<svg ").count();
        let fallbacks = html.matches("class=\"math ").count();
        if svgs + fallbacks < formulas {
            failures.push(format!(
                "{name}: {formulas} formulas, {svgs} SVG, {fallbacks} other"
            ));
        }
        for svg in html.split("<svg ").skip(1) {
            let Some(end) = svg.find("</svg>") else {
                failures.push(format!("{name}: an SVG element has no end"));
                break;
            };
            let svg = &svg[..end];
            if !svg.contains("viewBox=\"0 0 ")
                || !svg.contains("xmlns=\"http://www.w3.org/2000/svg\"")
            {
                failures.push(format!(
                    "{name}: an SVG element has no view box or namespace"
                ));
            }
            let drawn = ["<path", "<text", "<use", "<rect", "<line"]
                .iter()
                .any(|element| svg.contains(element));
            if !drawn && !only_labels(svg) {
                failures.push(format!("{name}: an SVG element is empty"));
            }
        }
    }
    let (code, _, stderr) = weavon(&args, b"$x^2$\n", true);
    if code == 0 || !stderr.contains("Unknown option --math-svg.") {
        failures.push(format!("compat mode accepts --math-svg: {code} {stderr}"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn each_math_case_gives_a_pdf_with_the_embedded_engine() {
    let golden = golden();
    let cases: Vec<&Value> = golden["cases"].as_array().expect("cases").iter().collect();
    let results = parallel(cases.clone(), |case| {
        let args: Vec<String> = [
            "-f",
            case["from"].as_str().expect("from"),
            "-t",
            "pdf",
            "--pdf-engine=embedded",
            "--allow-missing-glyphs",
            "-o",
            "-",
        ]
        .map(str::to_owned)
        .to_vec();
        let input = case["input"].as_str().expect("input").as_bytes();
        weavon(&args, input, false)
    });
    let mut failures = Vec::new();
    for (case, (code, stdout, stderr)) in cases.iter().zip(results) {
        let name = case["name"].as_str().expect("name");
        if code != 0 || !stdout.starts_with(b"%PDF-") || stderr.contains("panicked") {
            failures.push(format!(
                "{name}: exit code {code}, {} bytes: {stderr}",
                stdout.len()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_embedded_engine_refuses_missing_math_glyphs_by_default() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
    command
        .args(["-t", "pdf", "--pdf-engine=embedded", "-o", "-"])
        .env("WEAVON_COMPAT", "native")
        .env("WEAVON_NO_SYSTEM_FONTS", "1");
    let (code, stdout, stderr) = run_with_input(&mut command, br"$\iint_D f$");
    assert_eq!(code, 66, "{stderr}");
    assert!(stderr.contains("W_PDF_GLYPH_MISSING"), "{stderr}");
    assert!(stdout.is_empty());
}
