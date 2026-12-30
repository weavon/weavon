//! Prints the address, the doubt and the start of each part of a text file.

use std::error::Error;
use std::{env, fs};

use weavon_current_engine::{Document, SourceId};

fn main() -> Result<(), Box<dyn Error>> {
    for path in env::args().skip(1) {
        let document = Document::new(SourceId::new(&path)?, fs::read_to_string(&path)?);
        println!("# {path}");
        for node in document.nodes() {
            let start = node.span().start;
            let line = 1 + document.text()[..start].matches('\n').count();
            let doubt = node.doubt().map(|doubt| format!("{doubt:?}"));
            println!(
                "b{}\t{line}\t{}\t{}",
                node.block(),
                node.address(),
                doubt.unwrap_or_default()
            );
        }
    }
    Ok(())
}
