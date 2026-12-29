//! Compares the program with the frozen contract in `contract_v04/contract.txt`.
//!
//! Each line of the contract is one promise to a script: a command, an option,
//! an exit code, the type of a JSON field, an MCP parameter or the reading of
//! a locator. A line that the program no longer gives fails the test. A new
//! line passes, because an addition does not break a script.
//! Run with `WEAVON_UPDATE_SNAPSHOTS=1` to freeze the additions, or to record
//! an intended break.

#![cfg(all(
    feature = "server",
    feature = "lua",
    feature = "index",
    feature = "office-edit",
    feature = "pdf-edit"
))]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

const CONTRACT: &str = include_str!("contract_v04/contract.txt");
const NOTES: &str = "\
---
title: Report
---

# 1 Intro

Mail ann@example.org about the [budget](https://example.org) [@doe].

### 1.1 Skip

![Plan](plan.png)

```rust
fn main() {}
```

| Port | Service |
|---|---|
| 8080 | preview |
";

fn broken(frozen: &str, live: &str) -> Option<String> {
    let old: BTreeSet<&str> = frozen.lines().collect();
    let new: BTreeSet<&str> = live.lines().collect();
    if old.is_subset(&new) {
        return None;
    }
    let mut diff = String::new();
    for line in old.symmetric_difference(&new) {
        let sign = if old.contains(line) { '-' } else { '+' };
        let _ = writeln!(diff, "{sign} {line}");
    }
    Some(diff)
}

struct Work(PathBuf);

impl Work {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("weavon-contract-{}", std::process::id()));
        std::fs::create_dir(&path)?;
        let work = Self(path);
        std::fs::create_dir(work.0.join(".git"))?;
        std::fs::create_dir(work.0.join("docs"))?;
        for (name, text) in [
            ("notes.md", NOTES),
            ("docs/notes.md", NOTES),
            ("letter.md", "Dear {{name}}\n"),
            ("rows.csv", "name\nAnn\n"),
            ("broken.json", "broken"),
            ("broken.ipynb", "{broken"),
        ] {
            std::fs::write(work.0.join(name), text)?;
        }
        let addresses = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../weavon-c/tests/parity/addresses"
        );
        for name in ["contract.md", "report.pdf", "deck.pptx", "book.xlsx"] {
            std::fs::copy(PathBuf::from(addresses).join(name), work.0.join(name))?;
        }
        Ok(work)
    }

    /// The empty `PATH` and the new home folder keep the programs and the
    /// settings of the machine out of the output of `doctor`.
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
        command
            .current_dir(&self.0)
            .env("PATH", "")
            .env("HOME", &self.0)
            .env("XDG_DATA_HOME", &self.0)
            .env_remove("WEAVON_COMPAT");
        command
    }

    fn run(&self, args: &str) -> Result<Output> {
        Ok(self.command().args(args.split(' ')).output()?)
    }

    fn json(&self, args: &str) -> Result<Value> {
        let out = self.run(args)?;
        Ok(serde_json::from_slice(&out.stdout).map_err(|e| format!("{args}: {e}: {out:?}"))?)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Shape = BTreeMap<String, BTreeSet<&'static str>>;

/// The walk stops at an object with a string `t`. That is an element of the
/// Pandoc syntax tree, which has its own version.
fn shape(path: &str, value: &Value, out: &mut Shape) {
    let kind = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(items) => {
            for item in items {
                shape(&format!("{path}[]"), item, out);
            }
            "array"
        }
        Value::Object(fields) if fields.get("t").is_some_and(Value::is_string) => "pandoc",
        Value::Object(fields) => {
            for (key, field) in fields {
                shape(&format!("{path}.{key}"), field, out);
            }
            "object"
        }
    };
    out.entry(path.to_owned()).or_default().insert(kind);
}

