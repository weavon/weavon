//! Edits a worksheet with half a million cells under one budget.
//!
//! `make_sheet.py` writes the workbook. The example replaces a small part 1,000 times
//! and compares the raw record of the worksheet. It then changes 1,000 cells in one
//! edit and reads the saved worksheet again.

use std::{env, fs, process::ExitCode};
use weavon_opc_kernel::{Error, Fuel, Result, opc::Package, xml_ns::visit_tags, zip::Index};

#[path = "../tests/support/mod.rs"]
mod support;
use support::{content, local_record, with};

const SHEET: &str = "xl/worksheets/sheet1.xml";
const META: &str = "docProps/x.xml";
const BUDGET: usize = 1 << 30;

fn run(bytes: &[u8]) -> Result<()> {
    let s = &mut with(Fuel::new(BUDGET, usize::MAX, 512));
    let spent = |s: &weavon_opc_kernel::Session<'_>| BUDGET - s.fuel.bytes_left();
    let mut package = Package::open(bytes, s)?;
    let opened = spent(s);
    for i in 0..1000 {
        let xml = format!("<a>{i}</a>");
        package.put_part(META, "application/xml", xml.as_bytes(), s)?;
    }
    let small_edits = spent(s) - opened;
    let output = package.write_bytes(s)?;
    let before = Index::open(bytes, s)?;
    let saved = Index::open(&output, s)?;
    let sheet = before.member(SHEET).ok_or(Error::Dangling)?;
    let copy = saved.member(SHEET).ok_or(Error::Dangling)?;
    assert_eq!(local_record(copy, s)?, local_record(sheet, s)?);
    let meta = saved.member(META).ok_or(Error::Dangling)?;
    assert_eq!(meta.read(s)?, b"<a>999</a>");
    assert!(output.len() * 100 <= bytes.len() * 101);

    let source = content(&package, SHEET, s)?;
    let source = String::from_utf8(source).map_err(|_| Error::InvalidUtf8)?;
    let mut edits = Vec::new();
    let mut start = 0;
    let mut cells = 0;
    visit_tags(&source, &mut s.fuel, |tag| {
        if tag.local == "c" && !tag.closing && tag.attr("r").is_some() {
            cells += 1;
        }
        if tag.local == "v" {
            if !tag.closing {
                start = tag.span.end;
            } else if cells % 500 == 0 {
                edits.push((start..tag.span.start, "-1"));
            }
        }
        Ok(())
    })?;
    assert_eq!(cells, 500_000);
    assert_eq!(edits.len(), 1000);
    package.edit_xml(SHEET, &edits, s)?;
    let edited = content(&package, SHEET, s)?;
    let count = edited.windows(7).filter(|w| w == b">-1</v>").count();
    assert_eq!(count, 1000);
    let through_edit = spent(s);
    let output_after_edit = package.write_bytes(s)?;
    let reopened = Index::open(&output_after_edit, s)?;
    let sheet = reopened.member(SHEET).ok_or(Error::Dangling)?;
    assert_eq!(sheet.read(s)?, edited);
    println!(
        "archive={} saved={} sheet={} cells={cells} open_fuel={opened} small_edits_fuel={small_edits} through_edit_fuel={through_edit} total_fuel={}",
        bytes.len(),
        output.len(),
        source.len(),
        spent(s)
    );
    Ok(())
}

fn main() -> ExitCode {
    let Some(path) = env::args_os()
        .nth(1)
        .or_else(|| env::var_os("WEAVON_SHEET_INPUT"))
    else {
        eprintln!("Pass a workbook path or set WEAVON_SHEET_INPUT");
        return ExitCode::FAILURE;
    };
    match fs::read(path).map_err(|_| Error::Zip).and_then(|b| run(&b)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:?}");
            ExitCode::FAILURE
        }
    }
}
