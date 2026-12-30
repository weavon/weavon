//! Format and reduction regression tests for `weavon-report-shrink`.

#![allow(
    clippy::unwrap_used,
    reason = "regression tests assert on concrete fixtures"
)]

mod support;

use std::collections::BTreeSet;
use std::io::Write;
use support::{BaseCodec, fuel, read_part, read_zip, session};
use weavon_base::deflate::{Encoding, encode_zlib};
use weavon_opc_kernel::{opc::Package, xml_ns::XmlDoc};
use weavon_report_shrink::{Format::*, InvocationContext::LocalCli, ShrinkError::*, *};

const PIN: Signature = Signature {
    target: Plain,
    stage: Stage::Read,
    code: FaultCode::Parse,
    class: 1,
    site: 9,
};

#[derive(Default)]
struct Scan(Vec<String>);
impl RedactVerifier for Scan {
    fn scan(&mut self, s: &str) -> Result<Redactions, ShrinkError> {
        self.0.push(s.into());
        Ok(Redactions::default())
    }
}

struct Oracle<F>(F);
impl<F: FnMut(&[u8]) -> bool> FaultOracle for Oracle<F> {
    fn run(&mut self, b: &[u8]) -> FaultPredicate {
        if (self.0)(b) {
            FaultPredicate::Reproduced(PIN)
        } else {
            FaultPredicate::Clean
        }
    }
    fn expired(&mut self) -> bool {
        false
    }
}

fn run(
    format: Format,
    data: &[u8],
    mut keep: impl FnMut(&[u8]) -> bool,
) -> Result<(Vec<u8>, Scan), ShrinkError> {
    let mut scan = Scan::default();
    let mut f = fuel();
    let out = shrink(
        LocalCli,
        format,
        || Ok(data),
        MAX_TRIALS,
        &mut f,
        &mut BaseCodec::default(),
        &mut Oracle(|b: &[u8]| b == data || keep(b)),
        &mut scan,
    );
    assert_eq!(f.depth(), 0);
    let bundle = out?;
    let entries = read_zip(bundle.bytes()).unwrap();
    assert!(entries[0].1.len() < data.len());
    Ok((entries[0].1.clone(), scan))
}

#[test]
fn reduction_candidates_are_unique_and_replays_are_exact() {
    let mut html = String::from("<div><section><article>");
    for i in 0..320 {
        html.push_str(if i % 16 == 0 {
            "<blockquote>alpha</blockquote>"
        } else {
            "<p>alpha</p>"
        });
    }
    html.push_str("</article></section></div>");
    let mut history = Vec::new();
    let bundle = shrink(
        LocalCli,
        Html,
        || Ok(html.as_bytes()),
        MAX_TRIALS,
        &mut fuel(),
        &mut BaseCodec::default(),
        &mut Oracle(|b: &[u8]| {
            history.push(b.to_vec());
            std::str::from_utf8(b)
                .unwrap()
                .matches("<blockquote>")
                .count()
                >= 20
        }),
        &mut Scan::default(),
    )
    .unwrap();
    let output = read_zip(bundle.bytes()).unwrap();
    let case = &output[0].1;
    let s = std::str::from_utf8(case).unwrap();
    assert_eq!(s.matches("<blockquote>").count(), 20);
    assert!(!s.contains("<p>"));
    assert!(history[..3].iter().all(|b| b == html.as_bytes()));
    assert!(history[history.len() - 3..].iter().all(|b| b == case));
    let cuts = &history[3..history.len() - 3];
    assert_eq!(cuts.iter().collect::<BTreeSet<_>>().len(), cuts.len());
    assert!(cuts.iter().any(|b| b == case));
    assert!(history.len() < MAX_TRIALS / 2);
    assert_eq!(bundle.trials(), history.len());
    println!(
        "calls={} distinct_rebuild_and_cuts={} original=3 final=3",
        history.len(),
        cuts.len()
    );
}