fn shape_lines(name: &str, values: &[Value], lines: &mut Vec<String>) {
    let mut paths = Shape::new();
    for value in values {
        shape(name, value, &mut paths);
    }
    lines.extend(paths.iter().map(|(path, kinds)| {
        let mut kinds: Vec<_> = kinds.iter().copied().collect();
        if kinds.len() > 1 {
            kinds.retain(|kind| *kind != "null");
        }
        format!("{path} = {}", kinds.join("|"))
    }));
    let constants = values.first().and_then(Value::as_object);
    for (key, value) in constants.into_iter().flatten() {
        if matches!(key.as_str(), "schema" | "coord_origin") {
            lines.push(format!("{name}: {key} = {value}"));
        }
    }
}

/// The options that `usage` names, each with `flag`, `value` or
/// `optional value`. A definition line is `-o, --output OUT`,
/// `--toc[=true|false]` or the two columns `-o FILE    --output=FILE`. An
/// option with no definition line gets its value from the synopsis, for example
/// `[--track-changes --author NAME]`.
fn values_of_options(usage: &str) -> BTreeMap<&str, &'static str> {
    let mut options = BTreeMap::new();
    for line in usage.lines() {
        let columns = line.split("  ").map(str::trim).filter(|c| !c.is_empty());
        let specs: Vec<(&str, &str)> = columns
            .take_while(|column| column.starts_with('-'))
            .flat_map(|column| column.split(", "))
            .map(|spec| spec.split_at(spec.find([' ', '=', '[']).unwrap_or(spec.len())))
            .collect();
        let value = if specs.iter().any(|(_, value)| value.starts_with('[')) {
            "optional value"
        } else if specs.iter().any(|(_, value)| !value.is_empty()) {
            "value"
        } else {
            "flag"
        };
        for (option, _) in specs {
            options.entry(option).or_insert(value);
        }
    }
    let words: Vec<&str> = usage.split_whitespace().collect();
    for pair in words.windows(2) {
        let option = pair[0].trim_start_matches(['[', '(']);
        let name = option.trim_end_matches([']', ')', '.', ',']);
        if name.starts_with("--") {
            let alone = name != option || pair[1].starts_with(['-', '[', '(', '|']);
            let value = if alone { "flag" } else { "value" };
            options.entry(name).or_insert(value);
        }
    }
    options
}

fn command_line(work: &Work, lines: &mut Vec<String>) -> Result {
    let help = work.json("--help --json")?;
    let all = String::from_utf8(work.run("--help-all")?.stdout)?;
    for command in help["commands"].as_array().ok_or("commands")? {
        let name = command["name"].as_str().ok_or("name")?;
        let usage = command["usage"].as_str().ok_or("usage")?;
        lines.push(format!("cli.{name} = command"));
        let mut known = values_of_options(usage);
        for (option, value) in values_of_options(&all) {
            if matches!(name, "convert" | "build" | "watch")
                || matches!(option, "--compat" | "--error-format" | "--json")
            {
                known.entry(option).or_insert(value);
            }
        }
        for option in command["options"].as_array().ok_or("options")? {
            let option = option.as_str().ok_or("option")?;
            let value = known
                .get(option)
                .ok_or_else(|| format!("the help of {name} does not define {option}"))?;
            lines.push(format!("cli.{name}.{option} = {value}"));
        }
        let mut family = "";
        for line in usage.lines() {
            let operation = match name {
                "pdf" => line.split("weavon pdf ").nth(1),
                "edit" => {
                    family = line.strip_suffix("operations:").unwrap_or(family);
                    line.strip_prefix("  ").filter(|_| !family.is_empty())
                }
                _ => None,
            };
            let word = operation.and_then(|text| text.split(' ').next());
            if let Some(word) = word.filter(|w| w.starts_with(|c: char| c.is_ascii_lowercase())) {
                lines.push(format!("cli.{name}: {family}{word} = operation"));
            }
        }
    }
    for alias in ["preflight", "scan"] {
        let target = &work.json(&format!("help {alias} --json"))?["commands"][0]["name"];
        lines.push(format!("cli.{alias} = alias of {target}"));
    }
    for (option, kind) in [
        ("--list-input-formats", "input format"),
        ("--list-output-formats", "output format"),
    ] {
        let names = String::from_utf8(work.run(option)?.stdout)?;
        lines.extend(names.lines().map(|name| format!("format.{name} = {kind}")));
    }
    let codes = help["exit_codes"].as_object().ok_or("exit_codes")?;
    for (name, code) in codes {
        for (kind, status) in code.as_object().into_iter().flatten() {
            lines.push(format!("exit.{name}.{kind} = {status}"));
        }
        if code.is_i64() {
            lines.push(format!("exit.{name} = {code}"));
        }
    }
    shape_lines("json.help.commands", &[help["commands"].clone()], lines);
    Ok(())
}

