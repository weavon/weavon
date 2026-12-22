//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`, with the restricted limits of a sandboxed run.

mod fixtures;

use weavon_plugin_kit::testing::{Module, canonical_outline, check_pack, convert, module, run};
use weavon_plugin_sdk::Failure;
use weavon_wasm_filter::PluginError;

use fixtures::doc::{self, Doc, para};
use fixtures::xls::{self, WORKSHEET};
use fixtures::{damage, ppt};

fn legacy_office() -> &'static Module {
    module("weavon-plugin-legacy-office")
}

#[test]
fn pack_names_one_module_for_each_format() {
    let descriptor = include_bytes!("../plugin.json");
    let formats = ["doc", "xls", "ppt"];
    check_pack("legacy-office", descriptor, legacy_office(), &formats);
    assert_eq!(legacy_office().file_name, "legacy_office.wasm");
}

#[test]
fn module_gives_the_outline_of_each_format() {
    let outlines = [
        xls::WORKBOOK_OUTLINE,
        ppt::PRESENTATION_OUTLINE,
        doc::DOCUMENT_OUTLINE,
    ];
    for (input, outline) in damage::complete_files().iter().zip(outlines) {
        assert_eq!(convert(legacy_office(), input), outline);
    }
}

#[test]
fn damaged_files_end_with_their_status_in_the_restricted_memory() {
    for (name, input, status) in damage::cases() {
        match run(legacy_office(), &input) {
            (Ok(_), output) => {
                assert_eq!(status, 0, "{name}");
                canonical_outline(&output);
            }
            (Err(PluginError::PluginReturned(returned)), _) => {
                assert_eq!(returned, status, "{name}");
            }
            (Err(PluginError::OutOfFuel), _) => {
                assert_eq!(status, Failure::Limit.status(), "{name}");
            }
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

#[test]
fn changed_files_do_not_stop_the_module() {
    for (name, input) in damage::changed_files(40) {
        match run(legacy_office(), &input) {
            (Ok(_) | Err(PluginError::PluginReturned(_) | PluginError::OutOfFuel), _) => {}
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

#[test]
fn document_of_ten_thousand_words_fits_the_restricted_fuel() {
    const PARAGRAPHS: usize = 200;
    let text = "Every paragraph of this text has ten words in it. ".repeat(5);
    let document = Doc::new(vec![para(&text); PARAGRAPHS]);
    let outline = convert(legacy_office(), &document.doc());
    let paragraphs = outline.lines().filter(|line| line.starts_with("para: "));
    assert_eq!(paragraphs.count(), PARAGRAPHS);
}

#[test]
fn sheet_of_five_thousand_cells_fits_the_restricted_fuel() {
    const ROWS: u16 = 500;
    let cells = (0..ROWS).flat_map(|row| {
        (0..10).map(move |column| xls::number(row, column, 0, f64::from(row) * 1.25))
    });
    let sheets = [("S", WORKSHEET, cells.collect())];
    let input = xls::xls(xls::stream(&[xls::xf(0)], &sheets));
    let outline = convert(legacy_office(), &input);
    let rows = outline.lines().filter(|line| line.starts_with("t"));
    assert_eq!(rows.count(), usize::from(ROWS));
}
