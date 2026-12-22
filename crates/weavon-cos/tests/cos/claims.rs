use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, Object, Xmp, merge_documents};

use crate::common::{Pdf, no_repair};

fn pdfa(level: &str) -> String {
    format!("<pdfaid:part>2</pdfaid:part>\n<pdfaid:conformance>{level}</pdfaid:conformance>")
}

const UA: &str = "<pdfuaid:part>1</pdfuaid:part>";

fn file(title: &str, attributes: &str, claims: &str, channels: u8) -> Vec<u8> {
    let packet = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" \
         xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"{attributes}><dc:title><rdf:Alt>\
         <rdf:li xml:lang=\"x-default\">{title}</rdf:li></rdf:Alt></dc:title>{claims}\
         </rdf:Description></rdf:RDF></x:xmpmeta>"
    );
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /StructTreeRoot 4 0 R /MarkInfo <</Marked true>> \
         /Metadata 6 0 R /OutputIntents [7 0 R]>>",
    )
    .object(2, "<</Type /Pages /Count 1 /Kids [3 0 R]>>")
    .object(
        3,
        "<</Type /Page /Parent 2 0 R /MediaBox [0 0 90 90] /StructParents 0 /Contents 8 0 R>>",
    )
    .object(
        4,
        "<</Type /StructTreeRoot /K 5 0 R /ParentTree <</Nums [0 [5 0 R]]>>>>",
    )
    .object(5, "<</Type /StructElem /S /P /P 4 0 R /Pg 3 0 R /K 0>>")
    .stream(6, "/Type /Metadata /Subtype /XML", packet.as_bytes())
    .object(
        7,
        "<</Type /OutputIntent /S /GTS_PDFA1 /DestOutputProfile 9 0 R>>",
    )
    .stream(8, "", b"/P <</MCID 0>> BDC 0 0 9 9 re f EMC")
    .stream(9, &format!("/N {channels}"), b"a profile");
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn merged_packet(first: &[u8], second: &[u8]) -> String {
    let (first, second) = (SliceSource(first), SliceSource(second));
    let first = CosDoc::open(&first, no_repair()).unwrap();
    let second = CosDoc::open(&second, no_repair()).unwrap();
    let mut out = Vec::new();
    merge_documents(&[&first, &second], &no_repair(), &mut out).unwrap();
    let source = SliceSource(&out[..]);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let catalog = doc.resolve(&Object::Ref(doc.root().unwrap())).unwrap();
    let metadata = catalog.dict().unwrap().get(b"Metadata").unwrap();
    let packet = doc.resolve(metadata).unwrap();
    let packet = doc.decode_stream(packet.as_stream().unwrap()).unwrap();
    String::from_utf8(packet).unwrap()
}

#[test]
fn a_merged_file_makes_the_claims_of_each_source() {
    let both = pdfa("U") + UA;
    let attributes = " pdfaid:part=\"2\" pdfaid:conformance=\"U\" pdfuaid:part='1'";
    let first = [("", both.as_str()), (attributes, "")];
    for (attributes, claims) in first {
        for (other, channels, keeps_archive, keeps_ua) in [
            (both.as_str(), 3, true, true),
            (&pdfa("A"), 3, true, false),
            (&pdfa("B"), 3, false, false),
            (&both, 4, false, true),
            (UA, 3, false, true),
            ("", 3, false, false),
        ] {
            let first = file("First", attributes, claims, 3);
            let packet = merged_packet(&first, &file("Second", "", other, channels));
            assert_eq!(
                packet.contains("pdfaid:part"),
                keeps_archive,
                "{other}: {packet}"
            );
            assert_eq!(
                packet.contains("pdfaid:conformance"),
                keeps_archive,
                "{packet}"
            );
            assert_eq!(
                packet.contains("pdfuaid:part"),
                keeps_ua,
                "{other}: {packet}"
            );
            assert!(
                packet.contains(">First</rdf:li></rdf:Alt></dc:title>"),
                "{packet}"
            );
        }
    }
}

#[test]
fn an_xmp_property_reads_as_one_text_with_a_line_for_each_item() {
    let packet = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
        <rdf:Description xmlns:dc=\"http://purl.org/dc/elements/1.1/\" dc:source=\"a &amp; b\">\
        <dc:creator><rdf:Seq><rdf:li>Ann</rdf:li><rdf:li>Bo</rdf:li></rdf:Seq></dc:creator>\
        </rdf:Description></rdf:RDF>";
    let xmp = Xmp::parse(packet, &CosLimits::default()).unwrap();
    let get = |local| xmp.get("http://purl.org/dc/elements/1.1/", local);
    assert_eq!(get("source"), Some("a & b"));
    assert_eq!(get("creator"), Some("Ann\nBo"));
    assert_eq!(get("title"), None);
}
