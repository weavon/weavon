use weavon_diff_matrix::*;

type Test = std::result::Result<(), Error>;

fn fuel() -> Fuel {
    Fuel::new(1 << 30, 1 << 31, 64)
}
fn read(format: Format, bytes: &[u8]) -> Result<Metadata> {
    extract(format, bytes, None, &mut fuel())
}
fn at(s: &str) -> Option<Utc> {
    Utc::parse(s).ok()
}
fn matrix<'a>(docs: &[Document<'a>]) -> Result<Matrix<'a>> {
    compare(docs, Options::default(), &mut fuel())
}

struct Pdf(Vec<u8>, usize, usize);
impl Pdf {
    fn new() -> Self {
        Self(b"%PDF-1.7\n".to_vec(), 0, 0)
    }
    fn revision(mut self, objects: &[(usize, Vec<u8>)], trailer: &str) -> Self {
        let mut rows = String::from("xref\n0 1\n0000000000 65535 f \n");
        for (id, body) in objects {
            rows += &format!("{id} 1\n{:010} 00000 n \n", self.0.len());
            self.0.extend(format!("{id} 0 obj\n").bytes());
            self.0.extend(body);
            self.0.extend(b"\nendobj\n");
            self.2 = self.2.max(id + 1);
        }
        let start = self.0.len();
        let prev = if self.1 > 0 {
            format!("/Prev {}", self.1)
        } else {
            String::new()
        };
        rows += &format!(
            "trailer\n<< /Size {} {trailer} {prev} >>\nstartxref\n{start}\n%%EOF\n",
            self.2
        );
        self.0.extend(rows.bytes());
        self.1 = start;
        self
    }
}
fn obj(id: usize, body: &str) -> (usize, Vec<u8>) {
    (id, body.as_bytes().to_vec())
}
fn stream(id: usize, dict: &str, data: &[u8], eol: &str) -> (usize, Vec<u8>) {
    let head = format!("<< {dict} /Length {} >>\nstream\n", data.len());
    (
        id,
        [head.as_bytes(), data, eol.as_bytes(), b"endstream"].concat(),
    )
}
fn pages() -> Vec<(usize, Vec<u8>)> {
    vec![
        obj(1, "<< /Type /Catalog /Pages 2 0 R /Metadata 5 0 R >>"),
        obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        obj(
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Resources << /XObject << /I 6 0 R >> >> >>",
        ),
    ]
}
const ROOT: &str = "/Root 1 0 R /Info 4 0 R";
fn info(date: &str) -> (usize, Vec<u8>) {
    obj(4, &format!("<< /ModDate {date} >>"))
}
fn xmp(date: &str) -> Vec<u8> {
    format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><r:RDF xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><r:Description r:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"><xmp:ModifyDate>{date}</xmp:ModifyDate></r:Description></r:RDF></x:xmpmeta>").into_bytes()
}
fn xmp_stream(id: usize, date: &str) -> (usize, Vec<u8>) {
    stream(id, "/Type /Metadata /Subtype /XML", &xmp(date), "\n")
}
fn dated(info_date: &str) -> Vec<u8> {
    let mut o = pages();
    o[0] = obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    o.push(info(info_date));
    Pdf::new().revision(&o, ROOT).0
}
const JUNE: &str = "2024-06-01T08:00:00Z";

/// Every input states the same instant. Return the inputs that the crate reads differently.
fn misread<'a>(format: Format, cases: impl IntoIterator<Item = (&'a str, Vec<u8>)>) -> Vec<String> {
    let good = |m: Metadata| m.modified == at(JUNE) && !m.invalid && !m.conflict;
    cases
        .into_iter()
        .filter_map(|(name, bytes)| match read(format, &bytes) {
            Ok(m) if good(m) => None,
            Ok(m) => Some(format!(
                "{name}: {:?} invalid={} conflict={}",
                m.modified.map(|t| t.to_string()),
                m.invalid,
                m.conflict
            )),
            Err(e) => Some(format!("{name}: {e:?}")),
        })
        .collect()
}
const NONE: [&str; 0] = [];

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let (mut a, mut b) = (1u32, 0u32);
    for x in data {
        a = (a + u32::from(*x)) % 65521;
        b = (b + a) % 65521;
    }
    let n = data.len() as u16;
    let mut out = vec![0x78, 1, 1];
    out.extend(n.to_le_bytes());
    out.extend((!n).to_le_bytes());
    out.extend(data);
    out.extend((b << 16 | a).to_be_bytes());
    out
}

