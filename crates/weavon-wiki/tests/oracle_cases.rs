//! Compares the wiki writers and the TikiWiki reader with exact
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> output.
//!
//! Each line of `oracle_cases.jsonl` is one case. A case with `output` holds
//! the result of `pandoc.write` in Lua. A case with `input` holds the blocks
//! that the reader makes.

use std::error::Error;

use serde_json::{Value, json};
use weavon_ast::json as ast_json;
use weavon_core::{
    Context, Reader, ReaderOptions, Sources, Writer, WriterOptions, default_extensions,
};

fn text<'a>(case: &'a Value, key: &str) -> Result<&'a str, Box<dyn Error>> {
    (case[key].as_str()).ok_or_else(|| format!("no {key} in {case}").into())
}

#[test]
fn wiki_formats_match_the_oracle_cases() -> Result<(), Box<dyn Error>> {
    let mut failures = Vec::new();
    for line in include_str!("oracle_cases.jsonl").lines() {
        let case: Value = serde_json::from_str(line)?;
        let format = text(&case, "format")?;
        let doc = json!({
            "pandoc-api-version": [1, 23, 1],
            "meta": {},
            "blocks": case["blocks"],
        });
        let doc = ast_json::from_json(&doc.to_string())?;
        let mut context = Context::pure();
        if let Some(input) = case["input"].as_str() {
            let Some(Reader::Text(reader)) = weavon_wiki::reader(format) else {
                return Err(format!("no {format} reader").into());
            };
            let sources = Sources::from_text(input);
            let mut options = ReaderOptions::default();
            options.extensions = default_extensions(format);
            let actual = reader.read(&sources, &options, &mut context)?;
            if actual.blocks != doc.blocks {
                failures.push(format!("{line}\n--- {:?}", actual.blocks));
            }
        } else {
            let Some(Writer::Text(writer)) = weavon_wiki::writer(format) else {
                return Err(format!("no {format} writer").into());
            };
            let actual = writer.write(&doc, &WriterOptions::default(), &mut context)?;
            if actual != text(&case, "output")? {
                failures.push(format!("{line}\n--- {actual:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
