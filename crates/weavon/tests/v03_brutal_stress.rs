//! Brutal stress, resource-limit, hostile-archive, and v0.3.0 regression tests
//! for the core `weavon` library pipeline.

#![forbid(unsafe_code)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a failed step stops the test with a panic"
)]

use std::io::Write as _;
use std::time::{Duration, Instant};

use weavon::ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Meta, MetaValue, Pandoc, Row,
    Table, TableBody, TableFoot, TableHead, Text,
};
use weavon::pipeline::{PipelineOptions, convert_bytes};
use weavon::{CompatMode, Context, Output, PureHost};

fn sandbox_ctx(files: &[(&str, &[u8])]) -> Context {
    let mut host = PureHost::sandboxed();
    for (path, bytes) in files {
        host.files.insert((*path).into(), (*bytes).to_vec());
    }
    Context::new(Box::new(host))
}

fn convert_str(from: &str, to: &str, input: &[u8]) -> weavon::Result<Output> {
    let mut options = PipelineOptions::new(CompatMode::Native, to);
    options.from = Some(from.into());
    let mut ctx = sandbox_ctx(&[]);
    Ok(convert_bytes(input, None, &options, &mut ctx)?.output)
}

/// Build an in-memory uncompressed ZIP archive with valid CRC-32 and central
/// directory records so hostile-archive tests need no extra dev-dependency.
fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = u32::try_from(out.len()).expect("zip offset fits in u32");
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = u32::try_from(data.len()).expect("entry size fits in u32");

        // Local file header
        out.extend_from_slice(&0x0403_4B50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0_u16.to_le_bytes()); // flags
        out.extend_from_slice(&0_u16.to_le_bytes()); // method = store
        out.extend_from_slice(&0_u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0_u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&u16::try_from(name_bytes.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(&0x0201_4B50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&u16::try_from(name_bytes.len()).unwrap().to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len()).expect("cd offset fits in u32");
    let cd_size = u32::try_from(central.len()).expect("cd size fits in u32");
    let count = u16::try_from(entries.len()).expect("entry count fits in u16");
    out.extend_from_slice(&central);

    // End of central directory
    out.extend_from_slice(&0x0605_4B50_u32.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out
}

/// Build a DEFLATE-compressed ZIP entry to simulate high-ratio zip bombs.
fn build_deflated_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, raw) in entries {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(raw).unwrap();
        let comp = enc.finish().unwrap();

        let offset = u32::try_from(out.len()).unwrap();
        let name_bytes = name.as_bytes();
        let crc = crc32(raw);
        let comp_size = u32::try_from(comp.len()).unwrap();
        let raw_size = u32::try_from(raw.len()).unwrap();

        out.extend_from_slice(&0x0403_4B50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&8_u16.to_le_bytes()); // method = deflate
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_size.to_le_bytes());
        out.extend_from_slice(&raw_size.to_le_bytes());
        out.extend_from_slice(&u16::try_from(name_bytes.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&comp);

        central.extend_from_slice(&0x0201_4B50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&8_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&comp_size.to_le_bytes());
        central.extend_from_slice(&raw_size.to_le_bytes());
        central.extend_from_slice(&u16::try_from(name_bytes.len()).unwrap().to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len()).unwrap();
    let cd_size = u32::try_from(central.len()).unwrap();
    let count = u16::try_from(entries.len()).unwrap();
    out.extend_from_slice(&central);

    out.extend_from_slice(&0x0605_4B50_u32.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out
}

#[test]
fn org_and_rst_deep_nested_lists_reject_fast_without_quadratic_scan() {
    let mut deep_list = String::new();
    for i in 0..800 {
        for _ in 0..i {
            deep_list.push_str("  ");
        }
        deep_list.push_str("- x\n");
    }

    let start = Instant::now();
    let org_err = convert_str("org", "html", deep_list.as_bytes())
        .expect_err("800-deep Org list must hit nesting limit");
    let org_elapsed = start.elapsed();
    assert!(
        org_err.to_string().contains("nested too deeply"),
        "unexpected Org error: {org_err}"
    );
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            org_elapsed < Duration::from_secs(2),
            "Org deep list took {org_elapsed:?} (regression in leading-whitespace scanning)"
        );
    }

    let start = Instant::now();
    let rst_err = convert_str("rst", "html", deep_list.as_bytes())
        .expect_err("800-deep RST list must hit nesting limit");
    let rst_elapsed = start.elapsed();
    assert!(
        rst_err.to_string().contains("nested too deeply"),
        "unexpected RST error: {rst_err}"
    );
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            rst_elapsed < Duration::from_secs(2),
            "RST deep list took {rst_elapsed:?} (regression in indent scanning)"
        );
    }
}