#[test]
fn text_payloads_are_distinct_from_grammar() {
    for (kind, input) in [
        (Latex, r"\section{The report section title}"),
        (Html, "<table><tr><td>table content</td></tr></table>"),
        (
            Json,
            r#"{"status":"false","active":false,"title":"report version"}"#,
        ),
        (
            Plain,
            "The document format is false. See annual-report.bin for the version in bytes.",
        ),
    ] {
        run(kind, input.as_bytes(), |b| {
            b.len() >= 5 || kind == Plain && !b.is_empty()
        })
        .unwrap();
    }
    for (kind, input) in [
        (Html, "<p data-note=synthetic>alpha</p>"),
        (Html, "<p><![CDATA[synthetic]]></p>"),
        (Markdown, "~~~synthetic\nalpha\n~~~\n"),
        (Latex, r"\verb!synthetic!"),
        (
            Latex,
            r"\author{synthetic}\begin{document}Alpha\end{document}",
        ),
    ] {
        let (case, _) = run(kind, input.as_bytes(), |_| true).unwrap();
        let text = String::from_utf8(case).unwrap();
        assert!(
            !text.contains("synthetic") && !text.to_ascii_lowercase().contains("alpha"),
            "{input} -> {text}"
        );
    }
}

#[test]
fn delimiters_spans_and_all_void_tags_survive() {
    let latex = r"\documentclass[12pt]{article}\usepackage{tabularx}\author{Quincefield}\begin{document}\begin{tabular}[t]{cc}\verb!redacted! & value\end{tabular}\end{document}";
    let (case, _) = run(Latex, latex.as_bytes(), |b| {
        let s = std::str::from_utf8(b).unwrap();
        s.contains(r"\verb|w|")
            && s.contains("[t]{cc}")
            && s.starts_with(r"\documentclass{article}")
    })
    .unwrap();
    assert!(!String::from_utf8(case).unwrap().contains("Quincefield"));
    let html = r#"<table><tr><td title="don't >" ROWSPAN = "2" colspan=3>body<area alt=note><embed src=x><param name=abc><track src=foo></td></tr></table>"#;
    run(Html, html.as_bytes(), |b| {
        let s = std::str::from_utf8(b).unwrap();
        [
            "rowspan=", "colspan=", "<area/>", "<embed/>", "<param/>", "<track/>",
        ]
        .iter()
        .all(|v| s.contains(v))
    })
    .unwrap();
}

#[test]
fn maximum_input_and_short_budgets() {
    let data = b"ABCdef01+/FOO123def4560000".repeat(MAX_INPUT / 26 + 1);
    let data = &data[..MAX_INPUT];
    let mut f = fuel();
    let result = shrink(
        LocalCli,
        Plain,
        || Ok(data),
        MAX_TRIALS,
        &mut f,
        &mut BaseCodec::default(),
        &mut Oracle(|b: &[u8]| b.len() == MAX_INPUT || b.contains(&b'w')),
        &mut Scan::default(),
    )
    .unwrap();
    assert_eq!(read_zip(result.bytes()).unwrap()[0].1, b"w\n\n");
    println!(
        "input_bytes={} fuel_bytes={}",
        data.len(),
        (512 << 20) - f.bytes_left()
    );
    let mut tight = Fuel::new(224, usize::MAX, 64);
    assert_eq!(
        shrink(
            LocalCli,
            Plain,
            || Ok("alpha@beta.org"),
            MAX_TRIALS,
            &mut tight,
            &mut BaseCodec::default(),
            &mut Oracle(|_: &[u8]| true),
            &mut Scan::default()
        )
        .unwrap_err(),
        Limit
    );
    assert_eq!(tight.depth(), 0);
    let mut scan = Scan::default();
    let mut calls = 0;
    let stopped = shrink(
        LocalCli,
        Json,
        || Ok("[12345]"),
        7,
        &mut fuel(),
        &mut BaseCodec::default(),
        &mut Oracle(|b: &[u8]| {
            calls += 1;
            b.len() >= 3
        }),
        &mut scan,
    );
    assert_eq!(stopped.unwrap_err(), Limit);
    assert_eq!(calls, 5);
    assert!(scan.0.is_empty());
}

fn stream(data: &[u8], extra: &str, length: &str) -> Vec<u8> {
    let mut buf = format!("<< /Length {length} {extra} >>\nstream\n").into_bytes();
    buf.extend(data);
    buf.extend(b"\nendstream");
    buf
}

