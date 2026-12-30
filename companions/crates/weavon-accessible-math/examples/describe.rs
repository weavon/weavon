//! Writes the canonical MathML and the words for formulas.
//!
//! The argument is the source format: `latex`, `omml` or `mathml`. Each line
//! of the standard input is one formula. Each line of the output has the
//! MathML, a tab, and the words.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use weavon_accessible_math::mathml::{Display, MathNode};
use weavon_accessible_math::speech::EnglishSpeech;
use weavon_accessible_math::{SourceError, lower};

fn main() -> io::Result<ExitCode> {
    let format = std::env::args().nth(1).unwrap_or_default();
    let read: fn(&str) -> Result<MathNode, SourceError> = match format.as_str() {
        "latex" => |source| lower::latex(source, Display::Block),
        "omml" => lower::omml,
        "mathml" => |source| MathNode::parse(source).map(|formula| formula.canonical()),
        _ => {
            eprintln!("usage: describe latex|omml|mathml");
            return Ok(ExitCode::FAILURE);
        }
    };
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        match read(&line?) {
            Ok(formula) => {
                let words = EnglishSpeech.words(&formula);
                writeln!(out, "{}\t{words}", formula.to_mathml())?;
            }
            Err(error) => writeln!(out, "error\t{error}")?,
        }
    }
    Ok(ExitCode::SUCCESS)
}
