use weavon_base::deflate::{Encoding, encode_zlib};
use weavon_pdf_decompile::default_fuel;

pub fn pdf(streams: &[&str]) -> Vec<u8> {
    let kids = (0..streams.len())
        .map(|i| format!("{} 0 R", 6 + i * 2))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objs=vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} /MediaBox [0 0 600 800] /Resources << /Font << /F 3 0 R /C 4 0 R >> /XObject << /Pic 5 0 R >> >> >>",streams.len()).into_bytes(),
        format!("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /FirstChar 32 /LastChar 255 /Widths [{}] >>","500 ".repeat(224)).into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_vec(),
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceRGB /Length 3 >>\nstream\nRGB\nendstream".to_vec(),
    ];
    for (i, s) in streams.iter().enumerate() {
        let data = if i % 2 == 0 {
            encode_zlib(s.as_bytes(), Encoding::Fixed, &mut default_fuel()).unwrap()
        } else {
            s.as_bytes().to_vec()
        };
        let filter = if i % 2 == 0 {
            "/Filter /FlateDecode"
        } else {
            ""
        };
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /Contents {} 0 R >>",
                i * 2 + 7
            )
            .into_bytes(),
        );
        let mut body = format!("<< /Length {} {filter} >>\nstream\n", data.len()).into_bytes();
        body.extend(data);
        body.extend(b"\nendstream");
        objs.push(body);
    }
    let mut out = b"%PDF-1.7\n".to_vec();
    let n = objs.len() + 1;
    let mut xref = format!("xref\n0 {n}\n0000000000 65535 f \n");
    for (i, obj) in objs.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(obj);
        out.extend(b"\nendobj\n");
    }
    out.extend(
        format!(
            "{xref}trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            out.len()
        )
        .as_bytes(),
    );
    out
}
