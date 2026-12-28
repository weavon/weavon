//! Replays `tests/oracle_cases.jsonl` (`tools/oracle_cases.py`): Markdown
//! inputs with the standard output, the standard error output and the exit
//! code of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use serde_json::Value;
use weavon_core::{Context, FormatSpec, LogMessage, Reader, ReaderOptions, Sources};

fn run(from: &str, input: &str) -> (String, String, i64) {
    let spec = FormatSpec::parse(from);
    let mut options = ReaderOptions::default();
    options.extensions = spec.extensions().unwrap();
    options.columns = 72;
    let mut context = Context::pure();
    let Some(Reader::Text(reader)) = weavon_markdown::reader(&spec.name) else {
        panic!("{from} has no text reader");
    };
    let result = reader.read(&Sources::from_text(input), &options, &mut context);
    let mut stderr: String = context
        .log()
        .iter()
        .filter(|message| message.level() <= context.state.verbosity)
        .map(LogMessage::render)
        .collect();
    match result {
        Ok(doc) => (format!("{}\n", weavon_ast::json::to_json(&doc)), stderr, 0),
        Err(error) => {
            stderr.push_str(&format!("{error}\n"));
            (String::new(), stderr, i64::from(error.exit_code()))
        }
    }
}

#[test]
fn the_cases_give_the_result_of_pandoc() {
    let mut failures = Vec::new();
    for line in include_str!("oracle_cases.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let text = |key: &str| case[key].as_str().unwrap();
        let (stdout, stderr, exit) = run(text("from"), text("input"));
        if (stdout.as_str(), stderr.as_str(), exit)
            != (
                text("stdout"),
                text("stderr"),
                case["exit"].as_i64().unwrap(),
            )
        {
            failures.push(format!(
                "{} {} {:?}\n  Pandoc {} {}{}\n  Weavon {exit} {stderr}{stdout}",
                text("issue"),
                text("from"),
                text("input"),
                case["exit"],
                text("stderr"),
                text("stdout"),
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences\n{}",
        failures.len(),
        failures.join("\n")
    );
}
