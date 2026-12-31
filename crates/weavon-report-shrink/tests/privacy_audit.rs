//! Audit regressions for synthetic reduction privacy and format fidelity.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "audit regressions assert on concrete fixtures"
)]

mod support;

use std::collections::BTreeSet;
use std::io::Write;
use support::{BaseCodec, read_part, read_zip, session};
use weavon_opc_kernel::{opc::Package, xml_ns::XmlDoc};
use weavon_report_shrink::{
    FaultPredicate::{Clean, Reproduced},
    Format::*,
    InvocationContext::*,
    *,
};

const PIN: Signature = Signature {
    target: Plain,
    code: FaultCode::Parse,
    stage: Stage::Read,
    class: 1,
    site: 1,
};

struct Oracle<F> {
    f: F,
    calls: usize,
    seen: Vec<Vec<u8>>,
}

impl<F: FnMut(usize, &[u8]) -> FaultPredicate> Oracle<F> {
    fn new(f: F) -> Self {
        Self {
            f,
            calls: 0,
            seen: Vec::new(),
        }
    }
}

impl<F: FnMut(usize, &[u8]) -> FaultPredicate> FaultOracle for Oracle<F> {
    fn run(&mut self, bytes: &[u8]) -> FaultPredicate {
        self.calls += 1;
        self.seen.push(bytes.to_vec());
        (self.f)(self.calls, bytes)
    }
    fn expired(&mut self) -> bool {
        false
    }
}

#[derive(Default)]
struct RecordingVerifier {
    seen: Vec<String>,
}

impl RedactVerifier for RecordingVerifier {
    fn scan(&mut self, decoded: &str) -> Result<Redactions, ShrinkError> {
        self.seen.push(decoded.to_string());
        Ok(Redactions::default())
    }
}

fn big_fuel() -> Fuel {
    Fuel::new(512 << 20, usize::MAX, 96)
}

fn make_docx(doc_xml: &str) -> Vec<u8> {
    let mut s = session();
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut pkg = Package::new();
    pkg.put_part(
        "word/document.xml",
        "application/xml",
        doc_xml.as_bytes(),
        &mut s,
    )
    .unwrap();
    pkg.add_relationship(
        None,
        &format!("{rel}/officeDocument"),
        "word/document.xml",
        false,
        &mut s,
    )
    .unwrap();
    pkg.write_bytes(&mut s).unwrap()
}

fn make_xlsx(sheet_xml: &str, shared_xml: Option<&str>) -> Vec<u8> {
    let mut s = session();
    let x = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut pkg = Package::new();
    pkg.put_part(
        "xl/workbook.xml",
        "application/xml",
        format!(
            r#"<workbook xmlns="{x}" xmlns:r="{rel}"><sheets><sheet name="S1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
        )
        .as_bytes(),
        &mut s,
    )
    .unwrap();
    pkg.put_part(
        "xl/worksheets/sheet1.xml",
        "application/xml",
        sheet_xml.as_bytes(),
        &mut s,
    )
    .unwrap();
    pkg.add_relationship(
        None,
        &format!("{rel}/officeDocument"),
        "xl/workbook.xml",
        false,
        &mut s,
    )
    .unwrap();
    pkg.add_relationship(
        Some("xl/workbook.xml"),
        &format!("{rel}/worksheet"),
        "worksheets/sheet1.xml",
        false,
        &mut s,
    )
    .unwrap();
    if let Some(sst) = shared_xml {
        pkg.put_part(
            "xl/sharedStrings.xml",
            "application/xml",
            sst.as_bytes(),
            &mut s,
        )
        .unwrap();
        pkg.add_relationship(
            Some("xl/workbook.xml"),
            &format!("{rel}/sharedStrings"),
            "sharedStrings.xml",
            false,
            &mut s,
        )
        .unwrap();
    }
    pkg.write_bytes(&mut s).unwrap()
}

