use std::fmt::Write as _;

pub(crate) fn pdf(pages: usize) -> Vec<u8> {
    file(&objects(pages))
}

pub(crate) fn objects(pages: usize) -> Vec<String> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        String::new(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /CMMI10 /Encoding /StandardEncoding >>"
            .to_owned(),
        "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray \
         /BitsPerComponent 8 /Length 1 >>\nstream\n0\nendstream"
            .to_owned(),
    ];
    let mut kids = String::new();
    for page in 1..=pages {
        let mut content = String::new();
        let mut line = |font: &str, size: u32, x: u32, y: u32, text: &str| {
            writeln!(content, "BT /{font} {size} Tf {x} {y} Td ({text}) Tj ET").unwrap();
        };
        line("F1", 9, 72, 760, "Annual report");
        line("F1", 20, 72, 670, &format!("Chapter {page}"));
        for row in 0..4 {
            let text = format!("Line {row} of the body text of page {page} goes on.");
            line("F1", 11, 72, 640 - 14 * row, &text);
        }
        line("F1", 11, 72, 580, "- Pens and paper");
        line("F1", 11, 72, 566, "- Ink and brushes");
        line("F2", 11, 250, 530, "E = m + k");
        let rows = [
            ["Item", "Count", "Price"],
            ["Pens", "12", "4.80"],
            ["Ink", "3", "9.00"],
        ];
        for (y, row) in (0..).map(|row| 480 - 20 * row).zip(rows) {
            for (x, cell) in (0..).map(|column| 72 + 150 * column).zip(row) {
                line("F1", 11, x, y, cell);
            }
        }
        line("F1", 11, 72, 285, "Figure 1: The plan of the house.");
        line("F1", 9, 300, 30, &page.to_string());
        content.push_str("q 200 0 0 100 72 300 cm /Im1 Do Q\n");
        let first = objects.len() + 1;
        write!(kids, "{first} 0 R ").unwrap();
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {} 0 R /Resources \
             << /Font << /F1 3 0 R /F2 4 0 R >> /XObject << /Im1 5 0 R >> >> >>",
            first + 1
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ));
    }
    objects[1] = format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>");
    objects
}

pub(crate) fn file(objects: &[String]) -> Vec<u8> {
    let mut out = "%PDF-1.7\n".to_owned();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (index, object) in objects.iter().enumerate() {
        writeln!(xref, "{:010} 00000 n ", out.len()).unwrap();
        writeln!(out, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
    }
    let at = out.len();
    write!(
        out,
        "{xref}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n",
        objects.len() + 1
    )
    .unwrap();
    out.into_bytes()
}
