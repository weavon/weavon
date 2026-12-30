//! Compares the pages of this crate with the pages of Word for Windows.
//!
//! ```sh
//! python tools/word_blocks.py PAIRS.tsv > BLOCKS.tsv
//! cargo run --example compare_with_word -- BLOCKS.tsv
//! ```
//!
//! With `--add-spaces` each document adds the two spaces between paragraphs,
//! to show the effect of that rule. With `--report` the example prints each
//! line on a different page and each vertical difference.

#[path = "../tests/common/word.rs"]
mod word;

use std::process::ExitCode;
use std::{env, fs};

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let flag = |name: &str| arguments.iter().any(|argument| argument == name);
    let Some(path) = arguments
        .iter()
        .find(|argument| !argument.starts_with("--"))
    else {
        eprintln!("usage: compare_with_word BLOCKS.tsv [--add-spaces] [--report]");
        return ExitCode::FAILURE;
    };
    let text = fs::read_to_string(path).map_err(|error| error.to_string());
    let mut sources = match text.and_then(|text| word::read(&text)) {
        Ok(sources) => sources,
        Err(error) => {
            eprintln!("{path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    if flag("--add-spaces") {
        for source in &mut sources {
            source.compat.no_html_spacing = true;
        }
    }
    let score = word::run(&sources, flag("--report"));
    let starts = score.page_starts + score.early + score.late;
    println!("{} documents", sources.len());
    println!("{} of {starts} page starts agree", score.page_starts);
    println!(
        "{} breaks come too early and {} too late",
        score.early, score.late
    );
    println!(
        "{} of {} lines are within 0.5 points of the baseline of Word",
        score.near, score.lines
    );
    ExitCode::SUCCESS
}
