//! Print chart descriptions and rows for one PDF page or Form object.
use std::{env, fs, process::ExitCode};
use weavon_unplot::{panels, parse_pdf, parse_pdf_form};

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("Usage: unplot FILE.pdf [FORM_NUMBER]");
        return ExitCode::FAILURE;
    };
    let Ok(bytes) = fs::read(path) else {
        eprintln!("Cannot read the PDF.");
        return ExitCode::FAILURE;
    };
    let figure = match args.next() {
        Some(s) => match s.parse() {
            Ok(id) => parse_pdf_form(&bytes, id),
            Err(_) => return ExitCode::FAILURE,
        },
        None => parse_pdf(&bytes),
    };
    match figure.and_then(|fig| panels(&fig)) {
        Ok(charts) => {
            for chart in charts {
                let d = chart.describe();
                println!("{}\n{}\n{}", d.summary, d.x_axis, d.y_axis);
                for t in d.trends {
                    println!("{t}")
                }
                for row in d.rows {
                    println!("{}\t{}\t{}", row.series, row.x, row.y)
                }
            }
            ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!("{}", reason.to_resolution_json());
            ExitCode::FAILURE
        }
    }
}
