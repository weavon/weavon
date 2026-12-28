//! Prints the accessibility findings of each EPUB file on the command line.
//! `tools/ace_agreement.py` compares the output with the output of Ace.

#![allow(
    clippy::disallowed_methods,
    clippy::print_stdout,
    reason = "an example is a program that reads files and prints"
)]

use weavon_core::Context;
use weavon_epub::accessibility::check;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in std::env::args().skip(1) {
        let findings = check(&std::fs::read(&path)?, &mut Context::pure())?;
        for finding in &findings {
            let severity = finding.severity().as_str();
            let id = finding.rule.id();
            println!(
                "{path}\t{severity}\t{id}\t{}\t{}",
                finding.part, finding.message
            );
        }
        println!("{path}\t{} findings", findings.len());
    }
    Ok(())
}
