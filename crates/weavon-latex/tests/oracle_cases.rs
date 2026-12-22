//! Compares the LaTeX and Beamer writers with exact
//! <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> output.
//!
//! Each line of `oracle_cases.jsonl` is one case. `row` names the entry of
//! `docs/ISSUES.md` that the case is about.

use std::error::Error;

use serde_json::{Value, json};
use weavon_ast::json as ast_json;
use weavon_core::{CiteMethod, Context, FormatSpec, WriterOptions};

fn text<'a>(case: &'a Value, key: &str) -> Result<&'a str, Box<dyn Error>> {
    (case[key].as_str()).ok_or_else(|| format!("no {key} in {case}").into())
}

#[test]
fn writers_match_the_oracle_cases() -> Result<(), Box<dyn Error>> {
    let mut failures = Vec::new();
    for line in include_str!("oracle_cases.jsonl").lines() {
        let case: Value = serde_json::from_str(line)?;
        let format = text(&case, "format")?;
        let doc = json!({
            "pandoc-api-version": [1, 23, 1],
            "meta": case["meta"].as_object().cloned().unwrap_or_default(),
            "blocks": case["blocks"],
        });
        let doc = ast_json::from_json(&doc.to_string())?;
        let mut options = WriterOptions::default();
        options.extensions = FormatSpec::parse(format).extensions()?;
        options.cite_method = match case["cite"].as_str() {
            Some("--natbib") => CiteMethod::Natbib,
            Some("--biblatex") => CiteMethod::Biblatex,
            _ => CiteMethod::Citeproc,
        };
        let mut context = Context::pure();
        let actual = match format {
            "beamer" => weavon_latex::write_beamer(&doc, &options, &mut context)?,
            _ => weavon_latex::write_latex(&doc, &options, &mut context)?,
        };
        if actual.trim_end_matches('\n') != text(&case, "output")?.trim_end_matches('\n') {
            failures.push(format!("{line}\n--- {actual:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
