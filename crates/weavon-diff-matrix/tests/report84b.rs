use weavon_diff_matrix::*;

const JUNE: &str = "2024-06-01T08:00:00Z";
const DATED: &str = "<< /ModDate (D:20240601080000Z) >>";
const CATALOG: &str = "<< /Type /Catalog /Pages 2 0 R >>";
const PAGES: &str = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>";
const PAGE: &str = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Resources << >> >>";

/// Describe the result unless the file gives exactly 08:00 on June 1, 2024.
fn misread(format: Format, bytes: &[u8]) -> Option<String> {
    let result = extract(format, bytes, None, &mut Fuel::new(1 << 26, 1 << 28, 64));
    let good = |m: &Metadata| m.reliable().is_some_and(|d| d.to_string() == JUNE);
    (!result.as_ref().is_ok_and(good)).then(|| format!("{result:?}"))
}

fn table(objects: &[(usize, usize)], trailer: &str) -> String {
    let size = objects.iter().map(|o| o.0 + 1).max().unwrap_or(0);
    let rows: String = objects
        .iter()
        .map(|(id, at)| format!("{id} 1\n{at:010} 00000 n \n"))
        .collect();
    format!("xref\n0 1\n0000000000 65535 f \n{rows}trailer\n<< /Size {size} {trailer} >>\n")
}
fn plain(objects: &[(usize, &str)], end: &str) -> String {
    let mut out = String::from("%PDF-1.7\n");
    let mut places = Vec::new();
    for (id, body) in objects {
        places.push((*id, out.len()));
        out += &format!("{id} 0 obj\n{body}\n{end}");
    }
    let start = out.len();
    out + &table(&places, "/Root 1 0 R /Info 4 0 R") + &format!("startxref\n{start}\n%%EOF\n")
}
fn base(info: &str) -> [(usize, &str); 4] {
    [(1, CATALOG), (2, PAGES), (3, PAGE), (4, info)]
}

#[test]
fn control() {
    assert_eq!(
        misread(Format::Pdf, plain(&base(DATED), "endobj\n").as_bytes()),
        None
    );
}

/// A linearized file puts `/Root` and `/Info` in the first trailer. The last one has `/Size`.
fn linearized() -> String {
    let (mut at, mut main, mut out) = ([0; 5], 0, String::new());
    for _ in 0..2 {
        out = String::from("%PDF-1.7\n");
        let first = out.len();
        let trailer = format!("/Root 1 0 R /Info 4 0 R /Prev {main:010}");
        out += &table(&[(1, at[1]), (4, at[4])], &trailer);
        out += "startxref\n0\n%%EOF\n";
        for (id, body) in base(DATED) {
            at[id] = out.len();
            out += &format!("{id} 0 obj\n{body}\nendobj\n");
        }
        main = out.len();
        out += &table(&[(2, at[2]), (3, at[3])], "");
        out += &format!("startxref\n{first}\n%%EOF\n");
    }
    out
}

#[test]
fn r1_linearized_pdf_keeps_its_date() {
    assert_eq!(misread(Format::Pdf, linearized().as_bytes()), None);
}

#[test]
fn r2_missing_endobj_keeps_the_date() {
    assert_eq!(
        misread(Format::Pdf, plain(&base(DATED), "").as_bytes()),
        None
    );
}

#[test]
fn r2_empty_object_keeps_the_date() {
    let mut objects = base(DATED).to_vec();
    objects.push((5, ""));
    assert_eq!(
        misread(Format::Pdf, plain(&objects, "endobj\n").as_bytes()),
        None
    );
}

#[test]
fn r3_markup_before_a_head_date() {
    let bad: Vec<_> = [
        "<?xml version=\"1.0\"?><html><head>",
        "<html><head><meta charset=\"utf-8\"></meta>",
        "<html><head><link rel=\"icon\" href=\"a.png\"></link>",
        "<html><head><![if !IE]><link rel=\"icon\" href=\"a.png\"><![endif]>",
    ]
    .into_iter()
    .filter_map(|s| {
        let page = format!("{s}<meta name=\"dateModified\" content=\"{JUNE}\"></head>");
        misread(Format::Html, page.as_bytes()).map(|r| format!("{s}: {r}"))
    })
    .collect();
    assert_eq!(bad, [""; 0]);
}

#[test]
fn r4_indented_xml_date() {
    let (open, close) = ("\n                ", "\n            ");
    let xmp = format!(
        "<x xmlns:p=\"http://ns.adobe.com/xap/1.0/\"><p:ModifyDate>{open}{JUNE}{close}</p:ModifyDate></x>"
    );
    assert_eq!(misread(Format::Xmp, xmp.as_bytes()), None);
}

#[test]
fn f01_zone_written_by_libreoffice() {
    let info = "<< /ModDate (D:20240601080000Z') >>";
    assert_eq!(
        misread(Format::Pdf, plain(&base(info), "endobj\n").as_bytes()),
        None
    );
}

#[test]
fn f08_prose_with_one_colon_line_is_text() -> Result<()> {
    let text = |fee| format!("---\nThe fee is {fee} euros.\nPayment: 30 days\n---\nSigned.\n");
    let (a, b) = (text(100), text(900));
    let docs = [Document::markdown("a", &a), Document::markdown("b", &b)];
    let m = compare(
        &docs,
        Options::default(),
        &mut Fuel::new(1 << 20, 1 << 20, 64),
    )?;
    assert_eq!(m.pairs()[0].score.words.changed, 1);
    Ok(())
}

fn attachment() -> String {
    let old = "<< /ModDate (D:20010101000000Z) >>";
    let content = "<< /Length 1 >>\nstream\nx\nendstream";
    let inner = plain(
        &[(1, CATALOG), (2, PAGES), (3, PAGE), (6, content), (4, old)],
        "endobj\n",
    );
    let file = format!("<< /Type /EmbeddedFile /Length 9 0 R >>\nstream\n{inner}\nendstream");
    let size = inner.len().to_string();
    let names =
        "<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names [(a) 8 0 R] >> >> >>";
    let spec = "<< /Type /Filespec /F (a.pdf) /EF << /F 7 0 R >> >>";
    plain(
        &[
            (1, names),
            (2, PAGES),
            (3, PAGE),
            (4, DATED),
            (8, spec),
            (7, &file),
            (9, &size),
        ],
        "endobj\n",
    )
}

#[test]
fn f09_attachment_with_an_indirect_length() {
    assert_eq!(misread(Format::Pdf, attachment().as_bytes()), None);
}
