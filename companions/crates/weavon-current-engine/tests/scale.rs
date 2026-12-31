//! Large texts whose lines, matches or labels repeat. Each one takes less than
//! a second when the work grows with the text, and minutes when it grows with
//! the square of the text.

mod common;

use std::time::{Duration, Instant};

use common::{at, document, quote_in, refusal, run, text_of};
use weavon_current_engine::{Occurrences, Reference};

const LIMIT: Duration = Duration::from_secs(5);

#[track_caller]
fn in_time<T>(work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let time = start.elapsed();
    assert!(time < LIMIT, "{time:?}");
    result
}

fn each(within: Reference, find: &str, replace: &str) -> weavon_current_engine::Instruction {
    let clause = format!("Each \"{find}\" becomes \"{replace}\".");
    quote_in(&clause, within, Occurrences::Each, find, replace)
}

#[test]
fn a_replacement_reads_one_long_line_one_time() {
    let text = "x ".repeat(200 << 10);
    let result = in_time(|| run(&text, vec![each(Reference::Document, "x", "yy")]));
    assert!(text_of(&result) == text.replace('x', "yy"));
}

#[test]
fn a_replacement_finds_the_part_of_each_match() {
    let line = |number: usize| format!("{number}. Term. The fee is x.\n");
    let text: String = (1..=20_000).map(line).collect();
    let result = in_time(|| run(&text, vec![each(Reference::Document, "x", "yy")]));
    assert!(text_of(&result) == text.replace('x', "yy"));
}

#[test]
fn a_quote_that_overlaps_itself_is_found_in_one_pass() {
    let text = "- ".repeat(100 << 10);
    let find = "- ".repeat(20 << 10);
    let instruction = each(Reference::Document, find.trim_end(), "+");
    let result = in_time(|| run(&text, vec![instruction]));
    assert!(refusal(&result).starts_with("E_AMBIGUOUS"));
}

#[test]
fn a_clause_that_repeats_a_word_is_found_in_one_pass() {
    let mut clause = "a ".repeat(50 << 10);
    let instruction = quote_in(&clause, at("Section 1"), Occurrences::One, "b", "c");
    clause.push_str(&"a ".repeat(50 << 10));
    let mut amendment = common::amendment("a.txt", "2026-02-01", vec![instruction]);
    amendment.instructions[0].clause.push('b');
    amendment.document = document("a.txt", &clause);
    let result = in_time(|| {
        weavon_current_engine::consolidate(
            &common::base("base.txt", "1. Term. b.\n"),
            &[amendment],
            common::date("2026-12-31"),
        )
    });
    assert!(refusal(&result).starts_with("E_SOURCE_MISSING"));
}

#[test]
fn parentheses_that_do_not_close_are_read_one_time() {
    let text = format!("1. Term. {}", "( ".repeat(800 << 10));
    let nodes = in_time(|| document("base.txt", &text).nodes().len());
    assert_eq!(nodes, 2);
}
