//! Runs the reader on the Markdown conformance cases and compares the tree,
//! the messages and the error text with the stored oracle results.
//!
//! `passing_cases.txt` lists each case that must pass. Set the environment
//! variable `WEAVON_UPDATE_PASSING=1` to write the list again from the
//! current results.

use std::path::{Path, PathBuf};

use weavon_core::{
    Context, Extension, FormatSpec, Reader, ReaderOptions, Sources, default_extensions,
};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn conformance_dir() -> PathBuf {
    crate_dir().join("../../conformance")
}

fn options_for(spec: &FormatSpec) -> ReaderOptions {
    let mut extensions = default_extensions(&spec.name);
    for (enable, name) in &spec.changes {
        if let Some(extension) = Extension::from_name(name) {
            if *enable {
                extensions.enable(extension);
            } else {
                extensions.disable(extension);
            }
        }
    }
    let mut options = ReaderOptions::default();
    options.extensions = extensions;
    options.columns = 72;
    options
}

/// Runs one case as the program does and returns its standard output,
/// standard error and exit code.
fn run_case(from: &str, input: &str) -> (String, String, i64) {
    let spec = FormatSpec::parse(from);
    let Some(Reader::Text(reader)) = crate::reader(&spec.name) else {
        return (String::new(), String::new(), -1);
    };
    let options = options_for(&spec);
    let mut context = Context::pure();
    // The program expands the tabs before the reader reads (no
    // `--preserve-tabs`), and the reader keeps the tabs of code.
    let input = expand_tabs(input);
    let result = reader.read(&Sources::from_text(input), &options, &mut context);
    let mut stderr: String = context.log().iter().map(|m| m.render()).collect();
    match result {
        Ok(doc) => (format!("{}\n", weavon_ast::json::to_json(&doc)), stderr, 0),
        Err(error) => {
            stderr.push_str(&format!("{error}\n"));
            (String::new(), stderr, i64::from(error.exit_code()))
        }
    }
}

/// Returns the identifier and the verdict of each case.
fn results() -> Vec<(String, bool)> {
    let cases_dir = conformance_dir().join("cases/markdown");
    let mut out = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&cases_dir)
        .map(|dir| dir.filter_map(|e| e.ok()).map(|e| e.path()).collect())
        .unwrap_or_default();
    entries.sort();
    for path in entries {
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if name.starts_with("._") || path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        out.extend(file_results(&path, "markdown", name));
    }
    out
}

fn file_results(path: &Path, suite: &str, name: &str) -> Vec<(String, bool)> {
    let cases: toml::Table = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or_default();
    let expected: serde_json::Value =
        std::fs::read_to_string(conformance_dir().join(format!("expected/{suite}/{name}.json")))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
    let default_from = cases
        .get("from")
        .and_then(|v| v.as_str())
        .unwrap_or("markdown");
    let list = cases
        .get("case")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for case in list {
        let id = case.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let input = case.get("input").and_then(|v| v.as_str()).unwrap_or("");
        let from = case
            .get("from")
            .and_then(|v| v.as_str())
            .unwrap_or(default_from);
        let unit = &expected["units"][format!("{id}#read")];
        let (stdout, stderr, exit) = run_case(from, input);
        let ok = unit["stdout"].as_str() == Some(stdout.as_str())
            && unit["stderr"].as_str() == Some(stderr.as_str())
            && unit["exit"].as_i64() == Some(exit);
        out.push((format!("{name}/{id}"), ok));
    }
    out
}

#[test]
fn listed_cases_match_the_oracle() {
    let list_path = crate_dir().join("src/passing_cases.txt");
    let results = results();
    if std::env::var_os("WEAVON_UPDATE_PASSING").is_some() {
        let passing: Vec<&str> = results
            .iter()
            .filter(|(_, ok)| *ok)
            .map(|(id, _)| id.as_str())
            .collect();
        let _ = std::fs::write(&list_path, passing.join("\n") + "\n");
        return;
    }
    let listed = std::fs::read_to_string(&list_path).unwrap_or_default();
    let mut missing = Vec::new();
    let mut failing = Vec::new();
    for id in listed.lines().filter(|l| !l.is_empty()) {
        match results.iter().find(|(r, _)| r == id) {
            Some((_, true)) => {}
            Some((_, false)) => failing.push(id.to_string()),
            None => missing.push(id.to_string()),
        }
    }
    assert!(
        failing.is_empty() && missing.is_empty() && !listed.is_empty(),
        "failing: {failing:?}; missing: {missing:?}"
    );
}