fn package(part: &str, data: &[u8]) -> Vec<u8> {
    let mut crc = u32::MAX;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                crc >> 1 ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    let mut head = vec![20u8, 0, 0, 0, 0, 0, 0, 0, 33, 0];
    for n in [!crc, data.len() as u32, data.len() as u32] {
        head.extend(n.to_le_bytes());
    }
    head.extend((part.len() as u16).to_le_bytes());
    head.extend([0, 0]);
    let mut out = [b"PK\x03\x04", &head[..], part.as_bytes(), data].concat();
    let at = out.len() as u32;
    out.extend([b"PK\x01\x02\x14\0", &head[..], &[0; 14], part.as_bytes()].concat());
    let size = out.len() as u32 - at;
    out.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    out.extend(size.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

#[test]
fn control() -> Test {
    let pdf = read(Format::Pdf, &dated("(D:20240601100000+02'00')"))?;
    assert_eq!(
        (pdf.modified, pdf.invalid, pdf.conflict),
        (at(JUNE), false, false)
    );
    let packed = zlib_stored(&xmp(JUNE));
    let mut o = pages();
    o.push(info("(D:20240601080000Z)"));
    o.push(stream(
        5,
        "/Type /Metadata /Subtype /XML /Filter /FlateDecode",
        &packed,
        "\r\n",
    ));
    assert_eq!(
        read(Format::Pdf, &Pdf::new().revision(&o, ROOT).0)?.modified,
        at(JUNE)
    );
    let core = br#"<c xmlns:d="http://purl.org/dc/terms/"><d:modified>2024-06-01T08:00:00Z</d:modified></c>"#;
    assert_eq!(
        read(Format::Ooxml, &package("docProps/core.xml", core))?.modified,
        at(JUNE)
    );
    let html = b"<head><meta name=\"dateModified\" content=\"2024-06-01T10:00:00+02:00\"></head>";
    assert_eq!(read(Format::Html, html)?.modified, at(JUNE));
    let m = matrix(&[
        Document::markdown("a", "---\nmodified: 2024-06-01T08:00:00Z\n---\nred blue"),
        Document::markdown("b", "---\nmodified: 2024-06-02T08:00:00Z\n---\nred gold"),
    ])?;
    assert_eq!(m.pairs()[0].score.words.changed, 1);
    assert!(m.lineage().tree[0].directed);
    Ok(())
}

#[test]
fn f01_pdf_offsets_from_quartz_and_ghostscript() -> Test {
    let dates = [
        "(D:20240601080000Z00'00')",
        "(D:20240601080000Z00'00)",
        "(D:20240601100000+02)",
        "(D:20240601100000+02')",
    ];
    assert_eq!(misread(Format::Pdf, dates.map(|d| (d, dated(d)))), NONE);
    Ok(())
}

#[test]
fn f02_indirect_info_dates() -> Test {
    let mut o = pages();
    o[0] = obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    o.push(info("7 0 R"));
    o.push(obj(7, "(D:20240601080000Z)"));
    let m = read(Format::Pdf, &Pdf::new().revision(&o, ROOT).0)?;
    assert_eq!((m.modified, m.invalid), (at(JUNE), false));
    Ok(())
}

#[test]
fn f03_line_end_after_flate_data() -> Test {
    let make = |data: &[u8], eol: &str| {
        let mut o = pages();
        o.push(info("(D:20240601080000Z)"));
        o.push(stream(
            5,
            "/Type /Metadata /Subtype /XML /Filter /FlateDecode",
            data,
            eol,
        ));
        read(Format::Pdf, &Pdf::new().revision(&o, ROOT).0).map(|m| m.modified)
    };
    let mut failed = [0, 0];
    let mut ends_in_cr = 0;
    for n in 0..2560 {
        let pad = format!("<!--{n:04}{}-->", "x".repeat(n % 256));
        let data = zlib_stored(&[&xmp(JUNE)[..], pad.as_bytes()].concat());
        ends_in_cr += usize::from(data.ends_with(b"\r"));
        for (i, eol) in ["\r", "\n"].iter().enumerate() {
            failed[i] += usize::from(make(&data, eol) != Ok(at(JUNE)));
        }
    }
    assert!(ends_in_cr > 0);
    assert_eq!(
        failed,
        [0, 0],
        "failures of 2560 with CR and with LF, {ends_in_cr} checksums end in 0x0D"
    );
    Ok(())
}

#[test]
fn f04_image_with_metadata() -> Test {
    let mut o = pages();
    o.push(info("(D:20240601080000Z)"));
    o.push(xmp_stream(5, JUNE));
    o.push(stream(6, "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Metadata 7 0 R", b"\x80", "\n"));
    o.push(stream(7, "/Type /Metadata /Subtype /XML", b"<a/>", "\n"));
    assert_eq!(
        read(Format::Pdf, &Pdf::new().revision(&o, ROOT).0).map(|m| m.modified),
        Ok(at(JUNE))
    );
    Ok(())
}

#[test]
fn f05_metadata_of_a_placed_page() -> Test {
    let mut o = pages();
    o[0] = obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    o.push(info("(D:20240601080000Z)"));
    o[2] = obj(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Resources << >> /Metadata 7 0 R >>",
    );
    o.push(xmp_stream(7, "2009-01-01T00:00:00Z"));
    let m = read(Format::Pdf, &Pdf::new().revision(&o, ROOT).0)?;
    assert_eq!((m.modified, m.conflict), (at(JUNE), false));
    Ok(())
}

#[test]
fn f06_superseded_revision() -> Test {
    let mut o = pages();
    o.push(info("(D:20200101000000Z)"));
    o.push(xmp_stream(5, "2020-01-01T00:00:00Z"));
    let pdf = Pdf::new().revision(&o, ROOT);
    let pdf = pdf.revision(&[info("(D:20240601080000Z)"), xmp_stream(5, JUNE)], ROOT);
    let m = read(Format::Pdf, &pdf.0)?;
    assert_eq!((m.modified, m.conflict), (at(JUNE), false));
    Ok(())
}

#[test]
fn f07_one_bad_header_stops_the_matrix() -> Test {
    let mut o = pages();
    o.push(info("(D:20240601080000Z)"));
    o.push(stream(
        5,
        "/Type /Metadata /Subtype /XML",
        b"<title><<title.data>></title>",
        "\n",
    ));
    let word = Pdf::new().revision(&o, ROOT).0;
    let latin = b"<html><head><meta charset=\"windows-1252\"><title>Caf\xe9</title></head><body>Caf\xe9</body></html>";
    let inputs = [
        (Format::Pdf, &word[..]),
        (Format::Html, latin),
        (Format::Text, b"Caf\xe9"),
    ];
    let results = inputs.map(|(format, bytes)| {
        let bad = Document {
            label: "bad",
            format,
            bytes,
            text: "Café",
            fallback: None,
        };
        matrix(&[Document::markdown("a", "Café"), bad]).map(|m| m.pairs().len())
    });
    assert_eq!(results, [Ok(1); 3]);
    Ok(())
}

#[test]
fn f08_thematic_breaks_are_text() -> Test {
    let m = matrix(&[
        Document::markdown("a", "---\n\nThe fee is 100 euros.\n\n---\n\nSigned."),
        Document::markdown("b", "---\n\nThe fee is 900 euros.\n\n---\n\nSigned."),
    ])?;
    assert_eq!(m.pairs()[0].score.words.changed, 1);
    assert_ne!(m.pairs()[0].score.similarity_bp, 10_000);
    Ok(())
}

#[test]
fn f09_stream_length_bounds_an_attachment() -> Test {
    let mut inner = pages();
    inner[0] = obj(1, "<< /Type /Catalog /Pages 2 0 R >>");
    inner.push(info("(D:20010101000000Z)"));
    inner.push(stream(6, "", b"x", "\n"));
    inner.push(info("(D:20010101000000Z)"));
    let inner = Pdf::new().revision(&inner, ROOT).0;
    let mut o = pages();
    o[0] = obj(
        1,
        "<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names [(a.pdf) 8 0 R] >> >> >>",
    );
    o.push(info("(D:20240601080000Z)"));
    o.push(stream(7, "/Type /EmbeddedFile", &inner, "\n"));
    o.push(obj(
        8,
        "<< /Type /Filespec /F (a.pdf) /EF << /F 7 0 R >> >>",
    ));
    let pdf = Pdf::new().revision(&o, ROOT).0;
    assert_eq!(misread(Format::Pdf, [("attachment", pdf)]), NONE);
    Ok(())
}

#[test]
fn f10_yaml_timestamps() -> Test {
    let dates = [
        "2024-06-01 10:00:00 +0200",
        "2024-06-01 10:00:00 +02:00",
        "2024-06-01T10:00:00+02",
        "2024-06-01 08:00:00 Z",
    ];
    let cases = dates.map(|d| (d, format!("---\nmodified: {d}\n---\n").into_bytes()));
    assert_eq!(misread(Format::Text, cases), NONE);
    Ok(())
}

#[test]
fn f11_html_meta_syntax() -> Test {
    let tags = [
        "<meta name=dateModified content=\"2024-06-01T10:00:00&#43;02:00\">",
        "<meta data-app name=\"dateModified\" content=\"2024-06-01T08:00:00Z\">",
        "<meta name=\"description\" content=\"A > <body>\"><meta name=\"dateModified\" content=\"2024-06-01T08:00:00Z\">",
        "<meta name=\"dateModified\" property=\"og:updated_time\" content=\"2024-06-01T08:00:00Z\">",
    ];
    let cases = tags.map(|t| (t, format!("<head>{t}</head>").into_bytes()));
    assert_eq!(misread(Format::Html, cases), NONE);
    Ok(())
}

#[test]
fn f12_core_properties_part_name() -> Test {
    let core = br#"<c xmlns:d="http://purl.org/dc/terms/"><d:modified>2024-06-01T08:00:00Z</d:modified></c>"#;
    let part = "package/services/metadata/core-properties/0f.psmdcp";
    assert_eq!(
        read(Format::Ooxml, &package(part, core))?.modified,
        at(JUNE)
    );
    Ok(())
}

#[test]
fn f13_pdf_text_strings() -> Test {
    let wide: String = "D:20240601080000Z"
        .chars()
        .map(|c| format!("{:04X}", c as u32))
        .collect();
    let wide = format!("<FEFF{wide}>");
    let dates = [
        "(D\\07220240601080000Z)",
        "(D:20240601\\\n080000Z)",
        &wide,
        "<443A323032343036303130383030303>",
    ];
    assert_eq!(misread(Format::Pdf, dates.map(|d| (d, dated(d)))), NONE);
    Ok(())
}

#[test]
fn f14_split_xml_text() -> Test {
    let values = [
        "2024-06-01<!-- c -->T08:00:00Z",
        "<![CDATA[2024-06-01]]>T08:00:00Z",
    ];
    let cases = values.map(|v| {
        let core =
            format!("<c xmlns:d=\"http://purl.org/dc/terms/\"><d:modified>{v}</d:modified></c>");
        (v, package("docProps/core.xml", core.as_bytes()))
    });
    assert_eq!(misread(Format::Ooxml, cases), NONE);
    Ok(())
}

#[test]
fn f15_yaml_structure() -> Test {
    let files = [
        "# Release notes\n---\nmodified: 2024-06-01T08:00:00Z\n",
        "%YAML 1.2\n---\nmodified: 2024-06-01T08:00:00Z\n",
        "\"modified\": 2024-06-01T08:00:00Z\n",
        "modified: 2024-06-01T08:00:00Z\ncreated:\n",
    ];
    assert_eq!(misread(Format::Yaml, files.map(|f| (f, f.into()))), NONE);
    Ok(())
}

#[test]
fn f16_unspaced_scripts() -> Test {
    let a = "甲方应在收到发票后三十日内向乙方支付全部款项。".repeat(10);
    let b = a.replacen("三十", "六十", 1);
    let c = "An unrelated note";
    let m = matrix(&[
        Document::markdown("a", &a),
        Document::markdown("b", &b),
        Document::markdown("c", c),
    ])?;
    assert!(
        m.pairs()[0].score.similarity_bp > 9_000,
        "{} bp",
        m.pairs()[0].score.similarity_bp
    );
    assert!(!m.versions()[0].outlier);
    Ok(())
}

#[test]
fn f17_large_packet_ignores_the_caller_budget() -> Test {
    let raw = String::from_utf8(xmp(JUNE))
        .unwrap_or_default()
        .replace("</r:RDF>", &format!("{}</r:RDF>", "<r:a/>".repeat(100_000)));
    let mut f = fuel();
    let m = extract(Format::Xmp, raw.as_bytes(), None, &mut f);
    assert_eq!(
        m.map(|m| m.modified),
        Ok(at(JUNE)),
        "{} bytes left",
        f.bytes_left()
    );
    Ok(())
}

#[test]
fn f18_tree_tie_break() -> Test {
    let m = matrix(&[
        Document::markdown("a", "---\nmodified: 2024-01-01\n---\nx p"),
        Document::markdown("b", "---\nmodified: 2024-01-02\n---\nx q"),
        Document::markdown("c", "---\nmodified: 2024-01-03\n---\nx r"),
    ])?;
    let edges: Vec<_> = m.lineage().tree.iter().map(|e| (e.a, e.b)).collect();
    assert_eq!(m.lineage().chronology, [0, 1, 2]);
    assert_eq!(edges, [(0, 1), (1, 2)]);
    Ok(())
}
