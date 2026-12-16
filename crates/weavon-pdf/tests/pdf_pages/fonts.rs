//! The glyphs of composite fonts.

use weavon_pages::{GlyphRun, Page, PageItem};

use super::{only_page, pdf, stream};

const DESCRIPTOR: &str = "<< /Type /FontDescriptor /FontName /TestCid /Flags 4 \
                          /FontBBox [0 -200 1000 800] /ItalicAngle 0 /Ascent 800 \
                          /Descent -200 /CapHeight 700 /StemV 80 >>";

/// A page with one Type 0 font, `/F1`, `/F2` and so on, for each pair of an
/// encoding and the entries of the descendant font. The `extra` objects
/// start at object 5.
fn cid_page(fonts: &[(&str, &str)], extra: &[Vec<u8>], content: &[u8]) -> Page {
    let first_font = 5 + extra.len();
    let names: Vec<String> = (0..fonts.len())
        .map(|index| format!("/F{} {} 0 R", index + 1, first_font + 2 * index))
        .collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << {} >> >> >>",
            names.join(" ")
        )
        .into_bytes(),
        stream("", content),
    ];
    objects.extend_from_slice(extra);
    for (index, (encoding, descendant)) in fonts.iter().enumerate() {
        let id = first_font + 2 * index;
        objects.push(
            format!(
                "<< /Type /Font /Subtype /Type0 /BaseFont /TestCid /Encoding {encoding} \
                 /DescendantFonts [{} 0 R] >>",
                id + 1
            )
            .into_bytes(),
        );
        objects.push(
            format!(
                "<< /Type /Font /BaseFont /TestCid /CIDSystemInfo << /Registry (Adobe) \
                 /Ordering (Identity) /Supplement 0 >> /FontDescriptor {DESCRIPTOR} {descendant} >>"
            )
            .into_bytes(),
        );
    }
    only_page(&pdf(&objects))
}

fn runs(page: &Page) -> Vec<&GlyphRun> {
    page.items
        .iter()
        .filter_map(|item| match item {
            PageItem::GlyphRun(run) => Some(run),
            _ => None,
        })
        .collect()
}

#[test]
fn a_cid_to_gid_map_gives_the_glyph_ids_of_a_truetype_cid_font() {
    let map = stream("", &[0, 0, 0, 37, 0, 5]);
    let page = cid_page(
        &[
            ("/Identity-H", "/Subtype /CIDFontType2 /CIDToGIDMap 5 0 R"),
            ("/Identity-H", "/Subtype /CIDFontType2 /CIDToGIDMap /Identity"),
            ("/Identity-H", "/Subtype /CIDFontType0"),
        ],
        &[map],
        b"BT /F1 10 Tf 100 600 Td <000100020009> Tj ET\n\
          BT /F2 10 Tf 100 500 Td <00010002> Tj ET\n\
          BT /F3 10 Tf 100 400 Td <00010002> Tj ET",
    );
    let ids: Vec<Vec<u32>> = runs(&page)
        .iter()
        .map(|run| run.glyphs.iter().map(|glyph| glyph.glyph_id).collect())
        .collect();
    assert_eq!(ids, [vec![37, 5, 0], vec![1, 2], vec![1, 2]]);
}
