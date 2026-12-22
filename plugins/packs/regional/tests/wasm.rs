//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`, with the restricted limits of a sandboxed run.

mod fixtures;

use weavon_core::byte_source::SliceSource;
use weavon_core::{Context, PureHost};
use weavon_plugin_kit::testing::{Module, check_pack, convert, module, run};
use weavon_plugin_sdk::run_on_bytes;
use weavon_wasm_filter::{PluginError, PluginLimits, run_plugin_to_writer_with_context};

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

/// The status and the output of the module, or the error of the host.
fn status(input: &[u8], limits: &PluginLimits) -> Result<(i32, Vec<u8>), PluginError> {
    let context = Context::new(Box::new(PureHost::sandboxed()));
    let mut output = Vec::new();
    let source = SliceSource(input);
    let bytes = &regional().bytes;
    match run_plugin_to_writer_with_context(bytes, &source, &mut output, limits, &context) {
        Ok(_) => Ok((0, output)),
        Err(PluginError::PluginReturned(status)) => Ok((status, output)),
        Err(error) => Err(error),
    }
}

#[test]
fn damaged_files_end_with_their_status_in_each_limit() {
    for (name, input, expected) in damage::cases() {
        let native = run_on_bytes(::regional::run, &input);
        for limits in [PluginLimits::restricted(), PluginLimits::default()] {
            match status(&input, &limits) {
                Ok((status, output)) => {
                    assert_eq!(status, expected, "{name}");
                    assert!(output == native.output, "{name}: the output is different");
                }
                Err(error) => panic!("{name}: {error:?}"),
            }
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