fn objects(body: &[u8]) -> Vec<Vec<u8>> {
    vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> /Contents 4 0 R >>"
            .to_vec(),
        stream(body, "", &body.len().to_string()),
    ]
}

fn pdf(objects: &[Vec<u8>], modern: bool, pad: usize) -> Vec<u8> {
    let mut data = b"%PDF-1.7\n%".to_vec();
    data.extend(std::iter::repeat_n(b'X', pad));
    data.push(b'\n');
    let mut offsets = vec![0];
    for (i, object) in objects.iter().enumerate() {
        offsets.push(data.len());
        writeln!(data, "{} 0 obj", i + 1).unwrap();
        data.extend(object);
        data.extend(b"\nendobj\n");
    }
    let at = data.len();
    let n = offsets.len();
    if modern {
        offsets.push(at);
        let mut bytes = Vec::new();
        for (index, &pos) in offsets.iter().enumerate() {
            bytes.push(u8::from(index != 0));
            bytes.extend((pos as u32).to_be_bytes());
            bytes.extend((if index == 0 { u16::MAX } else { 0 }).to_be_bytes());
        }
        let encoded = encode_zlib(&bytes, Encoding::Fixed, &mut fuel()).unwrap();
        let dict = format!(
            "/Type /XRef /Root 1 0 R /Size {} /W [1 4 2] /Index [0 2 2 {}] /Filter [ /FlateDecode ]",
            n + 1,
            n - 1
        );
        writeln!(data, "{n} 0 obj").unwrap();
        data.extend(stream(&encoded, &dict, &encoded.len().to_string()));
        data.extend(b"\nendobj\n");
    } else {
        writeln!(
            data,
            "xref\n0 2\n0000000000 65535 f \n{:010} 00000 n \n2 {}",
            offsets[1],
            n - 2
        )
        .unwrap();
        for pos in &offsets[2..] {
            writeln!(data, "{pos:010} 00000 n ").unwrap();
        }
        writeln!(data, "trailer\n<< /Root 1 0 R /Size {n} >>").unwrap();
    }
    writeln!(data, "startxref\n{at}\n%%EOF").unwrap();
    data
}

#[test]
fn classic_and_stream_xrefs_indirect_length_and_decoded_operators() {
    let raw = b"/Span << /MCID 9 /ActualText (Downstream endobj) >> BDC BT /F1 12 Tf (pages) Tj [(length) 3 (count)] TJ ET EMC";
    let zipped = encode_zlib(raw, Encoding::Fixed, &mut fuel()).unwrap();
    let mut list = objects(raw);
    list[3] = stream(&zipped, "/Filter [ /FlateDecode ]", "5 0 R");
    list.push(zipped.len().to_string().into_bytes());
    for modern in [true, false] {
        let data = pdf(&list, modern, 1500);
        let (_, seen) = run(Pdf, &data, |b| {
            let text = String::from_utf8_lossy(b);
            text.contains("/Filter /FlateDecode") && text.contains("/Font")
        })
        .unwrap();
        assert!(seen.0.iter().any(|v| v.contains("BT") && v.contains("ET")));
        let mut full = Vec::<u8>::new();
        let mut scan = Scan::default();
        let result = shrink(
            LocalCli,
            Pdf,
            || Ok(&data),
            MAX_TRIALS,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut Oracle(|b: &[u8]| {
                if b == data {
                    return true;
                }
                if full.is_empty() {
                    full.extend(b);
                }
                b == full
            }),
            &mut scan,
        )
        .unwrap();
        assert_eq!(read_zip(result.bytes()).unwrap()[0].1, full);
        assert!(
            scan.0
                .iter()
                .any(|s| s.contains("BDC") && s.contains("EMC") && s.contains("TJ"))
        );
        assert_eq!(scan.0.iter().filter(|s| *s == "w").count(), 2);
        assert!(scan.0.iter().any(|s| s == "ww"));
    }
}