fn failures(work: &Work, lines: &mut Vec<String>) -> Result {
    let mut records = Vec::new();
    for args in [
        "--unknown",
        "help no-such-command",
        "convert --unknown",
        "missing.md",
        "inspect missing.md",
        "notes.md -o .",
        "notes.md -t htlm",
        "notes.md -f htlm",
        "notes.md -f markdown+no_such_extension",
        "notes.md -f +x",
        "broken.json -f json -t plain",
        "broken.ipynb -t plain",
        "notes.md -s --template missing.html -t html",
        "notes.md -F no-such-filter -t html",
        "notes.md --citeproc --bibliography missing.bib -t html",
        "inspect notes.md#b99",
        "lint notes.md",
        "build broken.json -f json --output-dir failed",
        "diff notes.md missing.md",
        "grep no-such-word docs",
        "pdf rotate report.pdf 45",
        "edit replace-text notes.md --find a --replace b",
    ] {
        let out = work.run(&format!("{args} --error-format=json"))?;
        let status = out.status.code().ok_or("signal")?;
        let record = serde_json::Deserializer::from_slice(&out.stderr)
            .into_iter::<Value>()
            .next()
            .transpose()
            .map_err(|e| format!("{args}: {e}: {out:?}"))?;
        let code = record.as_ref().map_or("no error record", |r| {
            r["code"].as_str().unwrap_or("no error code")
        });
        lines.push(format!("failure.{args} = {status} {code}"));
        records.extend(record);
    }
    shape_lines("json.error", &records, lines);
    for args in [
        "--unknown",
        "notes.md -t htlm",
        "notes.md -f htlm",
        "broken.json -f json",
        "missing.md",
    ] {
        let out = work.run(&format!("--compat=pandoc {args}"))?;
        let status = out.status.code().ok_or("signal")?;
        lines.push(format!("failure.--compat=pandoc {args} = {status}"));
    }
    Ok(())
}

fn json_outputs(work: &Work, lines: &mut Vec<String>) -> Result {
    for (name, args) in [
        ("inspect", "inspect notes.md --json"),
        ("inspect-pdf", "inspect report.pdf --json"),
        ("citations", "inspect docs --citations"),
        ("extract", "extract notes.md --format json"),
        ("extract-stream", "extract report.pdf --stream"),
        ("chunk", "chunk notes.md"),
        ("lint", "lint notes.md --json"),
        (
            "check",
            "check notes.md --to html --json --checks lint,audit",
        ),
        ("preflight", "check --preflight report.pdf --json"),
        ("audit", "audit notes.md --to html --json"),
        ("redact", "redact notes.md --report json --dry-run"),
        ("doctor", "doctor --json"),
        ("pdf-info", "pdf info report.pdf --json"),
        ("pdf-forms", "pdf forms report.pdf --format json"),
        (
            "merge",
            "merge letter.md --data rows.csv --output-dir letters --json",
        ),
        ("build", "build docs --output-dir site --json"),
        ("index", "index docs --json"),
        ("grep", "grep budget docs --json"),
        ("read", "read notes.md --json --max-tokens 20"),
    ] {
        let out = work.run(args)?;
        let values: Vec<Value> = serde_json::Deserializer::from_slice(&out.stdout)
            .into_iter()
            .collect::<serde_json::Result<_>>()
            .map_err(|e| format!("{args}: {e}: {out:?}"))?;
        let status = out.status.code().ok_or("signal")?;
        lines.push(format!("json.{name}: exit = {status}"));
        shape_lines(&format!("json.{name}"), &values, lines);
    }
    Ok(())
}

