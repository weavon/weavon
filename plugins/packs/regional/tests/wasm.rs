//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`.

mod fixtures;

use std::io;

use weavon_core::byte_source::{ByteSource, SliceSource};
use weavon_core::{Context, PureHost};
use weavon_plugin_kit::testing::{
    Module, canonical_outline, check_low_fuel, check_no_host_error, check_pack, check_statuses,
    convert, module, returned, run, status, usual_limits,
};
use weavon_plugin_sdk::Failure;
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

#[test]
fn damaged_files_end_with_their_status_in_each_limit() {
    check_statuses(regional(), ::regional::run, &damage::cases());
}

#[test]
fn changed_files_do_not_stop_the_module() {
    for (name, input) in damage::changed_files(20) {
        match run(regional(), &input) {
            (Ok(_) | Err(PluginError::PluginReturned(_)), _) => {}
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
fn document_of_five_thousand_paragraphs_fits_only_the_usual_limits() {
    const PARAGRAPHS: usize = 5_000;
    let section = hwp::section(&vec![
        para("이 문단에는 단어가 네 개 있다.");
        PARAGRAPHS
    ]);
    let (info, section) = (hwp::deflate(&hwp::info()), hwp::deflate(&section));
    let document = hwp::file(COMPRESSED, info, section, Vec::new());
    let (usual, output) = status(regional(), &document, &usual_limits());
    assert_eq!(usual, 0);
    let outline = canonical_outline(&output);
    assert_eq!(outline.matches("para: ").count(), PARAGRAPHS);
    assert_eq!(returned(regional(), &document), Failure::Limit.status());
}

#[test]
fn paragraph_with_many_words_ends_with_a_status_in_each_limit() {
    let files = [24_000, 48_000, 200_000].into_iter().flat_map(|words| {
        let text = "단어 ".repeat(words);
        let ichitaro = jtd::jtd(&jtd::text(&format!("{text}\n")));
        [
            (format!("Ichitaro, {words} words"), ichitaro),
            (format!("HWP, {words} words"), hwp::hwp(&[para(&text)])),
        ]
    });
    let files: Vec<_> = files.collect();
    check_no_host_error(regional(), &files);
}

/// An Ichitaro document and an HWP document with one paragraph.
fn documents_of(text: &str, is_bold: bool) -> [(&'static str, Vec<u8>); 2] {
    let units = jtd::text(&format!("{text}\n"));
    let (events, paragraph) = if is_bold {
        let paragraph = para("").run(text, hwp::STRONG);
        (jtd::change(jtd::BOLD), paragraph)
    } else {
        (Vec::new(), para(text))
    };
    let stream = jtd::text_stream(&units, &events);
    let ichitaro = fixtures::cfb(&[("DocumentText", jtd::store(&[stream]))]);
    [("Ichitaro", ichitaro), ("HWP", hwp::hwp(&[paragraph]))]
}

#[test]
fn paragraph_with_short_words_or_quotes_ends_with_a_status_in_each_limit() {
    let texts = [
        ("a ", 28_000, true),
        ("a ", 32_000, false),
        ("a ", 280_000, true),
        ("\"", 60_000, false),
        ("\"", 110_000, false),
        ("\"", 130_000, false),
    ];
    let files = texts.into_iter().flat_map(|(part, count, is_bold)| {
        let files = documents_of(&part.repeat(count), is_bold);
        files.map(|(format, file)| (format!("{format}, {count} of {part:?}"), file))
    });
    let files: Vec<_> = files.collect();
    check_no_host_error(regional(), &files);
}

/// A Hangul document with a table of one column and `rows` rows.
fn table_of(rows: u16) -> Vec<u8> {
    let mut table = vec![hwp::table_properties(rows, 1, false)];
    table.extend((0..rows).flat_map(|row| hwp::cell([0, row, 1, 1], vec![para("a")])));
    hwp::hwp(&[para("").table(table)])
}

#[test]
fn document_with_many_parts_ends_with_a_status_in_each_limit() {
    let files = [2_000_u16, 4_201, 16_831, 30_000]
        .into_iter()
        .flat_map(|count| {
            let paragraphs = |shape| vec![para("a b").shaped(shape); count.into()];
            let ichitaro = jtd::text(&"a b\n".repeat(count.into()));
            let page = (0..count).map(|line| text(20.0, 30.0 * f32::from(line), 3.0, "a b"));
            let page = Content::default().text(&page.collect::<Vec<_>>());
            let files = [
                ("paragraphs", hwp::hwp(&paragraphs(0))),
                ("list items", hwp::hwp(&paragraphs(hwp::BULLET))),
                ("cells", table_of(count)),
                (
                    "paragraphs in a note",
                    hwp::hwp(&[para("a").footnote(paragraphs(0))]),
                ),
                ("Ichitaro paragraphs", jtd::jtd(&ichitaro)),
                ("OFD paragraphs", ofd::ofd(&[page])),
            ];
            files.map(|(name, file)| (format!("{count} {name}"), file))
        });
    let mut files: Vec<_> = files.collect();
    let items = vec![para("a b").shaped(hwp::BULLET); 180_000];
    files.push(("180000 list items".into(), hwp::hwp(&items)));
    check_no_host_error(regional(), &files);
}

#[test]
fn files_end_with_a_status_in_a_host_with_little_fuel() {
    let files = damage::complete_files();
    let names = ["HWP", "OFD", "Ichitaro"].map(String::from);
    let mut files: Vec<_> = names.into_iter().zip(files).collect();
    let equations = damage::cases().into_iter();
    let equations = equations.filter(|(name, ..)| name.contains("equation"));
    files.extend(equations.map(|(name, file, _)| (name.to_owned(), file)));
    check_low_fuel(regional(), &files);
}

#[test]
fn compound_file_with_large_sectors_ends_with_limit_until_the_fuel_is_sufficient() {
    const LIMIT: i32 = Failure::Limit.status();
    let file = fixtures::cfb_with_large_sectors();
    let statuses = (300_500..=340_000).step_by(250).map(|fuel| {
        let mut limits = PluginLimits::restricted();
        limits.max_fuel = fuel;
        status(regional(), &file, &limits).0
    });
    let mut statuses: Vec<_> = statuses.collect();
    statuses.dedup();
    assert_eq!(statuses, [LIMIT, Failure::UnknownFormat.status()]);
}

/// A file whose host refuses each read after the first `readable` bytes.
struct Refused {
    file: Vec<u8>,
    readable: u64,
}

impl ByteSource for Refused {
    fn len(&self) -> u64 {
        self.file.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.readable {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        SliceSource(&self.file).read_at(offset, buf)
    }
}

#[test]
fn read_that_the_host_refuses_ends_with_the_status_of_the_input() {
    let source = Refused {
        file: fixtures::cfb_with_large_sectors(),
        readable: 4_096,
    };
    let result = run_plugin_to_writer_with_context(
        &regional().bytes,
        &source,
        &mut Vec::new(),
        &PluginLimits::restricted(),
        &Context::new(Box::new(PureHost::sandboxed())),
    );
    let input = Failure::Input.status();
    assert!(
        matches!(result, Err(PluginError::PluginReturned(status)) if status == input),
        "{result:?}"
    );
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