#[test]
fn incremental_update_wins_and_numeric_constants_do_not_collide() {
    let old = objects(b"q Q");
    for size in [535, 612, 792, 65535] {
        let mut data = pdf(&old, false, 0);
        data.resize(size, b' ');
        assert_eq!(data.len(), size);
        run(Pdf, &data, |_| true).unwrap();
    }
    let mut data = pdf(&old, false, 1024);
    let prev = std::str::from_utf8(&data)
        .unwrap()
        .split("startxref\n")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    let at = data.len();
    data.extend(b"4 0 obj\n");
    data.extend(stream(b"1 1 8 9 re f", "", "12"));
    data.extend(b"\nendobj\n");
    let start = data.len();
    writeln!(data, "xref\n4 1\n{at:010} 00000 n \ntrailer\n<< /Size 5 /Root 1 0 R /Prev {prev} >>\nstartxref\n{start}\n%%EOF").unwrap();
    run(Pdf, &data, |b| b.windows(3).any(|s| s == b" re")).unwrap();
}

#[test]
fn pdf_inventory_and_errors() {
    for encoded_name in [
        r"<7265706f72742e6a736f6e>",
        r"<feff007200650070006f00720074002e006a0073006f006e>",
        r"(\162eport\056json)",
        r"(\376\377\000r\000e\000p\000o\000r\000t\000.\000j\000s\000o\000n)",
    ] {
        let source = pdf(
            &objects(format!("BT {encoded_name} Tj ET").as_bytes()),
            false,
            800,
        );
        let (case, _) = run(Pdf, &source, |_| true).unwrap();
        assert!(
            !case
                .windows(11)
                .any(|w| w.eq_ignore_ascii_case(b"report.json")),
            "{encoded_name}"
        );
    }
    let mut list = objects(b"q Q");
    list[0] = b"<< /Type /Catalog /Pages 2 0 R /Metadata 5 0 R >>".to_vec();
    let xmp = encode_zlib(b"<name>report.json</name>", Encoding::Fixed, &mut fuel()).unwrap();
    list.push(stream(
        &xmp,
        "/Type /Metadata /Subtype /XML /Filter /FlateDecode",
        &xmp.len().to_string(),
    ));
    let (case, _) = run(Pdf, &pdf(&list, false, 900), |_| true).unwrap();
    assert!(
        !case
            .windows(11)
            .any(|w| w.eq_ignore_ascii_case(b"report.json"))
    );
    for broken in [
        "<< /Type /PageMode >>",
        "<< /Type /PageLabels >>",
        "<< /Type /Pages /Kids [2 0 R] >>",
    ] {
        let mut list = objects(b"q Q");
        list[2] = broken.as_bytes().to_vec();
        assert_eq!(
            run(Pdf, &pdf(&list, false, 900), |_| true).err(),
            Some(Unsafe)
        );
    }
}

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const X: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn package(parts: &[(&str, String)], target: Option<&str>) -> Vec<u8> {
    let mut op = Package::new();
    let mut s = session();
    for (name, xml) in parts {
        op.put_part(name, "application/xml", xml.as_bytes(), &mut s)
            .unwrap();
    }
    op.add_relationship(
        None,
        &format!("{REL}/officeDocument"),
        parts[0].0,
        false,
        &mut s,
    )
    .unwrap();
    if let Some(target) = target {
        op.add_relationship(
            Some(parts[0].0),
            &format!("{REL}/hyperlink"),
            target,
            true,
            &mut s,
        )
        .unwrap();
    }
    let mut data = op.write_bytes(&mut s).unwrap();
    let end = data.len();
    data[end - 2..].copy_from_slice(&4096u16.to_le_bytes());
    data.resize(end + 4096, b'a');
    data
}

fn office_case(kind: Format, parts: &[(&str, String)]) -> Vec<u8> {
    let data = package(parts, None);
    let mut first = Vec::<u8>::new();
    let (case, _) = run(kind, &data, |b| {
        if first.is_empty() {
            first.extend(b);
        }
        b == first
    })
    .unwrap();
    let mut s = session();
    let result = Package::open(case.as_slice(), &mut s).unwrap();
    for part in result.entries() {
        let bytes = part.read(&mut session()).unwrap();
        XmlDoc::parse(&bytes, &mut fuel()).unwrap();
    }
    case
}