fn locators(work: &Work, lines: &mut Vec<String>) -> Result {
    for locator in [
        "contract.md#b1",
        "contract.md#b01",
        "contract.md#b0",
        "contract.md#B1",
        "contract.md#b999",
        "contract.md#p1",
        "contract.md#h4.2",
        "contract.md#h4.10",
        "contract.md#h4.1",
        "contract.md#h4.",
        "contract.md#h0",
        "contract.md#hA.1",
        "contract.md#",
        "contract.md#b1#b2",
        "contract.md#Sheet1/A1:B2",
        "report.pdf#p1",
        "report.pdf#p1/b1",
        "report.pdf#page=1",
        "report.pdf#page=1&zoom=50",
        "report.pdf#page=1/b1",
        "report.pdf#p0",
        "report.pdf#p01",
        "report.pdf#P1",
        "report.pdf#b1",
        "deck.pptx#p1",
        "deck.pptx#p1/b1",
        "deck.pptx#b1",
        "book.xlsx#Summary/A1:B2",
        "book.xlsx#Summary/B2:B2",
        "book.xlsx#Summary/B2",
        "book.xlsx#Summary/B2:A1",
        "book.xlsx#Summary/a1:b2",
        "book.xlsx#Summary/$A$1:$B$2",
        "book.xlsx#Summary/A:C",
        "book.xlsx#Summary/A0:B2",
        "book.xlsx#Summary/A1:XFE2",
        "book.xlsx#Summary!A1:B2",
        "book.xlsx#/A1:B2",
        "book.xlsx#Q1%23A%25C/A1:B2",
        "book.xlsx#Q1#A%C/A1:B2",
        "book.xlsx#b1",
    ] {
        let out = work.run(&format!("read {locator} --json"))?;
        let status = out.status.code().ok_or("signal")?;
        let reading = if status == 0 { "accepted" } else { "refused" };
        lines.push(format!("locator.{locator} = {reading} {status}"));
    }
    Ok(())
}

fn mcp(work: &Work, lines: &mut Vec<String>) -> Result {
    let calls = [
        ("find", json!({"query": "budget", "path": "docs"})),
        ("inspect", json!({"path": "notes.md"})),
        ("read", json!({"address": "notes.md#b2"})),
        (
            "edit",
            json!({"path": "notes.md", "old": "budget", "new": "plan", "dry_run": true}),
        ),
        ("check", json!({"path": "notes.md"})),
        ("convert", json!({"input": "a", "to": "html"})),
        ("convert-error", json!({"input": "a", "to": "htlm"})),
    ];
    let mut requests = vec![
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "contract", "version": "1"}
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    ];
    for (id, (name, arguments)) in (2..).zip(&calls) {
        let tool = name.trim_end_matches("-error");
        requests.push(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}}));
    }
    let mut server = work
        .command()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = server.stdin.take().ok_or("stdin")?;
    for request in &requests {
        writeln!(stdin, "{request}")?;
    }
    drop(stdin);
    let out = server.wait_with_output()?;
    let mut replies = BTreeMap::new();
    for reply in serde_json::Deserializer::from_slice(&out.stdout).into_iter::<Value>() {
        let reply = reply?;
        replies.insert(reply["id"].as_u64().ok_or("id")?, reply["result"].clone());
    }
    for tool in replies[&1]["tools"].as_array().ok_or("tools")? {
        let name = tool["name"].as_str().ok_or("name")?;
        let input = &tool["inputSchema"];
        lines.push(format!("mcp.{name} = tool"));
        lines.push(format!("mcp.{name}: required = {}", input["required"]));
        for (key, hint) in tool["annotations"].as_object().ok_or("annotations")? {
            lines.push(format!("mcp.{name}: {key} = {hint}"));
        }
        for (field, schema) in input["properties"].as_object().ok_or("properties")? {
            for (key, value) in schema.as_object().ok_or("schema")? {
                match value.as_array() {
                    Some(choices) => lines.extend(
                        choices
                            .iter()
                            .map(|choice| format!("mcp.{name}.{field}: {key} = {choice}")),
                    ),
                    None => lines.push(format!("mcp.{name}.{field}: {key} = {value}")),
                }
            }
        }
    }
    for (id, (name, _)) in (2..).zip(&calls) {
        let result = replies.get(&id).ok_or("a call has no reply")?;
        shape_lines(
            &format!("json.mcp-{name}"),
            &[result["structuredContent"].clone()],
            lines,
        );
        lines.push(format!("json.mcp-{name}: isError = {}", result["isError"]));
    }
    Ok(())
}

