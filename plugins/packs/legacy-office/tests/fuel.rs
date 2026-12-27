//! Long and damaged Office files in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{check_each_fuel, check_each_memory, check_no_host_error, module};

use fixtures::doc::{Doc, para};
use fixtures::ppt::{Presentation, Slide, Text, shape, table};
use fixtures::{Property, SUMMARY, cfb, damage, property_set, xls};

const PACK: &str = "weavon-plugin-legacy-office";

fn slide_of(text: &str) -> Vec<u8> {
    let slide = Slide {
        shapes: vec![shape(&Text::new(1, text))],
        ..Slide::default()
    };
    let presentation = Presentation {
        slides: vec![slide],
        ..Presentation::default()
    };
    presentation.ppt()
}

fn sheet_of(rows: u16, number: f64) -> Vec<Vec<u8>> {
    let cells = (0..rows).flat_map(|row| (0..10).map(move |at| xls::number(row, at, 0, number)));
    cells.collect()
}

fn workbook_of(cells: Vec<Vec<u8>>) -> Vec<u8> {
    xls::xls(xls::stream(&[xls::xf(0)], &[("S", 0, cells)]))
}

/// The same items, with the last item first and with two different items side by side.
fn mixed<T>(items: Vec<T>) -> Vec<T> {
    let half = items.len() / 2;
    let mut first = items;
    let second = first.split_off(half);
    let pairs = first.into_iter().rev().zip(second.into_iter().rev());
    pairs.flat_map(|(a, b)| [b, a]).collect()
}

#[test]
fn files_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let texts = ["a ", "x", "\"", "word another text here "];
    let texts = texts.into_iter().flat_map(|part| {
        [60_000, 600_000].into_iter().flat_map(move |len| {
            let text = part.repeat(len / part.len());
            [
                (
                    format!("doc, {len} bytes of {part:?}"),
                    Doc::new(vec![para(&text)]).doc(),
                ),
                (format!("ppt, {len} bytes of {part:?}"), slide_of(&text)),
            ]
        })
    });
    let sheets = [500, 1_000, 5_000].map(|rows| {
        let cells = sheet_of(rows, 12.5);
        (format!("{rows} rows"), workbook_of(cells))
    });
    let files: Vec<_> = texts.chain(sheets).collect();
    check_no_host_error(module(PACK), &files);
}

#[test]
fn files_with_unusual_parts_end_with_a_status_in_each_limit() {
    let text = "a b ".repeat(20_000);
    let link = para("").field("HYPERLINK \\l \"a\"", &text);
    let words = "HYPERLINK".to_owned() + &" (".repeat(30_000);
    let sides = (0..40).flat_map(|row| (0..40).map(move |at| [at, row, at + 1, row + 1]));
    let cells: Vec<_> = sides.map(|sides| (sides, "a")).collect();
    let slide = Slide {
        shapes: vec![table(&cells)],
        ..Slide::default()
    };
    let presentation = Presentation {
        slides: vec![slide],
        ..Presentation::default()
    };
    let files = [
        ("a long link", Doc::new(vec![link]).doc()),
        (
            "a link with short words",
            Doc::new(vec![para("").field(&words, "x")]).doc(),
        ),
        ("a table on a slide", presentation.ppt()),
        ("long numbers", workbook_of(sheet_of(400, 1.0e300))),
        ("mixed cells", workbook_of(mixed(sheet_of(2_000, 1.5)))),
    ];
    let files = files.map(|(name, file)| (name.to_owned(), file));
    check_no_host_error(module(PACK), &files);
}

#[test]
fn a_document_with_a_long_field_ends_with_a_status_at_each_memory() {
    let instruction = "HYPERLINK \"".to_owned() + &"\u{6F22}".repeat(900_000);
    let field = para("").field(&instruction, "x");
    let files = [("a long field".to_owned(), Doc::new(vec![field]).doc())];
    check_each_memory(module(PACK), &files);
}

#[test]
fn damaged_files_end_with_a_status_at_each_fuel() {
    let cases = damage::cases().into_iter();
    let cases = cases.map(|(name, file, _)| (name.to_owned(), file));
    let files: Vec<_> = cases.chain(damage::changed_files(2)).collect();
    check_each_fuel(module(PACK), &files);
}

/// The title is in UTF-8, but its bytes are no characters.
#[test]
fn a_workbook_with_a_wrong_title_ends_with_a_status_at_each_fuel() {
    let title = [0x80; 197_000];
    let properties = [
        (1, Property::Codepage(65_001)),
        (2, Property::Bytes(&title)),
    ];
    let streams = [
        ("Workbook", xls::workbook_stream()),
        (SUMMARY, property_set(&properties)),
    ];
    check_each_fuel(module(PACK), &[("a wrong title".to_owned(), cfb(&streams))]);
}
