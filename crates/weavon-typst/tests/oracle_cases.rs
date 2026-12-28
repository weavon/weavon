//! Compares the Typst reader with exact
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> results.
//!
//! Each line of `oracle_cases.jsonl` is one case. A case with `math` holds an
//! equation and its TeX. A case with `repr` holds an expression and the text
//! that `repr` gives. A case with `input` holds a document and its blocks.

use std::error::Error;

use serde_json::{Value, json};
use weavon_ast::{Block, Inline, Pandoc, json as ast_json};
use weavon_core::{Context, PureHost, Reader, ReaderOptions, Sources};

/// The files that the cases of the group `imports` read.
const FILES: [(&str, &str); 2] = [
    (
        "m.typ",
        "#let foo = 3\n#let ff(x) = [<#x>]\nText in mod\n#let _priv = 4\n#set text(size: 3pt)\n",
    ),
    (
        "n.typ",
        "#import \"m.typ\": foo\n#let bar = foo + 1\n#let two(x) = foo * x\n",
    ),
];

fn read(input: &str) -> Result<Pandoc, Box<dyn Error>> {
    let Some(Reader::Text(reader)) = weavon_typst::reader("typst") else {
        return Err("no typst reader".into());
    };
    let mut context = Context::new(Box::new(PureHost {
        files: FILES
            .iter()
            .map(|(name, text)| ((*name).into(), text.as_bytes().to_vec()))
            .collect(),
        ..PureHost::default()
    }));
    Ok(reader.read(
        &Sources::from_text(input),
        &ReaderOptions::default(),
        &mut context,
    )?)
}

/// Returns the result that differs from the case, or `None`.
fn difference(case: &Value) -> Result<Option<String>, Box<dyn Error>> {
    let text = |key: &str| case[key].as_str();
    if let (Some(math), Some(tex)) = (text("math"), text("tex")) {
        let doc = read(&format!("${math}$"))?;
        let same = matches!(doc.blocks.as_slice(), [Block::Para(inlines)]
            if matches!(inlines.as_slice(), [Inline::Math(_, actual)] if **actual == *tex));
        return Ok((!same).then(|| format!("{:?}", doc.blocks)));
    }
    if let (Some(repr), Some(shown)) = (text("repr"), text("text")) {
        let doc = read(&format!("#raw(repr({repr}))"))?;
        let same = matches!(doc.blocks.as_slice(), [Block::Para(inlines)]
            if matches!(inlines.as_slice(), [Inline::Code(code)] if *code.1 == *shown));
        return Ok((!same).then(|| format!("{:?}", doc.blocks)));
    }
    let doc = json!({
        "pandoc-api-version": [1, 23, 1],
        "meta": {},
        "blocks": case["blocks"],
    });
    let expected = ast_json::from_json(&doc.to_string())?;
    let actual = read(text("input").ok_or("no input")?)?;
    Ok((actual.blocks != expected.blocks).then(|| format!("{:?}", actual.blocks)))
}

#[test]
fn typst_reader_matches_the_oracle_cases() -> Result<(), Box<dyn Error>> {
    let mut failures = Vec::new();
    for line in include_str!("oracle_cases.jsonl").lines() {
        match difference(&serde_json::from_str(line)?) {
            Ok(None) => {}
            Ok(Some(actual)) => failures.push(format!("{line}\n--- {actual}")),
            Err(error) => failures.push(format!("{line}\n--- {error}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
