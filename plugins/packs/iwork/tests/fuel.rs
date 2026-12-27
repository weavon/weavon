//! Long and damaged iWork documents in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{check_each_fuel, check_no_host_error, damaged_files, module};

use fixtures::{
    CellValue, Proto, STORAGE, TP_DOCUMENT, iwa, numbers_with_row, object, pages_with_document,
    storage,
};

const PACK: &str = "weavon-plugin-iwork";

/// A Pages document with one text.
fn pages_of(text: &str) -> Vec<u8> {
    let document = Proto::default().reference(1, 10);
    pages_with_document(&iwa(&[
        object(1, TP_DOCUMENT, document, &[10]),
        object(10, STORAGE, storage(0, text, &[], &[]), &[]),
    ]))
}

#[test]
fn documents_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let parts = [
        ("words", "a "),
        ("paragraphs", "a b\u{2029}"),
        ("empty paragraphs", "\u{2029}"),
        ("wide characters", "\u{44F}\u{20AC}\u{65E5}"),
        ("marks", "*_`[]<"),
    ];
    let texts = parts.into_iter().flat_map(|(name, part)| {
        [30_000, 300_000].map(|count| (format!("{count} {name}"), pages_of(&part.repeat(count))))
    });
    let objects = [5_000, 50_000].map(|count| {
        let objects: Vec<_> = (0..count)
            .map(|id| object(id + 5, 9_999, Proto::default(), &[]))
            .collect();
        (
            format!("{count} objects"),
            pages_with_document(&iwa(&objects)),
        )
    });
    let cells = [
        ("numbers", CellValue::Double(1_234.567_8)),
        ("texts", CellValue::Text(1)),
    ];
    let cells = cells.map(|(name, cell)| {
        let table = numbers_with_row(&[cell; 1_000], &[(1, "word")]);
        (format!("a row of {name}"), table)
    });
    let spaces = "\t".repeat(1_000_000);
    let spaces = numbers_with_row(&[CellValue::Text(1)], &[(1, &spaces)]);
    let spaces = [("a cell with only spaces".to_owned(), spaces)];
    let files: Vec<_> = texts.chain(objects).chain(cells).chain(spaces).collect();
    check_no_host_error(module(PACK), &files);
}

#[test]
fn damaged_documents_end_with_a_status_at_each_fuel() {
    let files = [
        ("Pages", fixtures::pages()),
        ("Keynote", fixtures::keynote()),
        ("Numbers", fixtures::numbers()),
        ("a document from 2009", fixtures::legacy_pages()),
    ];
    let files = files.into_iter();
    let files = files.flat_map(|(name, file)| damaged_files(name, &file));
    check_each_fuel(module(PACK), &files.collect::<Vec<_>>());
}

#[test]
fn a_name_with_many_folders_ends_with_a_status_at_each_fuel() {
    let name = "a/".repeat(8_000) + "b";
    let file = fixtures::zip(&[(&name, b"c")]);
    check_each_fuel(module(PACK), &[("many folders".to_owned(), file)]);
}