#[test]
fn deeply_nested_inputs_across_readers_never_overflow_stack() {
    let n = 1500;
    let cases: [(&str, String); 13] = [
        ("markdown", format!("{}hi\n", "> ".repeat(n))),
        ("markdown", format!("{}a{}\n", "*".repeat(n), "*".repeat(n))),
        (
            "markdown",
            format!("{}hi\n{}", "::: a\n".repeat(n), ":::\n".repeat(n)),
        ),
        ("commonmark", format!("{}hi\n", "> ".repeat(n))),
        (
            "html",
            format!("{}hi{}", "<div>".repeat(n), "</div>".repeat(n)),
        ),
        (
            "json",
            format!(
                r#"{{"pandoc-api-version":[1,23,1],"meta":{{}},"blocks":{}[{{"t":"Para","c":[{{"t":"Str","c":"x"}}]}}]{}}}"#,
                r#"[{"t":"Div","c":[["",[],[]],"#.repeat(n),
                "]}]".repeat(n)
            ),
        ),
        (
            "markdown",
            format!("---\na: {}1{}\n---\n\nhi\n", "[".repeat(n), "]".repeat(n)),
        ),
        (
            "mediawiki",
            format!("{}x{}", "[[".repeat(n / 2), "]]".repeat(n / 2)),
        ),
        (
            "typst",
            format!("{}x{}", "#quote[".repeat(n), "]".repeat(n)),
        ),
        (
            "djot",
            format!("{}x\n{}", "::: a\n".repeat(n), ":::\n".repeat(n)),
        ),
        (
            "asciidoc",
            format!("{}x\n{}", "====\n".repeat(n / 2), "====\n".repeat(n / 2)),
        ),
        (
            "bibtex",
            format!("@article{{k, title={}x{}}}\n", "{".repeat(n), "}".repeat(n)),
        ),
        ("org", format!("{} heading\n", "*".repeat(n))),
    ];

    for (fmt, payload) in cases {
        let _ = convert_str(fmt, "html", payload.as_bytes());
    }
}

#[test]
fn pathological_inputs_and_unicode_edge_cases_stay_bounded() {
    let cases: [(&str, Vec<u8>); 10] = [
        ("markdown", "\\".repeat(25_000).into_bytes()),
        ("rst", "\\".repeat(25_000).into_bytes()),
        ("markdown", "[a](".repeat(5_000).into_bytes()),
        ("markdown", "*a _b **c ".repeat(3_000).into_bytes()),
        ("commonmark", "*a _b **c ".repeat(5_000).into_bytes()),
        (
            "html",
            b"<table><tr><td colspan='1000000' rowspan='1000000'>x</td></tr></table>".to_vec(),
        ),
        ("markdown", b"# Hi\n\xff\xfe\x80\xc0\xaf\nend\n".to_vec()),
        (
            "markdown",
            format!("Hi\0{}RTL\u{202c} \u{1D543}\u{1F468}\u{200D}\u{1F469}\n", "\u{200D}".repeat(5_000))
                .into_bytes(),
        ),
        (
            "json",
            br#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"\uD800"}]}]}"#
                .to_vec(),
        ),
        (
            "markdown",
            format!("# H {{{}}}\n", " .c".repeat(15_000)).into_bytes(),
        ),
    ];

    for (fmt, payload) in cases {
        let _ = convert_str(fmt, "html", &payload);
    }
}

