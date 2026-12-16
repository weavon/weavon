//! The colour and the opacity of the items.

use weavon_pages::Color;

use super::{font, only_page, pdf, run, stream};

#[test]
fn fill_and_stroke_text_with_a_clear_fill_shows_its_stroke() {
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 4 0 R >> \
          /ExtGState << /Clear << /ca 0 /CA 1 >> >> >> >>"
            .to_vec(),
        font().into_bytes(),
        stream(
            "",
            b"/Clear gs 1 0 0 RG BT /F1 10 Tf\n\
              2 Tr 100 600 Td (Outlined) Tj\n\
              6 Tr 0 -20 Td (Clipped) Tj\n\
              0 Tr 0 -20 Td (Filled) Tj ET",
        ),
    ];
    let page = only_page(&pdf(&objects));
    let red = Color::Rgba {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    for text in ["Outlined", "Clipped"] {
        let shown = run(&page, text);
        assert!(!shown.is_invisible(), "{shown:?}");
        assert_eq!((shown.color, shown.opacity), (red, 1.0), "{text}");
    }
    assert!(run(&page, "Filled").is_invisible());
}
