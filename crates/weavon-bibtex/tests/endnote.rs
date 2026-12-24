//! Test the identifier of an EndNote XML reference.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use weavon_ast::MetaValue;
use weavon_core::{Context, Reader, ReaderOptions, Sources};

fn identifier(record: &str) -> String {
    let text = format!(
        "<xml><records><record>{record}<ref-type name=\"Book\">6</ref-type></record></records></xml>\n"
    );
    let Some(Reader::Text(reader)) = weavon_bibtex::reader("endnotexml") else {
        panic!("Expected a text reader.");
    };
    let sources = Sources::from_text(&text);
    let doc = reader
        .read(&sources, &ReaderOptions::default(), &mut Context::pure())
        .unwrap();
    let Some(MetaValue::MetaList(references)) = doc.meta.get("references") else {
        panic!("Expected references.");
    };
    let Some(MetaValue::MetaMap(reference)) = references.first() else {
        panic!("Expected a reference.");
    };
    let Some(MetaValue::MetaString(id)) = reference.get("id") else {
        panic!("Expected an identifier.");
    };
    id.to_string()
}

// Each value is the identifier that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> gives.
#[test]
fn the_key_of_the_library_comes_before_the_record_number() {
    let key = r#"<foreign-keys><key app="EN"> 7 </key><key app="X">8</key></foreign-keys>"#;
    let number = "<rec-number>5</rec-number>";
    assert_eq!(identifier(&format!("{key}{number}")), "7");
    assert_eq!(identifier(&format!("{number}{key}")), "7");
    assert_eq!(identifier(key), "7");
    assert_eq!(identifier(number), "5");
    assert_eq!(identifier(&format!("<x>{number}</x>")), "5");
    assert_eq!(identifier("<key>a <b>c</b></key>"), "a");
    assert_eq!(identifier(&format!("<key> </key>{number}")), "");
}