fn make_pdf(stream_body: &str, info_dict: Option<&str>) -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut pos = Vec::new();
    let mut obj = |n: usize, body: &[u8]| {
        pos.push(bytes.len());
        writeln!(bytes, "{n} 0 obj").unwrap();
        bytes.extend_from_slice(body);
        bytes.extend_from_slice(b"\nendobj\n");
    };
    obj(1, b"<< /Type /Catalog /Pages 2 0 R >>");
    obj(2, b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>");
    obj(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> /Contents 4 0 R >>",
    );
    let data = stream_body.as_bytes();
    let mut stream = format!("<< /Length {} >>\nstream\n", data.len()).into_bytes();
    stream.extend_from_slice(data);
    stream.extend_from_slice(b"\nendstream");
    obj(4, &stream);
    if let Some(info) = info_dict {
        obj(5, info.as_bytes());
    }
    let xref = bytes.len();
    let count = pos.len() + 1;
    writeln!(bytes, "xref\n0 {count}\n0000000000 65535 f ").unwrap();
    for p in pos {
        writeln!(bytes, "{p:010} 00000 n ").unwrap();
    }
    let info_ref = if info_dict.is_some() {
        " /Info 5 0 R"
    } else {
        ""
    };
    writeln!(
        bytes,
        "trailer\n<< /Size {count} /Root 1 0 R{info_ref} >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    bytes
}

#[test]
fn mf1_common_english_words_must_not_trigger_unsafe() {
    let input = b"Inspect the annual report format and version.\n";
    let mut oracle = Oracle::new(|_, b| if b.is_empty() { Clean } else { Reproduced(PIN) });
    let result = shrink(
        LocalCli,
        Plain,
        || Ok(input.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut oracle,
        &mut RecordingVerifier::default(),
    );
    assert!(
        result.is_ok(),
        "ordinary English words caused false refusal: {result:?}"
    );
}

#[test]
fn mf1_source_length_matching_format_constants_must_not_refuse() {
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let mut docx = make_docx(&format!(
        r#"<w:document xmlns:w="{w}"><w:body><w:p><w:r><w:t>Hello alpha</w:t></w:r></w:p></w:body></w:document>"#
    ));
    let pad = 2006usize.checked_sub(docx.len()).unwrap();
    let comment_len_pos = docx.len() - 2;
    docx[comment_len_pos..].copy_from_slice(&(pad as u16).to_le_bytes());
    docx.extend(std::iter::repeat_n(b'x', pad));
    assert_eq!(docx.len(), 2006);

    let mut oracle = Oracle::new(|_, _| Reproduced(PIN));
    let result = shrink(
        LocalCli,
        Docx,
        || Ok(docx.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut oracle,
        &mut RecordingVerifier::default(),
    );
    assert!(
        result.is_ok(),
        "2006-byte DOCX falsely refused due to OOXML 2006 namespace collision: {result:?}"
    );
}

#[test]
fn mf2_opc_rebuilt_xml_must_declare_every_emitted_namespace() {
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let a = "http://schemas.openxmlformats.org/drawingml/2006/main";
    let docx = make_docx(&format!(
        r#"<w:document xmlns:w="{w}" xmlns:a="{a}"><w:body><w:p><a:graphic><a:graphicData/></a:graphic></w:p></w:body></w:document>"#
    ));
    let mut oracle = Oracle::new(|_, bytes| {
        let mut s = session();
        let Ok(pkg) = Package::open(bytes, &mut s) else {
            return Clean;
        };
        let Ok(data) = read_part(&pkg, "word/document.xml") else {
            return Clean;
        };
        if XmlDoc::parse(&data, &mut big_fuel()).is_ok()
            && std::str::from_utf8(&data).unwrap().contains("graphic")
        {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let result = shrink(
        LocalCli,
        Docx,
        || Ok(docx.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut oracle,
        &mut RecordingVerifier::default(),
    );
    let rebuilt_entries = read_zip(&oracle.seen[3]).unwrap();
    let rebuilt_doc = rebuilt_entries
        .iter()
        .find(|(name, _)| name == "word/document.xml")
        .unwrap();
    let xml_check = XmlDoc::parse(&rebuilt_doc.1, &mut big_fuel());
    assert!(
        result.is_ok() && xml_check.is_ok(),
        "DOCX with DrawingML rebuilt invalid XML ({xml_check:?}) and returned {result:?}"
    );
}

#[test]
fn mf3_inventory_cap_must_not_reject_270kb_input() {
    let mut token = String::with_capacity(270_000);
    let mut state = 0x1234_5678u32;
    let alphabet = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    for _ in 0..270_000 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        token.push(alphabet[(state as usize >> 16) % alphabet.len()] as char);
    }
    let mut oracle = Oracle::new(|_, _| Reproduced(PIN));
    let result = shrink(
        LocalCli,
        Plain,
        || Ok(token.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut oracle,
        &mut RecordingVerifier::default(),
    );
    assert!(
        result.is_ok(),
        "270 KB input (0.4% of 64 MiB MAX_INPUT) failed with {result:?} after {} oracle calls",
        oracle.calls
    );
}

#[test]
fn mf4_tree_reduce_must_not_repeat_candidates_or_blow_trial_cap() {
    let mut html = String::from("<div><section><article>");
    for i in 0..320 {
        if i % 16 == 0 {
            html.push_str("<blockquote>alpha</blockquote>");
        } else {
            html.push_str("<p>alpha</p>");
        }
    }
    html.push_str("</article></section></div>");
    let mut oracle = Oracle::new(|_, b| {
        let s = std::str::from_utf8(b).unwrap_or("");
        if s.matches("<blockquote>").count() >= 20 || b == html.as_bytes() {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let result = shrink(
        LocalCli,
        Html,
        || Ok(html.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut oracle,
        &mut RecordingVerifier::default(),
    );
    let bundle = result.unwrap();
    let entries = read_zip(bundle.bytes()).unwrap();
    assert_eq!(entries[0].0, "case.html");
    let n = oracle.seen.len();
    assert!(oracle.seen[..3].iter().all(|b| b == html.as_bytes()));
    assert!(oracle.seen[n - 3..].iter().all(|b| b == &entries[0].1));
    let cuts = &oracle.seen[3..n - 3];
    let unique_cuts: BTreeSet<_> = cuts.iter().collect();
    assert_eq!(unique_cuts.len(), cuts.len());
}

#[test]
fn mf5_pdf_valid_stream_dictionary_endobj_and_verifier_coverage() {
    let pdf_downstream = make_pdf(
        "BT /F1 12 Tf (hello alpha) Tj ET",
        Some("<< /Title (Downstream alpha) >>"),
    );
    let mut o1 = Oracle::new(|_, _| Reproduced(PIN));
    let r1 = shrink(
        LocalCli,
        Pdf,
        || Ok(pdf_downstream.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o1,
        &mut RecordingVerifier::default(),
    );

    let pdf_endobj = make_pdf("BT /F1 12 Tf (hello endobj alpha) Tj ET", None);
    let mut o2 = Oracle::new(|_, _| Reproduced(PIN));
    let r2 = shrink(
        LocalCli,
        Pdf,
        || Ok(pdf_endobj.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o2,
        &mut RecordingVerifier::default(),
    );

    let pdf_gfx = make_pdf("q 1 1 8 9 re 0.5 g f Q", None);
    let mut o3 = Oracle::new(|_, _| Reproduced(PIN));
    let mut v3 = RecordingVerifier::default();
    let r3 = shrink(
        LocalCli,
        Pdf,
        || Ok(pdf_gfx.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o3,
        &mut v3,
    );
    let saw_non_empty_stream = v3.seen.iter().any(|s| !s.is_empty());
    assert!(
        r1.is_ok() && r2.is_ok() && r3.is_ok() && saw_non_empty_stream,
        "PDF defects: downstream_dict={r1:?}, endobj_literal={r2:?}, gfx_verifier_seen={:?}",
        v3.seen
    );
}

#[test]
fn mf6_latex_roundtrip_preamble_and_tabular_alignment() {
    let nested_math = "$$ $alpha$ $$";
    let mut o1 = Oracle::new(|_, b| {
        if b.iter().filter(|&&c| c == b'$').count() >= 6 {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let r1 = shrink(
        LocalCli,
        Latex,
        || Ok(nested_math.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o1,
        &mut RecordingVerifier::default(),
    );

    let tabular_opt = r"\begin{tabular}[t]{cc} a & b \end{tabular}";
    let mut o2 = Oracle::new(|_, _| Reproduced(PIN));
    let r2 = shrink(
        LocalCli,
        Latex,
        || Ok(tabular_opt.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o2,
        &mut RecordingVerifier::default(),
    );

    let preamble = "\\documentclass[12pt]{article}\n\\usepackage{amsmath}\n\\begin{document}\nHello.\n\\end{document}\n";
    let mut o3 = Oracle::new(|_, b| {
        if b.windows(16).any(|w| w == b"\\begin{document}") {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let _ = shrink(
        LocalCli,
        Latex,
        || Ok(preamble.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o3,
        &mut RecordingVerifier::default(),
    );
    let rebuilt_preamble = String::from_utf8_lossy(&o3.seen[3]).into_owned();
    assert!(
        r1.is_ok() && r2.is_ok() && !rebuilt_preamble.starts_with("w{w}"),
        "LaTeX defects: nested_math={r1:?}, tabular_opt={r2:?}, rebuilt_preamble={rebuilt_preamble:?}"
    );
}

#[test]
fn mf6_html_quote_parity_colspan_void_md_rules_and_opc_edge_cases() {
    let with_apostrophe = r#"<p title="don't" data-note="synthetic">alpha</p>"#;
    let without_apostrophe = r#"<p title="dont" data-note="synthetic">alpha</p>"#;
    let r_apos = shrink(
        LocalCli,
        Html,
        || Ok(with_apostrophe.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut Oracle::new(|_, _| Reproduced(PIN)),
        &mut RecordingVerifier::default(),
    );
    let r_no_apos = shrink(
        LocalCli,
        Html,
        || Ok(without_apostrophe.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut Oracle::new(|_, _| Reproduced(PIN)),
        &mut RecordingVerifier::default(),
    );

    let md_rules = "---\n\n# Alpha\n\n**Beta**\n\n---\n";
    let mut o_md = Oracle::new(|_, b| {
        if b.windows(2).any(|w| w == b"**") {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let r_md = shrink(
        LocalCli,
        Markdown,
        || Ok(md_rules.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o_md,
        &mut RecordingVerifier::default(),
    );

    let x = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let xlsx = make_xlsx(
        &format!(
            r#"<worksheet xmlns="{x}"><sheetData><row><c t="s"><v>0</v></c></row></sheetData></worksheet>"#
        ),
        Some(&format!(
            r#"<sst xmlns="{x}"><si><r><t>alpha</t></r></si></sst>"#
        )),
    );
    let mut o_xlsx = Oracle::new(|_, bytes| {
        let mut s = session();
        let Ok(p) = Package::open(bytes, &mut s) else {
            return Clean;
        };
        if read_part(&p, "xl/worksheets/sheet1.xml")
            .is_ok_and(|data| data.windows(5).any(|w| w == b"t=\"s\""))
        {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let bundle = shrink(
        LocalCli,
        Xlsx,
        || Ok(xlsx.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o_xlsx,
        &mut RecordingVerifier::default(),
    )
    .unwrap();
    let outer = read_zip(bundle.bytes()).unwrap();
    let mut s = session();
    let inner = Package::open(outer[0].1.as_slice(), &mut s).unwrap();
    let sst_bytes = read_part(&inner, "xl/sharedStrings.xml").unwrap();
    let sst = std::str::from_utf8(&sst_bytes).unwrap();

    let html_spans = r#"<table><tr><td rowspan="2" colspan="3">alpha</td></tr></table>"#;
    let r_spans = shrink(
        LocalCli,
        Html,
        || Ok(html_spans.as_bytes()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut Oracle::new(|_, b| {
            if b.windows(8).any(|w| w == b"colspan=") {
                Reproduced(PIN)
            } else {
                Clean
            }
        }),
        &mut RecordingVerifier::default(),
    );

    let html_track = b"<p>alpha<track src='a'>beta</p>";
    let r_track = shrink(
        LocalCli,
        Html,
        || Ok(html_track.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut Oracle::new(|_, _| Reproduced(PIN)),
        &mut RecordingVerifier::default(),
    );

    let mut s_case = session();
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut pkg_case = Package::new();
    pkg_case
        .put_part(
            "Word/Document.XML",
            "application/xml",
            format!(r#"<w:document xmlns:w="{w}"><w:body><w:p><w:r><w:t>alpha</w:t></w:r></w:p></w:body></w:document>"#).as_bytes(),
            &mut s_case,
        )
        .unwrap();
    pkg_case
        .add_relationship(
            None,
            &format!("{rel}/officeDocument"),
            "Word/Document.XML",
            false,
            &mut s_case,
        )
        .unwrap();
    let docx_case = pkg_case.write_bytes(&mut s_case).unwrap();
    let r_opc_case = shrink(
        LocalCli,
        Docx,
        || Ok(docx_case.as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut Oracle::new(|_, _| Reproduced(PIN)),
        &mut RecordingVerifier::default(),
    );

    let apos_bytes = r_apos.as_ref().map(|b| b.bytes().to_vec());
    let no_apos_bytes = r_no_apos.as_ref().map(|b| b.bytes().to_vec());
    let apos_case = apos_bytes
        .as_deref()
        .map(|b| String::from_utf8(read_zip(b).unwrap()[0].1.clone()).unwrap());
    assert!(
        apos_bytes.is_ok()
            && apos_bytes == no_apos_bytes
            && apos_case
                .as_deref()
                .is_ok_and(|s| !s.contains("synthetic") && !s.contains("don't"))
            && r_spans.is_ok()
            && r_track.is_ok()
            && r_md.is_ok()
            && r_opc_case.is_ok()
            && sst.contains("<t>"),
        "Format defects: html_with_apostrophe={:?} vs without={:?}, html_rowspan_colspan={:?}, html_track={:?}, md_rules={:?}, opc_upper_part={:?}, reduced_sst={sst}",
        r_apos.as_ref().map(|b| b.bytes().len()),
        r_no_apos.as_ref().map(|b| b.bytes().len()),
        r_spans.as_ref().map(|b| b.bytes().len()),
        r_track.as_ref().map(|b| b.bytes().len()),
        r_md.as_ref().map(|b| b.bytes().len()),
        r_opc_case.as_ref().map(|b| b.bytes().len()),
    );
}

#[test]
fn dr1_output_growth_and_trials_size_side_channel() {
    let mut o1 = Oracle::new(|_, b| {
        if b.contains(&b'w') || b == b"a" {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let grew = shrink(
        LocalCli,
        Plain,
        || Ok(b"a".as_slice()),
        MAX_TRIALS,
        &mut big_fuel(),
        &mut BaseCodec::default(),
        &mut o1,
        &mut RecordingVerifier::default(),
    );

    let small_in = "alpha\n\n".repeat(2);
    let large_in = "alpha\n\n".repeat(2000);
    let run = |input: &[u8]| {
        let mut o = Oracle::new(|_, b| {
            if b.contains(&b'w') || b == input {
                Reproduced(PIN)
            } else {
                Clean
            }
        });
        let b = shrink(
            LocalCli,
            Plain,
            || Ok(input),
            MAX_TRIALS,
            &mut big_fuel(),
            &mut BaseCodec::default(),
            &mut o,
            &mut RecordingVerifier::default(),
        )
        .unwrap();
        let entries = read_zip(b.bytes()).unwrap();
        (
            entries[0].1.clone(),
            String::from_utf8(entries[1].1.clone()).unwrap(),
        )
    };
    let (case_small, manifest_small) = run(small_in.as_bytes());
    let (case_large, manifest_large) = run(large_in.as_bytes());
    assert_eq!(case_small, case_large);
    let grew_case = read_zip(grew.as_ref().unwrap().bytes()).unwrap()[0]
        .1
        .clone();
    assert!(
        grew_case == b"w\n\n" && manifest_small == manifest_large,
        "1-byte input case={grew_case:?}; identical case.txt had size-dependent manifests: small={manifest_small} vs large={manifest_large}",
    );
}

#[test]
fn mi2_fuel_depth_must_unwind_on_parse_error() {
    let mut f = Fuel::new(512 << 20, usize::MAX, 64);
    let mut oracle = Oracle::new(|_, _| Reproduced(PIN));
    let res = shrink(
        LocalCli,
        Html,
        || Ok(b"<div><p>unclosed".as_slice()),
        MAX_TRIALS,
        &mut f,
        &mut BaseCodec::default(),
        &mut oracle,
        &mut RecordingVerifier::default(),
    );
    assert!(res.is_err());
    assert_eq!(
        f.depth(),
        0,
        "fuel.depth() leaked non-zero depth {} after parse error",
        f.depth()
    );
}
