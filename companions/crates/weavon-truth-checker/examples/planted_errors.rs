//! Changes each proven total of the fixture files and counts what the checker
//! finds.
//!
//! Each total moves up and down, to the edge of its rounding interval, and then
//! past it by one and by ten printed steps.

#[path = "../tests/truth/fixture.rs"]
mod fixture;
#[path = "../tests/truth/planted.rs"]
mod planted;

use std::error::Error;

use weavon_truth_checker::Verdict;

fn main() -> Result<(), Box<dyn Error>> {
    for path in std::env::args().skip(1) {
        let document = fixture::parse(&std::fs::read_to_string(&path)?)?;
        for past_edge in [1, 10] {
            let (mut wrong, mut found, mut rounded, mut false_alarms) = (0, 0, 0, 0);
            for one in planted::plant(&document, past_edge)? {
                let is_reported = matches!(one.verdict, Some(Verdict::Discrepancy(_)));
                if !one.is_wrong {
                    rounded += 1;
                    false_alarms += usize::from(is_reported || one.elsewhere > 0);
                    continue;
                }
                wrong += 1;
                found += usize::from(is_reported);
                if !is_reported {
                    let (table, cell) = (one.table, one.cell);
                    eprintln!(
                        "missed {path} table {table} {cell:?} {} by {past_edge}",
                        one.printed
                    );
                }
            }
            println!(
                "{path}: by {past_edge}, found {found} of {wrong} errors, {false_alarms} false alarms on {rounded} rounded totals"
            );
        }
    }
    Ok(())
}
