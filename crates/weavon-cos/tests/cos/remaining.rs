use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, ObjRef, RedactTarget, RemainingText, remaining_text};

use crate::common::{Pdf, no_repair};

const FONT: &str =
    "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>";
const PACKET: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
    <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
    <rdf:Description rdf:about=\"\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\">\
    <pdf:Keywords>in the metadata</pdf:Keywords></rdf:Description></rdf:RDF></x:xmpmeta>";

fn document() -> Vec<u8> {
    let shows = |text: &str| format!("BT /F1 12 Tf 2 5 Td ({text}) Tj ET").into_bytes();
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 99 9] /Resources <</Font <</F1 5 0 R>>>>";
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /Metadata 9 0 R /AcroForm <</Fields [6 0 R]>>>>",
    )
    .object(
        2,
        "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
    )
    .object(
        3,
        "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Annots [6 0 R] \
         /Resources <</Font <</F1 5 0 R>> /XObject <</Seal 7 0 R>>>>>>",
    )
    .stream(
        4,
        "",
        b"/Seal Do BT /F1 12 Tf 72 700 Td (on the page) Tj 0 -20 Td (in a line) Tj ET \
          /Span <</ActualText (at a point)>> DP",
    )
    .object(5, FONT)
    .object(
        6,
        "<</Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (in the value) \
         /Rect [0 0 99 9] /AP <</N 8 0 R>>>>",
    )
    .stream(7, form, &shows("in a form"))
    .stream(8, form, &shows("in an appearance"))
    .stream(9, "/Type /Metadata /Subtype /XML", PACKET.as_bytes());
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn remaining(terms: &[&str]) -> RemainingText {
    let bytes = document();
    let source = SliceSource(bytes.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let target = |text: &&str| RedactTarget::Text {
        text: (*text).to_owned(),
        ignore_case: false,
    };
    let targets: Vec<RedactTarget> = terms.iter().map(target).collect();
    remaining_text(&doc, &targets).unwrap()
}

#[test]
fn the_remaining_text_is_each_text_of_the_file() {
    let found = remaining(&[]);
    assert!(!found.holds_target);
    assert_eq!(found.unchecked, Vec::<ObjRef>::new());
    let mut texts = found.texts;
    texts.sort();
    texts.retain(|text| !text.is_empty());
    assert_eq!(
        texts,
        [
            "Seal",
            "at a point",
            "in a form\non the page\nin a line",
            "in an appearance",
            "in the metadata",
            "in the value",
            "name",
        ]
    );
}

#[test]
fn a_target_is_found_in_each_place_and_leaves_the_remaining_text() {
    for term in [
        "point",
        "form",
        "page",
        "appearance",
        "metadata",
        "value",
        "Seal",
    ] {
        let found = remaining(&[term]);
        assert!(found.holds_target, "{term}");
        assert!(!found.texts.iter().any(|text| text.contains(term)));
        assert!(found.texts.iter().any(|text| text == "name"), "{term}");
    }
    for word in ["Widget", "MediaBox", "Value", "xmpmeta", "Helvetica"] {
        assert!(!remaining(&[word]).holds_target, "{word}");
    }
}