#[test]
fn hostile_archives_huge_merges_and_xxe_are_rejected_safely() {
    let content_types_docx = br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels_docx = br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

    // 1. DOCX zip bomb (40 MiB uncompressed payload inside tiny deflated archive; ratio > 1000:1)
    let mut bomb_xml = Vec::from(
        br#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>"#,
    );
    bomb_xml.resize(bomb_xml.len() + 40 * 1024 * 1024, b'A');
    bomb_xml.extend_from_slice(b"</w:t></w:r></w:p></w:body></w:document>");
    let docx_bomb = build_deflated_zip(&[
        ("[Content_Types].xml", content_types_docx),
        ("_rels/.rels", rels_docx),
        ("word/document.xml", &bomb_xml),
    ]);
    assert!(
        convert_str("docx", "plain", &docx_bomb).is_err(),
        "DOCX zip bomb must be rejected"
    );

    // 2. DOCX huge gridSpan
    let huge_span_xml = br#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="9999999"/></w:tcPr><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#;
    let docx_huge = build_stored_zip(&[
        ("[Content_Types].xml", content_types_docx),
        ("_rels/.rels", rels_docx),
        ("word/document.xml", huge_span_xml),
    ]);
    assert!(
        convert_str("docx", "html", &docx_huge).is_err(),
        "DOCX huge gridSpan must be rejected"
    );

    // 3. ODT 1M repeated rows/cols
    let odt_bomb = build_stored_zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        (
            "content.xml",
            br#"<?xml version="1.0"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:text><table:table><table:table-row table:number-rows-repeated="1000000"><table:table-cell table:number-columns-repeated="1000000" table:number-columns-spanned="1000000"><text:p>x</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#,
        ),
    ]);
    assert!(
        convert_str("odt", "html", &odt_bomb).is_err(),
        "ODT huge repeat/span must be rejected"
    );

    // 4. XLSX huge mergeCell extent
    let xlsx_bomb = build_stored_zip(&[
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
        ),
        (
            "xl/workbook.xml",
            br#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            br#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>hi</t></is></c><c r="XFD1048576" t="inlineStr"><is><t>far</t></is></c></row></sheetData><mergeCells count="1"><mergeCell ref="A1:XFD1048576"/></mergeCells></worksheet>"#,
        ),
    ]);
    assert!(
        convert_str("xlsx", "markdown", &xlsx_bomb).is_err(),
        "XLSX huge mergeCell must be rejected"
    );

    // 5. EPUB path traversal
    let epub_trav = build_stored_zip(&[(
        "META-INF/container.xml",
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="../../../etc/passwd" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    )]);
    assert!(
        convert_str("epub", "plain", &epub_trav).is_err(),
        "EPUB path traversal must be rejected"
    );

    // 6. XXE & Billion Laughs across XML readers
    let xxe = br#"<?xml version="1.0"?><!DOCTYPE article [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><article><para>&xxe;</para></article>"#;
    for fmt in ["docbook", "jats", "fb2", "opml", "endnotexml"] {
        assert!(
            convert_str(fmt, "plain", xxe).is_err(),
            "XXE in {fmt} must be rejected"
        );
    }

    // 7. Truncated ZIP archives across all archive readers
    let corrupt = b"PK\x03\x04\x14\x00corrupt_truncated";
    for fmt in ["docx", "epub", "odt", "xlsx", "pptx"] {
        assert!(
            convert_str(fmt, "plain", corrupt).is_err(),
            "corrupt {fmt} archive must return a clean error"
        );
    }
}

#[test]
fn sandbox_blocks_local_includes_across_readers() {
    let secret_canary = "TOP_SECRET_SANDBOX_CANARY";
    let cases = [
        ("rst", ".. include:: secret.txt\n"),
        ("org", "#+INCLUDE: \"secret.txt\"\n"),
        ("asciidoc", "include::secret.txt[]\n"),
        ("typst", "#include \"secret.txt\"\n"),
        ("typst", "#read(\"secret.txt\")\n"),
    ];
    for (fmt, input) in cases {
        let mut options = PipelineOptions::new(CompatMode::Native, "plain");
        options.from = Some(fmt.into());
        let mut ctx = sandbox_ctx(&[("secret.txt", secret_canary.as_bytes())]);
        if let Ok(result) = convert_bytes(input.as_bytes(), None, &options, &mut ctx) {
            let out = String::from_utf8_lossy(&result.output.into_bytes()).into_owned();
            assert!(
                !out.contains(secret_canary),
                "sandbox leaked secret.txt in {fmt}: {out}"
            );
        }
    }
}

