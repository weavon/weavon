//! Runs the layout rules on requests from the standard input, one per line, and prints one
//! answer per request. `tools/diff_word_220.py` writes the requests and compares the answers
//! with PDF files that Word exported.
//!
//! The fields of a line are separated by tabs. The first field names the request.

mod probe {
    pub(crate) mod args;
    pub(crate) mod drawings;
    pub(crate) mod fields;
    pub(crate) mod lists;
    pub(crate) mod rows;
    pub(crate) mod sections;
    pub(crate) mod tables;
}

use std::io::{self, BufWriter, Write};

fn main() -> io::Result<()> {
    let input = io::read_to_string(io::stdin())?;
    let mut output = BufWriter::new(io::stdout().lock());
    let mut lines = input.lines();
    while let Some(line) = lines.next() {
        let fields: Vec<&str> = line.split('\t').collect();
        let answer = match fields.first().copied() {
            Some("table") => probe::tables::table(&fields, &mut lines),
            Some("rows") => probe::rows::rows(&fields, &mut lines),
            Some("tab") => probe::lists::tab(&fields),
            Some("label") => probe::lists::label(&fields),
            Some("lists") => probe::lists::lists(&mut lines),
            Some("drawing") => probe::drawings::drawing(&fields),
            Some("wrap") => probe::drawings::wrap(&fields, &mut lines),
            Some("area") => probe::sections::area(&fields),
            Some("columns") => probe::sections::columns(&fields),
            Some("header") => probe::sections::header(&fields),
            Some("section") => probe::sections::section(&fields),
            Some("borders") => probe::sections::borders(&fields),
            Some("fields") => probe::fields::fields(&mut lines),
            Some("toc") => probe::fields::toc(&fields, &mut lines),
            Some("styleref") => probe::fields::styleref(&fields, &mut lines),
            _ => format!("unknown request: {line}"),
        };
        writeln!(output, "{answer}")?;
    }
    output.flush()
}