fn xml(case: &[u8], name: &str) -> String {
    let mut s = session();
    let p = Package::open(case, &mut s).unwrap();
    String::from_utf8(read_part(&p, name).unwrap()).unwrap()
}

#[test]
fn office_parts_namespaces_and_ids() {
    let word = |tag: &str, content: &str| format!(r#"<w:{tag} xmlns:w="{W}">{content}</w:{tag}>"#);
    let doc = office_case(
        Docx,
        &[
            (
                "Word/Document.XML",
                word(
                    "document",
                    r#"<w:body><w:p><w:bookmarkStart w:id="111"/><w:bookmarkEnd w:id="111"/><w:bookmarkStart w:id="777"/><w:bookmarkEnd w:id="777"/></w:p></w:body>"#,
                ),
            ),
            (
                "word/styles.xml",
                word(
                    "styles",
                    r#"<w:style w:styleId="a"/><w:style w:styleId="b"/>"#,
                ),
            ),
            (
                "word/numbering.xml",
                word("numbering", "<w:abstractNum/><w:num/>"),
            ),
            ("word/footnotes.xml", word("footnotes", "<w:footnote/>")),
            ("word/endnotes.xml", word("endnotes", "<w:endnote/>")),
            ("word/header5.xml", word("hdr", "<w:p/>")),
            ("word/footer6.xml", word("ftr", "<w:p/>")),
        ],
    );
    for id in 0..2 {
        assert!(xml(&doc, "word/styles.xml").contains(&format!(r#"w:styleId="w{id}""#)));
        assert_eq!(
            xml(&doc, "word/document.xml")
                .matches(&format!(r#"w:id="{id}""#))
                .count(),
            2
        );
    }
    for (path, tag) in [
        ("numbering", "abstractNum"),
        ("footnotes", "footnote"),
        ("endnotes", "endnote"),
        ("header1", "hdr"),
        ("footer1", "ftr"),
    ] {
        assert!(xml(&doc, &format!("word/{path}.xml")).contains(&format!("<w:{tag}")));
    }
    let slides = office_case(
        Pptx,
        &[
            (
                "ppt/presentation.xml",
                format!(r#"<p:presentation xmlns:p="{P}"/>"#),
            ),
            (
                "ppt/slides/slide4.xml",
                format!(
                    r#"<p:sld xmlns:p="{P}"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="5"/></p:nvSpPr></p:sp><p:sp><p:nvSpPr><p:cNvPr id="7"/></p:nvSpPr></p:sp></p:spTree></p:cSld></p:sld>"#
                ),
            ),
            (
                "ppt/slideLayouts/slideLayout7.xml",
                format!(r#"<p:sldLayout xmlns:p="{P}"><p:cSld><p:spTree/></p:cSld></p:sldLayout>"#),
            ),
        ],
    );
    for id in 1..=2 {
        assert!(xml(&slides, "ppt/slides/slide1.xml").contains(&format!(r#"<p:cNvPr id="{id}""#)));
    }
    assert!(xml(&slides, "ppt/slideLayouts/slideLayout1.xml").contains("<p:spTree>"));
    let mut s = session();
    let slides_pkg = Package::open(slides.as_slice(), &mut s).unwrap();
    assert_eq!(
        slides_pkg
            .relationships(Some("ppt/slides/slide1.xml"))
            .unwrap()
            .links()[0]
            .target,
        "../slideLayouts/slideLayout1.xml"
    );
    let book = office_case(
        Xlsx,
        &[
            ("xl/workbook.xml", format!(r#"<workbook xmlns="{X}"/>"#)),
            (
                "XL/WORKSHEETS/SHEET1.XML",
                format!(
                    r#"<worksheet xmlns="{X}" xmlns:m="{M}"><sheetData><row><c><m:oMath><m:r><m:t>alpha</m:t></m:r></m:oMath></c></row></sheetData></worksheet>"#
                ),
            ),
        ],
    );
    let sheet = xml(&book, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<m:oMath>") && sheet.contains("xmlns:m="));
}

#[test]
fn office_relationships_and_attribute_inventory() {
    for (attr, target) in [
        (r#"w:val="synthetic""#, None),
        (r#"w:font="synthetic""#, None),
        ("", Some("synthetic")),
    ] {
        let xml_body =
            format!(r#"<w:document xmlns:w="{W}"><w:body><w:p {attr}/></w:body></w:document>"#);
        let data = package(&[("word/document.xml", xml_body)], target);
        let (case, _) = run(Docx, &data, |_| true).unwrap();
        let doc = xml(&case, "word/document.xml");
        assert!(!doc.contains("synthetic"), "{attr} {target:?} -> {doc}");
    }
}

#[test]
fn office_attributes_can_match_private_prose() {
    let doc = office_case(
        Docx,
        &[
            (
                "word/document.xml",
                format!(
                    r#"<w:document xmlns:w="{W}"><w:body><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:highlight w:val="yellow"/></w:rPr><w:sym w:font="Symbol"/><w:t>paragraph center yellow Symbol arabicPeriod inlineStr</w:t></w:r></w:p></w:body></w:document>"#
                ),
            ),
            (
                "word/styles.xml",
                format!(r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph"/></w:styles>"#),
            ),
        ],
    );
    assert!(xml(&doc, "word/styles.xml").contains(r#"w:type="paragraph""#));
    let body = xml(&doc, "word/document.xml");
    for attr in [
        r#"w:val="center""#,
        r#"w:val="yellow""#,
        r#"w:font="Symbol""#,
    ] {
        assert!(body.contains(attr));
    }
    assert!(body.contains("<w:t>w</w:t>"));
}

#[test]
fn spreadsheet_formulas_can_match_private_cells() {
    let book = office_case(
        Xlsx,
        &[
            ("xl/workbook.xml", format!(r#"<workbook xmlns="{X}"/>"#)),
            (
                "xl/worksheets/sheet1.xml",
                format!(
                    r#"<worksheet xmlns="{X}"><sheetData><row><c t="inlineStr"><is><t>average count inlineStr</t></is></c><c><f>AVERAGE(C3:C4)</f></c><c><f>COUNT(C3:C4)</f></c></row></sheetData><conditionalFormatting><cfRule><formula>COUNT(D5:D9)</formula></cfRule></conditionalFormatting></worksheet>"#
                ),
            ),
        ],
    );
    let sheet = xml(&book, "xl/worksheets/sheet1.xml");
    for token in [
        r#"<c t="inlineStr"><is><t>w</t>"#,
        "<f>AVERAGE(B1:B2)</f>",
        "<f>COUNT(B1:B2)</f>",
        "<formula>COUNT(B1:B2)</formula>",
    ] {
        assert!(sheet.contains(token));
    }
}

#[test]
fn real_tex_fixtures_rebuild_without_false_refusal() {
    fn collect_tex(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    collect_tex(&path, out);
                } else if path.extension().and_then(|e| e.to_str()) == Some("tex") {
                    out.push(path);
                }
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("weavon-tex/tests");
    let mut files = Vec::new();
    collect_tex(&root, &mut files);
    files.sort();
    assert!(
        files.len() >= 50,
        "expected >= 50 tex fixtures, got {}",
        files.len()
    );
    let mut passed = 0usize;
    let mut failures = Vec::new();
    for path in &files {
        let data = std::fs::read(path).unwrap();
        let mut f = fuel();
        let mut first = Vec::<u8>::new();
        let res = shrink(
            LocalCli,
            Latex,
            || Ok(data.as_slice()),
            MAX_TRIALS,
            &mut f,
            &mut BaseCodec::default(),
            &mut Oracle(|b: &[u8]| {
                if b == data.as_slice() {
                    return true;
                }
                if first.is_empty() {
                    first.extend_from_slice(b);
                }
                b == first.as_slice()
            }),
            &mut Scan::default(),
        );
        match res {
            Ok(_) => passed += 1,
            Err(err) => failures.push(format!("{}: {err:?}", path.display())),
        }
    }
    assert!(
        failures.is_empty(),
        "real tex fixtures failed ({passed}/{} passed): {:?}",
        files.len(),
        failures
    );
}