/// Expands the tabs of `text` with a tab stop of 4, as the program does
/// before it reads.
fn expand_tabs(text: &str) -> String {
    let mut out = String::new();
    let mut column = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let n = 4 - column % 4;
                out.extend(std::iter::repeat_n(' ', n));
                column += n;
            }
            '\n' => {
                out.push(c);
                column = 0;
            }
            _ => {
                out.push(c);
                column += 1;
            }
        }
    }
    out
}

/// Runs `check` on a thread with a large stack: the replay reads deep YAML
/// in a debug build.
fn on_big_stack(check: impl FnOnce() + Send + 'static) {
    let handle = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(check)
        .unwrap();
    if let Err(panic) = handle.join() {
        std::panic::resume_unwind(panic);
    }
}

/// Replays each metadata block text of `tests/yaml_replay.json` (written by
/// `tools/yaml_replay.py`) through the reader. The accept decision, the
/// error text, the metadata and the number of blocks must be the oracle
/// result. A different error text is a known difference only when
/// `weavon-yaml` alone gives the same text (the rows I-YAML-* of
/// `docs/ISSUES.md`).
#[test]
fn yaml_replay_matches_the_oracle() {
    on_big_stack(|| {
        let text =
            std::fs::read_to_string(crate_dir().join("tests/yaml_replay.json")).unwrap_or_default();
        let cases: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
        let (mut known, mut failures, mut texts) = (0, Vec::new(), Vec::new());
        for case in &cases {
            let yaml = case["yaml"].as_str().unwrap_or("");
            let spec = FormatSpec::parse("markdown");
            let Some(Reader::Text(reader)) = crate::reader(&spec.name) else {
                return;
            };
            let mut context = Context::pure();
            context.limits.max_nesting_depth = 16384;
            let got = reader
                .read(
                    &Sources::from_text(format!("---\n{yaml}---\n")),
                    &options_for(&spec),
                    &mut context,
                )
                .map(|doc| {
                    serde_json::from_str::<serde_json::Value>(&weavon_ast::json::to_json(&doc))
                        .unwrap_or_default()
                })
                .map_err(|e| e.to_string());
            let same = match (&got, case["err"].as_str()) {
                (Err(ours), Some(theirs)) if ours == theirs => true,
                (Err(ours), Some(_)) => {
                    let alone = weavon_yaml::parse(
                        &expand_tabs(&format!("---\n{yaml}")),
                        weavon_yaml::Limits {
                            max_depth: 16384,
                            ..weavon_yaml::Limits::default()
                        },
                    )
                    .err()
                    .map(|e| e.report(weavon_yaml::Entrance::MetadataBlock { name: "", line: 1 }));
                    known += usize::from(alone.as_ref() == Some(ours));
                    alone.as_ref() == Some(ours)
                }
                (Ok(doc), None) => {
                    doc["meta"] == case["meta"]
                        && doc["blocks"].as_array().map(Vec::len)
                            == case["blocks"].as_u64().map(|n| n as usize)
                }
                _ => false,
            };
            if !same {
                failures.push(format!("{yaml:?}\n  oracle {case}\n  weavon {got:?}"));
                texts.push(yaml.to_string());
            }
        }
        // `WEAVON_REPLAY_OUT=FILE` writes the differing texts, so that two
        // versions of the reader can be compared.
        if let Some(path) = std::env::var_os("WEAVON_REPLAY_OUT") {
            let _ = std::fs::write(path, serde_json::Value::from(texts).to_string());
        }
        eprintln!(
            "yaml replay: {} blocks, {} different, {known} known error texts",
            cases.len(),
            failures.len()
        );
        assert!(cases.len() >= 3000, "replay data missing: {}", cases.len());
        assert!(
            failures.is_empty(),
            "{} of {} differ:\n{}",
            failures.len(),
            cases.len(),
            failures
                .iter()
                .take(30)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    });
}

/// Replays the oracle matrices of session 5 (`tests/matrix_replay.json`,
/// written by `tools/matrix_replay.py`). Each case gives the oracle tree,
/// except the cases that the file marks as known differences.
#[test]
fn matrix_replay_matches_the_oracle() {
    on_big_stack(|| {
        let text = std::fs::read_to_string(crate_dir().join("tests/matrix_replay.json"))
            .unwrap_or_default();
        let cases: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
        let mut failures = Vec::new();
        let mut known = 0;
        for case in &cases {
            let from = case["from"].as_str().unwrap_or("markdown");
            let input = case["input"].as_str().unwrap_or("");
            let (out, _, _) = run_case(from, input);
            let got: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
            if got["blocks"] == case["doc"]["blocks"] && got["meta"] == case["doc"]["meta"] {
                continue;
            }
            if case["known"].as_bool() == Some(true) {
                known += 1;
            } else {
                failures.push(format!("{} {from} {input:?}", case["id"]));
            }
        }
        eprintln!(
            "matrix replay: {} cases, {known} known differences",
            cases.len()
        );
        assert!(cases.len() >= 1000, "replay data missing: {}", cases.len());
        assert!(
            failures.is_empty(),
            "{} of {} differ:\n{}",
            failures.len(),
            cases.len(),
            failures
                .iter()
                .take(30)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    });
}

#[test]
fn html_closer_replay_matches_the_oracle() {
    on_big_stack(|| {
        let text = std::fs::read_to_string(crate_dir().join("tests/html_closer_replay.json"))
            .unwrap_or_default();
        let cases: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
        let mut failures = Vec::new();
        let filter = std::env::var("WEAVON_HTML_CLOSER_FILTER").unwrap_or_default();
        for case in &cases {
            if !case["id"].as_str().unwrap_or("").contains(&filter) {
                continue;
            }
            let from = case["from"].as_str().unwrap_or("markdown");
            let input = case["input"].as_str().unwrap_or("");
            let (out, stderr, exit) = run_case(from, input);
            let got: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
            if exit != 0
                || got["blocks"] != case["doc"]["blocks"]
                || got["meta"] != case["doc"]["meta"]
            {
                failures.push(serde_json::json!({
                    "id": case["id"], "from": from, "input": input,
                    "got": got, "want": case["doc"], "stderr": stderr, "exit": exit,
                }));
            }
        }
        if let Some(path) = std::env::var_os("WEAVON_HTML_CLOSER_DIFFERENCES") {
            std::fs::write(path, serde_json::to_string(&failures).unwrap_or_default())
                .unwrap_or_default();
        }
        assert!(cases.len() >= 2000, "missing HTML closer matrix");
        assert!(
            failures.is_empty(),
            "{} of {} HTML closer cases differ:\n{}",
            failures.len(),
            cases.len(),
            failures
                .iter()
                .take(12)
                .map(|case| format!("{} {:?}", case["id"], case["input"]))
                .collect::<Vec<_>>()
                .join("\n")
        );
    });
}

#[test]
fn latex_writer_inline_inputs_match_the_oracle_reader() {
    let path = conformance_dir().join("cases/latex-writer/inlines.toml");
    let results = file_results(&path, "latex-writer", "inlines");
    for id in [
        "inline-16",
        "inline-19",
        "inline-in-heading-16",
        "inline-in-heading-19",
    ] {
        assert!(results.contains(&(format!("inlines/{id}"), true)), "{id}");
    }
}

/// The Markdown inputs of writer suites that the reader of wave 7 reads as
/// the oracle does.
#[test]
fn writer_suite_inputs_of_wave_7_match_the_oracle_reader() {
    const UNITS: &[(&str, &str, &str)] = &[
        ("latex-writer", "blocks", "block-38"),
        ("latex-writer", "blocks", "block-39"),
        ("latex-writer", "tables", "table-4"),
        ("html-writer", "figures", "figure-implicit-alt-differs"),
        ("html-writer", "footnotes", "note-heading-in-note"),
        ("html-writer", "wrapping", "long-quoted"),
    ];
    for (suite, name, id) in UNITS {
        let path = conformance_dir().join(format!("cases/{suite}/{name}.toml"));
        let results = file_results(&path, suite, name);
        assert!(
            results.contains(&(format!("{name}/{id}"), true)),
            "{suite}/{name}/{id}"
        );
    }
}

#[test]
fn bracketed_span_classes_wrap_in_source_order() {
    let (stdout, _, exit) = run_case("markdown", "# H [a]{#i .smallcaps .x .ul .smallcaps k=v}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(
        doc["blocks"][0]["c"][2][2],
        serde_json::json!({
            "t": "Span", "c": [["i", ["x"], [["k", "v"]]], [
                {"t": "SmallCaps", "c": [{"t": "Underline", "c": [
                    {"t": "SmallCaps", "c": [{"t": "Str", "c": "a"}]}
                ]}]}
            ]]
        })
    );
}

#[test]
fn inline_math_skips_unescaped_comments() {
    let (stdout, _, exit) = run_case("markdown", "$a % $comment$\nb$ $a\\%b$ $a%comment \n$");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(
        doc["blocks"][0]["c"],
        serde_json::json!([
            {"t": "Math", "c": [{"t": "InlineMath"}, "a % $comment$\nb"]},
            {"t": "Space"},
            {"t": "Math", "c": [{"t": "InlineMath"}, "a\\%b"]},
            {"t": "Space"},
            {"t": "Math", "c": [{"t": "InlineMath"}, "a%comment\n"]}
        ])
    );
}

#[test]
fn links_handle_vertical_tabs_and_control_bytes() {
    let (stdout, _, exit) = run_case(
        "markdown",
        "[z][x\x0B\x0By]\n\n[x y]: /url\n\n[a](u\x0Bv) [b](u\x01v) [c](u\x7Fv)\n",
    );
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(doc["blocks"][0]["c"][0]["t"], "Link");
    assert_eq!(doc["blocks"][0]["c"][0]["c"][2][0], "/url");
    assert_eq!(doc["blocks"][1]["c"][0]["c"][2][0], "u%20v");
    assert_eq!(doc["blocks"][1]["c"][2]["c"][2][0], "u\u{1}v");
    assert_eq!(doc["blocks"][1]["c"][4]["c"][2][0], "u\u{7f}v");
}

#[test]
fn lone_list_markers_inside_html_tags_stay_plain_text() {
    for marker in ["-", "*", "+", "1.", "1)", "a.", "#", "#."] {
        let input = format!("<table>\n<tr><td>a</td><td>{marker}</td></tr>\n</table>\n");
        let (stdout, _, exit) = run_case("markdown", &input);
        let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(exit, 0);
        assert_eq!(
            doc["blocks"][6],
            serde_json::json!({"t": "Plain", "c": [{"t": "Str", "c": marker}]}),
            "marker {marker:?} in <td>"
        );
    }

    for tag in ["p", "li", "th"] {
        let input = format!("<{tag}>-</{tag}>\n");
        let (stdout, _, exit) = run_case("markdown", &input);
        let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(exit, 0);
        assert_eq!(
            doc["blocks"][1],
            serde_json::json!({"t": "Plain", "c": [{"t": "Str", "c": "-"}]}),
            "tag <{tag}>"
        );
    }

    let (stdout, _, exit) = run_case("markdown", "<div>-</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(
        doc["blocks"][0]["c"][1],
        serde_json::json!([{"t": "Plain", "c": [{"t": "Str", "c": "-"}]}])
    );

    let (stdout, _, exit) = run_case("markdown", "<div>\n-\n</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(
        doc["blocks"][0]["c"][1],
        serde_json::json!([{"t": "BulletList", "c": [[]]}])
    );
}

#[test]
fn same_line_html_closer_keeps_valid_lists_and_line_blocks() {
    let (stdout, _, exit) = run_case("markdown", "<div>- one\n- two</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(
        doc["blocks"][0]["c"][1],
        serde_json::json!([{
            "t": "BulletList",
            "c": [
                [{"t": "Plain", "c": [{"t": "Str", "c": "one"}]}],
                [{"t": "Plain", "c": [{"t": "Str", "c": "two"}]}]
            ]
        }])
    );

    let (stdout, _, exit) = run_case("markdown", "<div>- item</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(doc["blocks"][0]["c"][1][0]["t"], "BulletList");

    let (stdout, _, exit) = run_case("markdown", "<div>1. item</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(doc["blocks"][0]["c"][1][0]["t"], "OrderedList");

    let (stdout, _, exit) = run_case("markdown", "<div>- </div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(doc["blocks"][0]["c"][1][0]["t"], "BulletList");

    let (stdout, _, exit) = run_case("markdown", "<div>| line</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(
        doc["blocks"][0]["c"][1],
        serde_json::json!([{"t": "LineBlock", "c": [[{"t": "Str", "c": "line"}]]}])
    );

    let (stdout, _, exit) = run_case("markdown", "<div>| a\n| b</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(
        doc["blocks"][0]["c"][1],
        serde_json::json!([{
            "t": "LineBlock",
            "c": [[{"t": "Str", "c": "a"}], [{"t": "Str", "c": "b"}]]
        }])
    );

    let (stdout, _, exit) = run_case("markdown", "<div>|</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(
        doc["blocks"][0]["c"][1],
        serde_json::json!([{"t": "Plain", "c": [{"t": "Str", "c": "|"}]}])
    );

    let (stdout, _, exit) = run_case("markdown", "<td>- one\n- two</td>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(doc["blocks"][1]["t"], "BulletList");
    assert_eq!(doc["blocks"][1]["c"].as_array().map(Vec::len), Some(2));

    let (stdout, _, exit) = run_case("markdown", "<div>- a\n- </div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(doc["blocks"][0]["c"][1][0]["t"], "BulletList");
    assert_eq!(
        doc["blocks"][0]["c"][1][0]["c"].as_array().map(Vec::len),
        Some(2)
    );

    let (stdout, _, exit) = run_case("markdown", "<div>a\n===</div>\n");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(exit, 0);
    assert_eq!(doc["blocks"][0]["c"][1][0]["t"], "Plain");
}
