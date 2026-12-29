//! Fifty-fault corpus qualification test for `weavon-report-shrink`.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "50-fault corpus qualification test"
)]

mod support;

use std::collections::BTreeSet;
use std::io::Write;
use support::{BaseCodec, crc32, fuel, read_part, session};
use weavon_base::{
    deflate::{Encoding, Trailing, decode_raw, decode_zlib, encode_zlib},
    hash::Sha256,
    json::{JsonKind, JsonValue},
};
use weavon_opc_kernel::{
    opc::{Package, Target},
    xml_ns::XmlDoc,
};
use weavon_report_shrink::{Format::*, *};

const PRIVATE: &str = "Amberlyn Netherford amberlyn@northwind.invalid 998-21-4167 /home/violacove/offer-vault.bin +447700900481 ZXQ88419secret Read the annual-report.bin document. The report format and version appear in the table of content on pages in each section. The bytes field is false. Each paragraph has a center yellow Symbol with an average count. The list uses arabicPeriod and the cell uses inlineStr.";
const SEEDS: &[&str] = &[
    "Amberlyn",
    "Netherford",
    "northwind",
    "998-21-4167",
    "/home/",
    "violacove",
    "offer-vault",
    "annual-report.bin",
    "447700900481",
    "ZXQ88419secret",
    "Lindenhurst",
    "CedarFalls",
];
const TEXT: &str = "Lindenhurst";
type Probe = (Format, &'static str, &'static str, &'static str);
const CASES: [Probe; 50] = [
    (
        Markdown,
        "MD-31 superscript link",
        "^[confidential](destination)^",
        "^[~](~)^",
    ),
    (Markdown, "MD-41 quoted note", "> [^article]", "> [^~]"),
    (
        Markdown,
        "MD-42 cited link",
        "[@writer][edition](article)",
        "[@~][~](",
    ),
    (
        Markdown,
        "MD-44 quote rule",
        "> confidential\n---",
        "> ~\n---",
    ),
    (
        Markdown,
        "MD-47 example marker",
        "**disclosure**\n#. question",
        "**~**\n#. ",
    ),
    (
        Markdown,
        "MD-52 list fence",
        "1. question\n```css\nconfidential\n```",
        "1. ~```~\n```",
    ),
    (
        Markdown,
        "MD-61 heading after quote",
        "> question\n# confidential",
        "> ~# ",
    ),
    (
        Markdown,
        "MD-66 mixed markers",
        "1) question\n#) answer",
        "1) ~#) ",
    ),
    (
        Markdown,
        "329 table alignment",
        "| label | value |\n| --- | --- |",
        "| ~| ~|~---",
    ),
    (
        Markdown,
        "43 word-dependent emphasis",
        "**Lindenhurst**",
        TEXT,
    ),
    (
        Latex,
        "262 starred label",
        r"\caption{confidential}\label*{invoice}",
        r"\caption{~\label*{",
    ),
    (
        Latex,
        "399 starred section",
        r"\section*{billing}\subsection{receipt}",
        r"\section*{~\subsection{",
    ),
    (
        Latex,
        "293 display fraction",
        r"\[\frac{value}{rate}\]",
        r"\[~\frac{~}{~\]",
    ),
    (
        Latex,
        "97 aligned rows",
        r"\begin{align}cost&=amount\\fee&=rate\end{align}",
        r"\begin{align}~&~\\~&~\end{align}",
    ),
    (
        Latex,
        "97 gather",
        r"\begin{gather}fee\\cost\end{gather}",
        r"\begin{gather}~\\~\end{gather}",
    ),
    (
        Latex,
        "98 margin note",
        r"\marginpar{\emph{confidential}}",
        r"\marginpar{~\emph{",
    ),
    (
        Latex,
        "LATEX-10 table footnote",
        r"\begin{tabular}{cc}price&\footnote{billing}\end{tabular}",
        r"\begin{tabular}~&~\footnote{~\end{tabular}",
    ),
    (
        Latex,
        "LTXR-62 environment par",
        r"\begin{proof}\par confidential\end{proof}",
        r"\begin{proof}~\par~\end{proof}",
    ),
    (
        Latex,
        "260 exact metadata title",
        r"\title{Lindenhurst}",
        TEXT,
    ),
    (
        Html,
        "HTMLR-01 long division",
        "<math><mlongdiv><mi>a</mi></mlongdiv></math>",
        "<math>~<mlongdiv>~<mi>",
    ),
    (
        Html,
        "HTMLR-01 stacked math",
        "<math><mstack><mn>21</mn></mstack></math>",
        "<math>~<mstack>~<mn>",
    ),
    (
        Html,
        "HTMLR-06 code runs",
        "<code><em>theme</em><b>price</b></code>",
        "<code>~<em>~<b>",
    ),
    (
        Html,
        "HTMLR-17 quoted sample",
        "<q><samp>quittance</samp></q>",
        "<q>~<samp>",
    ),
    (
        Html,
        "HTMLR-19 endnote list",
        "<section><ol><li><a href='invoice'>billing</a></li></ol></section>",
        "<section>~<ol>~<li>~<a ",
    ),
    (
        Html,
        "HTMLR-20 row span",
        "<table><tbody><tr><td rowspan=\"91\">price</td></tr></tbody></table>",
        "<tbody>~<td rowspan=",
    ),
    (
        Html,
        "HTMLR-26 column span",
        "<table><tr><th>item</th><td colspan=\"4\">price</td></tr></table>",
        "<tr>~<th>~<td colspan=",
    ),
    (
        Json,
        "165 date-parts matrix",
        r#"[[[2026,3,4]]]"#,
        "[[[~,~,~]]]",
    ),
    (
        Json,
        "591 list envelope",
        r#"[{"labels":[null]}]"#,
        "[{~[null]~}]",
    ),
    (
        Json,
        "171 nested merge records",
        r#"{"things":[{"unit":false}]}"#,
        "{~[{~false~}]",
    ),
    (
        Json,
        "59 citation alias",
        r#"{"alias":"Lindenhurst"}"#,
        TEXT,
    ),
    (
        Docx,
        "264 nested table spacing",
        "<w:tbl><w:tr><w:tc><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl></w:tc></w:tr></w:tbl>",
        "<w:tbl>~<w:tc>~<w:tbl>~<w:p",
    ),
    (
        Docx,
        "36 marked break",
        "<w:p><w:r><w:rPr><w:highlight/></w:rPr><w:br/></w:r></w:p>",
        "<w:rPr>~<w:highlight~<w:br",
    ),
    (
        Docx,
        "263 list before table",
        "<w:p><w:pPr><w:numPr><w:ilvl/></w:numPr></w:pPr></w:p><w:tbl/>",
        "<w:numPr>~<w:ilvl~<w:tbl",
    ),
    (
        Docx,
        "801 empty styled run",
        "<w:p><w:r><w:rPr><w:rStyle w:val=\"CedarFalls\"/></w:rPr></w:r></w:p>",
        "<w:r>~<w:rStyle ",
    ),
    (
        Docx,
        "160 live field",
        "<w:p><w:fldSimple w:instr=\"REF CedarFalls\"><w:r><w:t>item</w:t></w:r></w:fldSimple></w:p>",
        "<w:fldSimple w:instr=~<w:r>~<w:t>",
    ),
    (
        Docx,
        "341 symbol font",
        "<w:p><w:r><w:sym w:font=\"CedarFalls\"/></w:r></w:p>",
        "<w:r>~<w:sym w:font=",
    ),
    (
        Xlsx,
        "505 summed range",
        "<sheetData><row><c><f>SUM(B4:B99)</f><v>8293</v></c></row></sheetData>",
        "<row>~<f>SUM(~<v>",
    ),
    (
        Xlsx,
        "111 fit to page",
        "<sheetData/><pageSetup fitToWidth=\"3\"/>",
        "<sheetData~<pageSetup fitToWidth=",
    ),
    (
        Xlsx,
        "963 merged ranges",
        "<sheetData/><mergeCells><mergeCell ref=\"A1:B2\"/><mergeCell ref=\"A2:C4\"/></mergeCells>",
        "<mergeCells>~<mergeCell ~<mergeCell ",
    ),
    (
        Xlsx,
        "964 error cell",
        "<sheetData><row><c t=\"e\"><v>7</v></c></row></sheetData>",
        "<c t=\"e\">~<v>",
    ),
    (
        Xlsx,
        "845 shared text",
        "<sheetData><row><c t=\"s\"><v>0</v></c></row></sheetData>",
        "<c t=\"s\">~<v>0</v>",
    ),
    (
        Pptx,
        "38 untitled text box",
        "<p:sp><p:txBody><a:p><a:r><a:t>price</a:t></a:r></a:p></p:txBody></p:sp>",
        "<p:sp>~<p:txBody>~<a:p>~<a:t>",
    ),
    (
        Pptx,
        "407 slide table",
        "<p:graphicFrame><a:graphic><a:graphicData><a:tbl><a:tr><a:tc/></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>",
        "<p:graphicFrame>~<a:tbl>~<a:tc",
    ),
    (
        Pptx,
        "478 equation pair",
        "<m:oMathPara><m:oMath></m:oMath><m:oMath></m:oMath></m:oMathPara>",
        "<m:oMathPara>~<m:oMath>~<m:oMath>",
    ),
    (
        Pptx,
        "1067 ordered list",
        "<a:p><a:pPr><a:buAutoNum type=\"romanLcPeriod\"/></a:pPr></a:p>",
        "<a:pPr>~<a:buAutoNum ",
    ),
    (
        Pptx,
        "623 grouped shape",
        "<p:grpSp><p:sp><p:spPr><a:xfrm><a:off/></a:xfrm></p:spPr></p:sp></p:grpSp>",
        "<p:grpSp>~<p:sp>~<a:xfrm>~<a:off",
    ),
    (
        Pdf,
        "27 transformed text",
        "q 2 0 0 2 45 100 cm BT /F1 11 Tf 40 0 Td (price) Tj ET Q",
        "q\n~ cm~BT~ Td~ Tj~ET~Q",
    ),
    (
        Pdf,
        "148 kerned lines",
        "BT /F1 14 Tf 10 TL [(fee) -38 (cost)] TJ T* (rate) Tj ET",
        "BT~ TL~ TJ~T*~ Tj~ET",
    ),
    (
        Pdf,
        "540 painted path",
        "q 1 1 8 9 re 0.5 g f Q",
        "q\n~ re~ g~f~Q",
    ),
    (
        Pdf,
        "831 private annotation",
        "BT /F1 11 Tf (price) Tj ET",
        TEXT,
    ),
];

fn office(format: Format, body: &str) -> Vec<u8> {
    let mut s = session();
    let p = "http://schemas.openxmlformats.org/presentationml/2006/main";
    let x = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut package = Package::new();
    let mut put = |path: &str, data: String| {
        package
            .put_part(path, "application/xml", data.as_bytes(), &mut s)
            .unwrap()
    };
    let prose = PRIVATE.repeat(30);
    let (main, child) = match format {
        Docx => {
            put(
                "word/document.xml",
                format!(
                    r#"<w:document xmlns:w="{w}"><w:body><w:p><w:r><w:t>{prose}</w:t></w:r></w:p>{body}<w:p><w:r><w:t>{prose}</w:t></w:r></w:p></w:body></w:document>"#
                ),
            );
            put(
                "word/styles.xml",
                format!(
                    r#"<w:styles xmlns:w="{w}"><w:style w:styleId="CedarFalls"><w:name w:val="CedarFalls"/></w:style></w:styles>"#
                ),
            );
            ("word/document.xml", "styles.xml")
        }
        Xlsx => {
            put(
                "xl/workbook.xml",
                format!(
                    r#"<workbook xmlns="{x}" xmlns:r="{rel}"><sheets><sheet name="CedarFalls" sheetId="3" r:id="rId1"/></sheets></workbook>"#
                ),
            );
            put(
                "xl/sharedStrings.xml",
                format!(r#"<sst xmlns="{x}"><si><t>{prose}</t></si><si><t>{prose}</t></si></sst>"#),
            );
            put(
                "xl/worksheets/sheet1.xml",
                format!(r#"<worksheet xmlns="{x}">{body}</worksheet>"#),
            );
            ("xl/workbook.xml", "worksheets/sheet1.xml")
        }
        Pptx => {
            put(
                "ppt/presentation.xml",
                format!(
                    r#"<p:presentation xmlns:p="{p}" xmlns:r="{rel}"><p:sldIdLst><p:sldId id="321" r:id="rId1"/></p:sldIdLst></p:presentation>"#
                ),
            );
            put(
                "ppt/slides/slide1.xml",
                format!(
                    r#"<p:sld xmlns:p="{p}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><p:cSld><p:spTree>{body}<p:sp><a:p><a:r><a:t>{prose}</a:t></a:r></a:p></p:sp></p:spTree></p:cSld></p:sld>"#
                ),
            );
            ("ppt/presentation.xml", "slides/slide1.xml")
        }
        _ => unreachable!(),
    };
    put(
        "docProps/core.xml",
        format!(
            "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:creator>CedarFalls {PRIVATE}</dc:creator></cp:coreProperties>"
        ),
    );
    put("customXml/item1.xml", format!("<hidden>{PRIVATE}</hidden>"));
    put(
        "word/comments.xml",
        format!("<comments>{PRIVATE}</comments>"),
    );
    let mut bmp = vec![0u8; 120054];
    bmp[..2].copy_from_slice(b"BM");
    for (start, value) in [
        (2, 120054u32),
        (10, 54),
        (14, 40),
        (18, 200),
        (22, 200),
        (26, 1 + 24 * 65536),
    ] {
        bmp[start..start + 4].copy_from_slice(&value.to_le_bytes());
    }
    let mut state = 103211u32;
    for (i, b) in bmp[54..].iter_mut().enumerate() {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        *b = PRIVATE
            .as_bytes()
            .get(i % 2048)
            .copied()
            .unwrap_or((state >> 24) as u8);
    }
    package
        .put_part("media/photo.bmp", "image/bmp", &bmp, &mut s)
        .unwrap();
    let link = match format {
        Docx => "styles",
        Xlsx => "worksheet",
        _ => "slide",
    };
    package
        .add_relationship(None, &format!("{rel}/officeDocument"), main, false, &mut s)
        .unwrap();
    package
        .add_relationship(Some(main), &format!("{rel}/{link}"), child, false, &mut s)
        .unwrap();
    if format == Xlsx {
        package
            .add_relationship(
                Some(main),
                &format!("{rel}/sharedStrings"),
                "sharedStrings.xml",
                false,
                &mut s,
            )
            .unwrap();
    }
    package
        .add_relationship(
            Some(main),
            &format!("{rel}/hyperlink"),
            "https://northwind.invalid/violacove",
            true,
            &mut s,
        )
        .unwrap();
    package
        .add_relationship(
            Some(main),
            &format!("{rel}/image"),
            "../media/photo.bmp",
            false,
            &mut s,
        )
        .unwrap();
    let mut zip = package.write_bytes(&mut s).unwrap();
    let at = zip.len() - 2;
    zip[at..].copy_from_slice(&6u16.to_le_bytes());
    zip.extend_from_slice(b"000000");
    zip
}

fn pdf(body: &str, flate: bool) -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n% CedarFalls 000000\n".to_vec();
    let mut positions = Vec::new();
    let mut object = |n, data: Vec<u8>| {
        positions.push(bytes.len());
        writeln!(bytes, "{n} 0 obj").unwrap();
        bytes.extend_from_slice(&data);
        bytes.extend_from_slice(b"\nendobj\n");
    };
    object(
        1,
        b"<< /Type /Catalog /Pages 2 0 R /Metadata 9 0 R >>".to_vec(),
    );
    object(
        2,
        b"<< /Type /Pages /Count 2 /Kids [3 0 R 5 0 R] >>".to_vec(),
    );
    for (id, content, compressed) in [
        (
            3,
            format!("BT /F1 11 Tf ({PRIVATE}) Tj ET\n").repeat(900),
            false,
        ),
        (5, body.replace("q ", "q\n"), flate),
    ] {
        object(id,format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> /Contents {} 0 R /Annots [8 0 R] >>",id+1).into_bytes());
        let data = if compressed {
            encode_zlib(content.as_bytes(), Encoding::Fixed, &mut fuel()).unwrap()
        } else {
            content.into_bytes()
        };
        let filter = if compressed {
            " /Filter /FlateDecode"
        } else {
            ""
        };
        let mut stream = format!("<< /Length {}{filter} >>\nstream\n", data.len()).into_bytes();
        stream.extend(data);
        stream.extend_from_slice(b"\nendstream");
        object(id + 1, stream);
    }
    object(
        7,
        format!("<< /Author (CedarFalls) /Title ({PRIVATE}) >>").into_bytes(),
    );
    object(
        8,
        format!("<< /Type /Annot /Subtype /Text /Rect [0 0 12 12] /Contents ({TEXT}) >>")
            .into_bytes(),
    );
    let xml = format!("<private>{PRIVATE}</private>");
    object(
        9,
        format!(
            "<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xml}\nendstream",
            xml.len()
        )
        .into_bytes(),
    );
    let xref = bytes.len();
    writeln!(bytes, "xref\n0 10\n0000000000 65535 f ").unwrap();
    for pos in positions {
        writeln!(bytes, "{pos:010} 00000 n ").unwrap();
    }
    writeln!(
        bytes,
        "trailer\n<< /Size 10 /Root 1 0 R /Info 7 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    bytes
}

fn document((format, _, body, _): Probe) -> Vec<u8> {
    let block = format!("{PRIVATE} ").repeat(25);
    let author = "CedarFalls 000000";
    let mut bytes = match format {
        Markdown => {
            let notes = format!("{block}\n\n").repeat(18);
            format!("---\nauthor: {author}\n---\n{notes}\n{body}\n\n{notes}").into_bytes()
        }
        Latex => {
            let notes = format!("{block}\n").repeat(18);
            format!("\\begin{{document}}\n% {author}\n{notes}\n{body}\n{notes}\n\\end{{document}}")
                .into_bytes()
        }
        Html => {
            let notes = format!("<p>{block}</p>").repeat(18);
            format!("<html><head><meta name='author' content='{author}'></head><body>{notes}{body}{notes}</body></html>").into_bytes()
        }
        Json => {
            let notes = block.repeat(18);
            format!(r#"{{"author":"{author}","notes":"{notes}","data":{body},"detail":"{notes}"}}"#)
                .into_bytes()
        }
        Docx | Xlsx | Pptx => office(format, body),
        Pdf => pdf(body, body.contains("TJ")),
        _ => unreachable!(),
    };
    let at = if matches!(format, Docx | Xlsx | Pptx) {
        bytes.len() - 6
    } else {
        bytes.windows(6).position(|b| b == b"000000").unwrap()
    };
    let size = bytes.len().to_string();
    bytes[at..at + 6].copy_from_slice(size.as_bytes());
    bytes
}

fn streams(data: &[u8]) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    let mut s = data;
    while let Some(pos) = s.windows(7).position(|w| w == b"stream\n") {
        let head = String::from_utf8_lossy(&s[..pos]);
        let dictionary = head.rsplit_once("/Length ").unwrap().1;
        let len = dictionary
            .split_ascii_whitespace()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let payload = &s[pos + 7..pos + 7 + len];
        result.push(if dictionary.contains("FlateDecode") {
            decode_zlib(payload, Trailing::Strict, &mut fuel()).unwrap()
        } else {
            payload.to_vec()
        });
        s = &s[pos + 7 + len..];
        s = &s[s.windows(9).position(|w| w == b"endstream").unwrap() + 9..];
    }
    result
}

fn ordered(s: &str, expected: &str) -> bool {
    expected
        .split('~')
        .try_fold(s, |rest, needle| rest.split_once(needle).map(|v| v.1))
        .is_some()
}

fn holds((format, _, _, expected): Probe, bytes: &[u8]) -> bool {
    match format {
        Docx | Xlsx | Pptx => {
            let mut s = session();
            let Ok(package) = Package::open(bytes, &mut s) else {
                return false;
            };
            let name = match format {
                Docx => "word/document.xml",
                Xlsx => "xl/worksheets/sheet1.xml",
                _ => "ppt/slides/slide1.xml",
            };
            read_part(&package, name)
                .is_ok_and(|data| ordered(std::str::from_utf8(&data).unwrap(), expected))
        }
        Pdf if expected != TEXT => streams(bytes)
            .iter()
            .any(|s| ordered(&String::from_utf8_lossy(s), expected)),
        _ => ordered(&String::from_utf8_lossy(bytes), expected),
    }
}

struct Replay {
    probe: Probe,
    pin: Signature,
    runs: usize,
}

impl FaultOracle for Replay {
    fn run(&mut self, bytes: &[u8]) -> FaultPredicate {
        self.runs += 1;
        if holds(self.probe, bytes) {
            FaultPredicate::Reproduced(self.pin)
        } else {
            FaultPredicate::Clean
        }
    }
    fn expired(&mut self) -> bool {
        false
    }
}

#[derive(Default)]
struct CanaryScan(usize);

impl RedactVerifier for CanaryScan {
    fn scan(&mut self, s: &str) -> Result<Redactions, ShrinkError> {
        self.0 += 1;
        let matches = SEEDS.iter().filter(|w| s.contains(**w)).count();
        Ok(Redactions {
            count: matches,
            matched_tokens: matches,
        })
    }
}

fn unpack(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut at = 0;
    let u16_at = |p| u16::from_le_bytes([bytes[p], bytes[p + 1]]) as usize;
    let u32_at = |p| u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap()) as usize;
    while &bytes[at..at + 4] == b"PK\x03\x04" {
        assert_eq!(u32_at(at + 10), 33 << 16);
        assert_eq!(u16_at(at + 28), 0);
        let start = at + 30 + u16_at(at + 26);
        let name = std::str::from_utf8(&bytes[at + 30..start])
            .unwrap()
            .to_string();
        let compressed = &bytes[start..start + u32_at(at + 18)];
        let payload = match u16_at(at + 8) {
            8 => decode_raw(compressed, &mut fuel()).unwrap(),
            0 => compressed.to_vec(),
            _ => panic!(),
        };
        assert_eq!(payload.len(), u32_at(at + 22));
        assert_eq!(crc32(&payload) as usize, u32_at(at + 14));
        entries.push((name, payload));
        at = start + compressed.len();
    }
    for (name, _) in &entries {
        assert_eq!(&bytes[at..at + 4], b"PK\x01\x02");
        assert_eq!(u32_at(at + 12), 33 << 16);
        assert_eq!(u16_at(at + 30) + u16_at(at + 32), 0);
        assert_eq!(&bytes[at + 46..at + 46 + name.len()], name.as_bytes());
        at += 46 + name.len();
    }
    assert_eq!(&bytes[at..at + 4], b"PK\x05\x06");
    assert_eq!(u16_at(at + 10), 2);
    assert_eq!(u16_at(at + 20), 0);
    assert_eq!(at + 22, bytes.len());
    entries
}

fn inspect(probe: Probe, source: &[u8], archive: &VerifiedBundle) {
    let hash = Sha256::digest(source);
    let forbidden = [source.len().to_string(), hash.to_string()];
    let check = |bytes: &[u8]| {
        for word in SEEDS
            .iter()
            .copied()
            .chain(forbidden.iter().map(String::as_str))
        {
            assert!(
                !bytes
                    .windows(word.len())
                    .any(|s| s.eq_ignore_ascii_case(word.as_bytes())),
                "{} leaked {word}",
                probe.1
            );
        }
        assert!(!bytes.windows(32).any(|s| s == hash.as_bytes()));
    };
    check(archive.bytes());
    let entries = unpack(archive.bytes());
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0, format!("case.{}", probe.0.extension()));
    assert_eq!(entries[1].0, "report.json");
    let case = &entries[0].1;
    check(case);
    check(&entries[1].1);
    let manifest = JsonValue::parse_bytes(&entries[1].1, &mut fuel()).unwrap();
    assert_eq!(manifest.root().kind(), JsonKind::Object(6));
    assert!(manifest.root().get("trials").is_none());
    assert!(case.len() < source.len());
    assert_eq!(
        manifest.root().get("privacy_verified").unwrap().kind(),
        JsonKind::Bool(true)
    );
    assert_eq!(
        manifest.root().get("fault_code").unwrap().kind(),
        JsonKind::String("E_DIFFERENCE")
    );
    assert!(holds(probe, case));
    match probe.0 {
        Docx | Xlsx | Pptx => {
            let mut s = session();
            let p = Package::open(case.as_slice(), &mut s).unwrap();
            if probe.1.starts_with("801 ") {
                assert!(p.part("word/styles.xml").is_some());
            }
            if probe.1.starts_with("845 ") {
                assert!(
                    std::str::from_utf8(&read_part(&p, "xl/sharedStrings.xml").unwrap())
                        .unwrap()
                        .contains("<t>w</t>")
                );
            }
            for e in p.entries() {
                assert!(
                    !["docProps", "customXml", "media", "comments"]
                        .iter()
                        .any(|s| e.name().contains(s))
                );
                let data = e.read(&mut session()).unwrap();
                check(&data);
                XmlDoc::parse(&data, &mut fuel()).unwrap();
            }
            for rel in p.all_relationships().iter().flat_map(|set| set.links()) {
                assert!(matches!(rel.resolved, Target::Internal(_)));
            }
        }
        Pdf => {
            assert!(case.starts_with(b"%PDF-") && case.ends_with(b"%%EOF\n"));
            for stream in streams(case) {
                check(&stream);
            }
            let s = String::from_utf8_lossy(case);
            for key in [
                "/Info",
                "/Metadata",
                "/FileSpec",
                "/Annots",
                "/Author",
                "/Image",
            ] {
                assert!(!s.contains(key));
            }
            let xref = s
                .split_once("startxref\n")
                .unwrap()
                .1
                .lines()
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap();
            assert!(case[xref..].starts_with(b"xref\n"));
        }
        Json => {
            JsonValue::parse_bytes(case, &mut fuel()).unwrap();
        }
        _ => {
            std::str::from_utf8(case).unwrap();
        }
    }
}

#[test]
fn frozen_faults() {
    assert_eq!(CASES.iter().map(|p| p.1).collect::<BTreeSet<_>>().len(), 50);
    assert_eq!(CASES.iter().map(|p| p.2).collect::<BTreeSet<_>>().len(), 50);
    let mut preserved = 0;
    let mut ratio_pass = 0;
    let mut refused = 0;
    let mut runs = 0;
    let mut total_input = 0;
    let mut total_zip = 0;
    let mut min_input = usize::MAX;
    let mut max_zip = 0;
    for (i, probe) in CASES.iter().copied().enumerate() {
        let source = document(probe);
        assert!(source.len() >= 100000, "{} input {}", probe.1, source.len());
        let size = source.len().to_string();
        assert!(source.windows(size.len()).any(|b| b == size.as_bytes()));
        assert!(holds(probe, &source), "missing original {}", probe.1);
        total_input += source.len();
        min_input = min_input.min(source.len());
        let pin = Signature {
            target: Plain,
            stage: Stage::Read,
            code: FaultCode::Difference,
            class: i as u32,
            site: 100 + i as u64,
        };
        let mut once = || {
            let mut replay = Replay {
                probe,
                pin,
                runs: 0,
            };
            let mut verifier = CanaryScan::default();
            let result = shrink(
                InvocationContext::LocalCli,
                probe.0,
                || Ok(&source),
                MAX_TRIALS,
                &mut fuel(),
                &mut BaseCodec::default(),
                &mut replay,
                &mut verifier,
            );
            runs += replay.runs;
            if let Ok(ref archive) = result {
                assert_eq!(archive.trials(), replay.runs);
                assert!(verifier.0 > 0);
            }
            result
        };
        let first = once();
        let second = once();
        if probe.3 == TEXT {
            assert_eq!(first.unwrap_err(), ShrinkError::NeedsPrivateText);
            assert_eq!(second.unwrap_err(), ShrinkError::NeedsPrivateText);
            refused += 1;
            continue;
        }
        let archive = first.unwrap_or_else(|err| panic!("{} {err:?}", probe.1));
        assert_eq!(archive.bytes(), second.unwrap().bytes());
        inspect(probe, &source, &archive);
        preserved += 1;
        let len = archive.bytes().len();
        total_zip += len;
        max_zip = max_zip.max(len);
        ratio_pass += usize::from(20 * len < source.len());
    }
    assert_eq!(preserved + refused, 50);
    assert_eq!(refused, 4);
    assert!(ratio_pass >= 46);
    assert_eq!(ratio_pass, preserved);
    println!(
        "preserved={preserved}/50 ratio_pass={ratio_pass}/50 refused={refused} leaks=0 min_input={min_input} max_zip={max_zip} input_bytes={total_input} zip_bytes={total_zip} oracle_runs={runs}"
    );
}