#[test]
fn merged_header_table_with_footnotes_roundtrips_html_and_docx() {
    fn text_cell(s: &str, note: Option<&str>, row_span: i64, col_span: i64) -> Cell {
        let mut inlines = vec![Inline::Str(Text::from(s))];
        if let Some(n) = note {
            inlines.push(Inline::Note(vec![Block::Para(vec![Inline::Str(
                Text::from(n),
            )])]));
        }
        Cell {
            attr: Attr::default(),
            align: Alignment::AlignDefault,
            row_span,
            col_span,
            content: vec![Block::Plain(inlines)],
        }
    }

    let table = Table {
        attr: Attr::new("tbl-merged", vec![], vec![]),
        caption: Caption {
            short: None,
            long: vec![Block::Plain(vec![
                Inline::Str(Text::from("Revenue")),
                Inline::Note(vec![Block::Para(vec![Inline::Str(Text::from(
                    "Caption footnote",
                ))])]),
            ])],
        },
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignLeft,
                width: ColWidth::ColWidth(0.25),
            },
            ColSpec {
                align: Alignment::AlignRight,
                width: ColWidth::ColWidth(0.25),
            },
            ColSpec {
                align: Alignment::AlignRight,
                width: ColWidth::ColWidth(0.25),
            },
            ColSpec {
                align: Alignment::AlignRight,
                width: ColWidth::ColWidth(0.25),
            },
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        text_cell("Region", None, 2, 1),
                        text_cell("FY2025", Some("Header footnote"), 1, 2),
                        text_cell("Total", None, 2, 1),
                    ],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![text_cell("H1", None, 1, 1), text_cell("H2", None, 1, 1)],
                },
            ],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 1,
            head: vec![],
            body: vec![
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        text_cell("EMEA", None, 2, 1),
                        text_cell("120M", Some("Cell footnote 1"), 1, 1),
                        text_cell("140M", None, 1, 1),
                        text_cell("260M", None, 1, 1),
                    ],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        text_cell("125M", None, 1, 1),
                        text_cell("150M", Some("Cell footnote 2"), 1, 1),
                        text_cell("275M", None, 1, 1),
                    ],
                },
            ],
        }],
        foot: TableFoot {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![
                    text_cell("Grand Total", None, 1, 3),
                    text_cell("535M", Some("Footer footnote"), 1, 1),
                ],
            }],
        },
    };

    let mut meta = Meta::default();
    meta.insert(
        "title",
        MetaValue::MetaInlines(vec![Inline::Str(Text::from("Merged Table Test"))]),
    );
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Table(Box::new(table))],
    };
    let ast_json = weavon::ast::json::to_json(&doc).into_bytes();

    // HTML output preserves rowspan, colspan, and every footnote
    let html_out = convert_str("json", "html", &ast_json).expect("HTML write succeeds");
    let html = String::from_utf8(html_out.into_bytes()).unwrap();
    assert!(html.contains(r#"rowspan="2""#), "{html}");
    assert!(html.contains(r#"colspan="2""#), "{html}");
    assert!(html.contains(r#"colspan="3""#), "{html}");
    for expected in [
        "Caption footnote",
        "Header footnote",
        "Cell footnote 1",
        "Cell footnote 2",
        "Footer footnote",
    ] {
        assert!(html.contains(expected), "missing {expected} in HTML");
    }

    // DOCX write + round-trip read preserves table content and footnotes
    let docx_out = convert_str("json", "docx", &ast_json).expect("DOCX write succeeds");
    let docx_bytes = docx_out.into_bytes();
    assert!(docx_bytes.len() > 1000);

    let rt_html = String::from_utf8(
        convert_str("docx", "html", &docx_bytes)
            .expect("DOCX round-trip succeeds")
            .into_bytes(),
    )
    .unwrap();
    for expected in [
        "Region",
        "FY2025",
        "EMEA",
        "120M",
        "535M",
        "Header footnote",
        "Cell footnote 1",
        "Cell footnote 2",
        "Footer footnote",
    ] {
        assert!(
            rt_html.contains(expected),
            "missing {expected} in DOCX round-trip: {rt_html}"
        );
    }
}

#[test]
fn notion_confluence_and_gdocs_importers_parse_cleanly() {
    let notion = b"# Page\n\n<aside>\nCallout body\n</aside>\n\n<details><summary>More</summary>\nHidden\n</details>\n";
    let notion_html =
        String::from_utf8(convert_str("notion", "html", notion).unwrap().into_bytes()).unwrap();
    assert!(notion_html.contains("Callout body"), "{notion_html}");

    let confluence = br#"<ac:structured-macro ac:name="info"><ac:rich-text-body><p>Info note</p></ac:rich-text-body></ac:structured-macro><ac:structured-macro ac:name="code"><ac:parameter ac:name="language">rust</ac:parameter><ac:plain-text-body><![CDATA[fn main() {}]]></ac:plain-text-body></ac:structured-macro>"#;
    let conf_md = String::from_utf8(
        convert_str("confluence", "markdown", confluence)
            .unwrap()
            .into_bytes(),
    )
    .unwrap();
    assert!(conf_md.contains("Info note"), "{conf_md}");
    assert!(conf_md.contains("fn main()"), "{conf_md}");

    let gdocs = br#"<html><head><style>.c1{font-weight:700}.c2{font-style:italic}</style></head><body class="c0 doc-content"><p class="title"><span>Doc Title</span></p><p><span class="c1">Bold</span> and <span class="c2">Italic</span></p></body></html>"#;
    let gdocs_md =
        String::from_utf8(convert_str("html", "markdown", gdocs).unwrap().into_bytes()).unwrap();
    assert!(gdocs_md.contains("**Bold**"), "{gdocs_md}");
    assert!(gdocs_md.contains("*Italic*"), "{gdocs_md}");
}
