//! Scores predicted formulas against gold formulas.
//!
//! Each line of the standard input has the MathML of the prediction, a tab,
//! and the MathML of the correct formula. Each line of the output has the
//! verdict, the token score, and the two trees that the score compared.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use weavon_accessible_math::equiv::{CONTROLS, Expectation, ScoreTree, score};

fn main() -> io::Result<ExitCode> {
    for control in CONTROLS {
        let is_equal = score(control.predicted, control.gold).is_ok_and(|score| score.exact);
        if is_equal != (control.expectation == Expectation::Equal) {
            eprintln!("the scorer fails the control `{}`", control.name);
            return Ok(ExitCode::FAILURE);
        }
    }
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let (predicted, gold) = line.split_once('\t').unwrap_or((&line, ""));
        match (ScoreTree::parse(predicted), ScoreTree::parse(gold)) {
            (Ok(predicted), Ok(gold)) => writeln!(
                out,
                "{}\t{:.6}\t{predicted}\t{gold}",
                predicted == gold,
                predicted.token_f1(&gold)
            )?,
            (Err(error), _) => writeln!(out, "error\tprediction: {error}")?,
            (_, Err(error)) => writeln!(out, "error\tgold: {error}")?,
        }
    }
    Ok(ExitCode::SUCCESS)
}
