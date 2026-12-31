//! Checks a filing and writes its number graph to standard output.
//!
//! Each argument is a file. A name that ends with `.xml` or `.xsd` is a linkbase
//! or a schema, and each other file is an Inline XBRL document. The findings and
//! the facts with no number go to standard error.

use std::error::Error;
use std::path::Path;

use weavon_ixbrl::{Calculations, Document, Filing, NumberGraph, TruthFinding};

fn main() -> Result<(), Box<dyn Error>> {
    let mut files = Vec::new();
    for path in std::env::args().skip(1) {
        let name = Path::new(&path).file_name().and_then(|name| name.to_str());
        files.push((
            name.ok_or("a file has no name")?.to_owned(),
            std::fs::read(&path)?,
        ));
    }
    let mut pages = Vec::new();
    let mut taxonomy = Vec::new();
    for (name, bytes) in &files {
        let is_taxonomy = name.ends_with(".xml") || name.ends_with(".xsd");
        let list = if is_taxonomy {
            &mut taxonomy
        } else {
            &mut pages
        };
        list.push(Document::new(name, bytes)?);
    }
    let filing = Filing::read(&pages)?;
    let calculations = Calculations::read(&taxonomy)?;
    let graph = NumberGraph::check(&filing, &calculations)?;
    for fact in filing.facts() {
        if let Err(reason) = &fact.reading {
            eprintln!(
                "unreadable\t{}\t{reason:?}\t{}",
                fact.concept, fact.raw_text
            );
        }
    }
    for fact in filing.rejected() {
        eprintln!(
            "rejected\t{}\t{:?}",
            fact.name.as_deref().unwrap_or("-"),
            fact.reason
        );
    }
    for finding in graph.findings() {
        let (kind, message) = match &finding {
            TruthFinding::Discrepancy { message, .. } => ("discrepancy", message),
            TruthFinding::Abstained { message, .. } => ("abstained", message),
        };
        eprintln!("{kind}\t{message}");
    }
    print!("{}", graph.to_json());
    Ok(())
}
