#[path = "common/pdf.rs"]
mod pdf;
use pdf::pdf;
use weavon_pdf_decompile::*;

#[test]
fn streams_fonts_and_matrices() {
    let data = pdf(&[
        r"BT /F 12 Tf 1 0 0 1 36 700 Tm (A\050B\051) Tj 0 -15 TD [(x) -500 <79>] TJ T* (z) Tj ET 20 20 170 30 re S q 100 0 0 50 300 300 cm /Pic Do Q",
        "BT /C 10 Tf 20 400 Td (plain) Tj ET",
    ]);
    let parsed = extract_pdf(&data, &mut default_fuel()).unwrap();
    let a = &parsed.pages[0].atoms;
    assert_eq!(a[0].run().unwrap().text, "A(B)");
    assert_eq!((a[0].bounds.x, a[0].bounds.w), (36000, 24000));
    assert_eq!(a[2].bounds.x, 48000);
    assert_eq!(a[3].run().unwrap().baseline, 130000);
    assert_eq!(
        a[4..8]
            .iter()
            .filter(|a| matches!(a.paint, Paint::Rule))
            .count(),
        4
    );
    assert_eq!(
        a[8].bounds,
        Rect {
            x: 300000,
            y: 450000,
            w: 100000,
            h: 50000
        }
    );
    assert_eq!(parsed.pages[1].atoms[0].bounds.w, 30000);
}

#[test]
fn malformed_and_bounded() {
    for s in [
        "BT (oops) Tj ET",
        "BT /F 10 Tf (lost) (kept) Tj ET",
        "BT /F 10 Tf [(kept)] [(lost)] TJ ET",
        "BT /F 10 Tf (lost) T* (kept) Tj ET",
        "BT /F 12 Tf (unterminated Tj ET",
        "Q",
        "BT /F 10 Tf [<ff>] TJ",
        "/Missing Do",
        "q",
        "[[]",
        "BT /F 12 Tf 1 2 3 Tm ET",
    ] {
        let mut f = default_fuel();
        assert!(extract_pdf(&pdf(&[s]), &mut f).is_err(), "{s}");
        assert_eq!(f.depth(), 0);
    }
    let bytes = pdf(&["BT /F 10 Tf (ok) Tj ET"]);
    for n in (0..bytes.len() - 4).step_by(17) {
        assert!(extract_pdf(&bytes[..n], &mut default_fuel()).is_err())
    }
    for mut f in [
        Fuel::new(32, 999999, 24),
        Fuel::new(999999, 5, 24),
        Fuel::new(999999, 999999, 1),
    ] {
        assert!(matches!(extract_pdf(&bytes, &mut f), Err(Error::Budget(_))));
        assert_eq!(f.depth(), 0)
    }
}

#[test]
fn indexed_objects_unicode_and_incremental_revision() {
    use weavon_base::deflate::{Encoding, encode_zlib};
    let stream = |header: &str, raw: &[u8]| {
        let bytes = encode_zlib(raw, Encoding::Fixed, &mut default_fuel()).unwrap();
        let mut result = format!(
            "<< {header} /Filter /FlateDecode /Length {} >>\nstream\n",
            bytes.len()
        )
        .into_bytes();
        result.extend(bytes);
        result.extend(b"\nendstream");
        result
    };
    let cmap=b"2 beginbfchar <01> <4e2d> <02> <d83dde80> endbfchar 1 beginbfrange <03> <05> <0041> endbfrange";
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 600 800] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Resources << /Font << /F 4 0 R >> >> /Contents 5 0 R >>"
            .to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".to_vec(),
        stream("", b"BT /F 10 Tf 60 730 Td <0102030405> Tj ET"),
        stream("", cmap),
    ];
    let mut d = b"%PDF-1.7\n".to_vec();
    let mut offsets = vec![0, 0, 0, 0, 0, 255, 255];
    for (i, object) in objects.into_iter().enumerate() {
        offsets.push(1);
        offsets.extend((d.len() as u32).to_be_bytes());
        offsets.extend([0, 0]);
        d.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        d.extend(object);
        d.extend(b"\nendobj\n");
    }
    let tail = d.len();
    offsets.push(1);
    offsets.extend((tail as u32).to_be_bytes());
    offsets.extend([0, 0]);
    d.extend(b"7 0 obj\n");
    d.extend(stream(
        "/Type /XRef /Root 1 0 R /Size 8 /W [1 4 2]",
        &offsets,
    ));
    d.extend(format!("\nendobj\nstartxref\n{tail}\n%%EOF\n").as_bytes());
    let read = |bytes: &[u8]| {
        extract_pdf(bytes, &mut default_fuel()).unwrap().pages[0].atoms[0]
            .run()
            .unwrap()
            .text
            .clone()
    };
    assert_eq!(read(&d), "中🚀ABC");
    let edit = d.len();
    d.extend(b"5 0 obj\n");
    d.extend(stream("", b"BT /F 10 Tf 60 730 Td <050403> Tj ET"));
    d.extend(b"\nendobj\n");
    let xref = d.len();
    d.extend(format!("xref\n5 1\n{edit:010} 00000 n \ntrailer\n<< /Size 8 /Prev {tail} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    assert_eq!(read(&d), "CBA");
}