fn live_contract() -> Result<String> {
    let work = Work::new()?;
    let mut lines = Vec::new();
    command_line(&work, &mut lines)?;
    failures(&work, &mut lines)?;
    json_outputs(&work, &mut lines)?;
    locators(&work, &mut lines)?;
    mcp(&work, &mut lines)?;
    lines.sort();
    lines.dedup();
    Ok(lines.join("\n") + "\n")
}

#[test]
fn the_program_keeps_each_line_of_the_contract() -> Result {
    let live = live_contract()?;
    if std::env::var_os("WEAVON_UPDATE_SNAPSHOTS").is_some() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/contract_v04/contract.txt"
        );
        std::fs::write(path, live)?;
        return Ok(());
    }
    let discovery = |rows: &str| {
        rows.lines()
            .filter(|line| line.starts_with("mcp."))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        discovery(CONTRACT),
        discovery(&live),
        "MCP discovery changed"
    );
    if let Some(diff) = broken(CONTRACT, &live) {
        return Err(format!("the program breaks the frozen contract:\n{diff}").into());
    }
    Ok(())
}

#[test]
fn a_planted_break_gives_the_exact_diff() {
    for (old, new) in [
        ("cli.diff.--output = value", "cli.diff.--out = value"),
        ("cli.diff.--stats = flag", "cli.diff.--stats = value"),
        ("exit.usage = 6", "exit.usage = 2"),
        ("json.error.code = string", "json.error.code = number"),
        (
            "mcp.find: required = [\"query\",\"path\"]",
            "mcp.find: required = [\"query\",\"path\",\"limit\"]",
        ),
        (
            "locator.report.pdf#p1/b1 = accepted 0",
            "locator.report.pdf#p1/b1 = refused 6",
        ),
    ] {
        assert!(CONTRACT.lines().any(|line| line == old), "{old}");
        let live = CONTRACT.replace(&format!("{old}\n"), &format!("{new}\n"));
        let diff = broken(CONTRACT, &live).unwrap_or_default();
        let lines: BTreeSet<_> = diff.lines().map(str::to_owned).collect();
        let expected = BTreeSet::from([format!("- {old}"), format!("+ {new}")]);
        assert_eq!(lines, expected);
    }
    let removed = CONTRACT.replace("mcp.edit = tool\n", "");
    assert_eq!(
        broken(CONTRACT, &removed).as_deref(),
        Some("- mcp.edit = tool\n")
    );
}

#[test]
fn an_addition_keeps_the_contract() {
    let live = format!("{CONTRACT}cli.diff.--new-option = flag\n");
    assert_eq!(broken(CONTRACT, &live), None);
}
