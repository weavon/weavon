//! Checks a fixture file and writes the number graph to standard output.
//!
//! The findings go to standard error, one line for each.

#[path = "../tests/truth/fixture.rs"]
mod fixture;

use std::error::Error;

use weavon_truth_checker::check;

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args().nth(1).ok_or("usage: check_fixture FILE")?;
    let graph = check(&fixture::parse(&std::fs::read_to_string(path)?)?)?;
    for finding in graph.findings() {
        eprintln!("{:?}\t{}\t{}", finding.kind, finding.message, finding.quote);
    }
    print!("{}", graph.to_json());
    Ok(())
}
