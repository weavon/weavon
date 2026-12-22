//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`, with the restricted limits of a sandboxed run.

mod fixtures;

use weavon_plugin_kit::testing::{Module, canonical_outline, check_pack, convert, module, run};
use weavon_plugin_sdk::Failure;
use weavon_wasm_filter::PluginError;

use fixtures::hwp::{self, COMPRESSED, DISTRIBUTION, para};
use fixtures::ofd::{self, Content, text};
use fixtures::{damage, jtd};

fn regional() -> &'static Module {
    module("weavon-plugin-regional")
}

#[test]
fn pack_names_one_module_for_each_format() {
    let descriptor = include_bytes!("../plugin.json");
    check_pack("regional", descriptor, regional(), &["hwp", "ofd", "jtd"]);
    assert_eq!(regional().file_name, "regional.wasm");
}

#[test]
fn module_gives_the_outline_of_each_format() {
    let outlines = [
        hwp::DOCUMENT_OUTLINE,
        ofd::INVOICE_OUTLINE,
        jtd::DOCUMENT_OUTLINE,
    ];
    for (input, outline) in damage::complete_files().iter().zip(outlines) {
        assert_eq!(convert(regional(), input), outline);
    }
}

#[test]
fn damaged_files_end_with_their_status_in_the_restricted_memory() {
    for (name, input, status) in damage::cases() {
        match run(regional(), &input) {
            (Ok(_), output) => {
                assert_eq!(status, 0, "{name}");
                canonical_outline(&output);
            }
            (Err(PluginError::PluginReturned(returned)), _) => {
                assert_eq!(returned, status, "{name}");
            }
            (Err(PluginError::OutOfFuel | PluginError::MemoryLimit), _) => {
                assert_eq!(status, Failure::Limit.status(), "{name}");
            }
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

#[test]
fn changed_files_do_not_stop_the_module() {
    for (name, input) in damage::changed_files(20) {
        match run(regional(), &input) {
            (Ok(_) | Err(PluginError::PluginReturned(_) | PluginError::OutOfFuel), _) => {}
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

const PARAGRAPHS: usize = 200;

fn paragraphs(input: &[u8]) -> usize {
    let outline = convert(regional(), input);
    let paragraphs = outline.lines().filter(|line| line.starts_with("para: "));
    paragraphs.count()
}

#[test]
fn documents_of_ten_thousand_words_fit_the_restricted_fuel() {
    let line = "이 글의 모든 문단에는 단어가 꼭 열 개 있다. ".repeat(5);
    let section = hwp::deflate(&hwp::section(&vec![para(&line); PARAGRAPHS]));
    let info = hwp::deflate(&hwp::info());
    let document = hwp::file(COMPRESSED, info.clone(), section.clone(), Vec::new());
    assert_eq!(paragraphs(&document), PARAGRAPHS);
    let distributed = hwp::file(
        COMPRESSED | DISTRIBUTION,
        info,
        hwp::distribute(&section),
        Vec::new(),
    );
    assert_eq!(paragraphs(&distributed), PARAGRAPHS);
    let text = jtd::text(&format!("{line}\n").repeat(PARAGRAPHS));
    assert_eq!(paragraphs(&jtd::jtd(&text)), PARAGRAPHS);
}

#[test]
fn ofd_document_of_ten_pages_fits_the_restricted_fuel() {
    const PAGES: usize = 10;
    const LINES: u8 = 40;
    let line = "这一行的文字有二十个汉字用来测试版式文档";
    let pages: Vec<Content> = (0..PAGES)
        .map(|_| {
            let lines = (0..LINES).map(|row| {
                let y = 20.0 + f32::from(row) * 6.0;
                text(20.0, y, 3.0, line)
            });
            Content::default().text(&lines.collect::<Vec<_>>())
        })
        .collect();
    assert_eq!(paragraphs(&ofd::ofd(&pages)), PAGES);
}
