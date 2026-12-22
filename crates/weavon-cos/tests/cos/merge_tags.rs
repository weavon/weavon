use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosError, Dict, Indirect, ObjRef, Object, StandardClaims, TagSources, merge_tags,
};

use crate::common::{Pdf, no_repair};

const FORM: &str = "Below";
const MARKS: &[u8] = b"/P <</MCID 0>> BDC 0 0 9 9 re f EMC";

/// A tagged page with one paragraph and one link.
fn attached(mark_info: &str) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, &format!("<</Type /Catalog /Pages 2 0 R /Lang (de) {mark_info} /StructTreeRoot 6 0 R>>"))
        .object(2, "<</Type /Pages /Count 1 /Kids [3 0 R]>>")
        .object(3, "<</Type /Page /Parent 2 0 R /MediaBox [0 0 90 90] /StructParents 0 /Contents 4 0 R /Annots [5 0 R]>>")
        .stream(4, "", MARKS)
        .object(5, "<</Type /Annot /Subtype /Link /Rect [0 0 9 9] /StructParent 1 /Contents (Link)>>")
        .object(6, "<</Type /StructTreeRoot /K 7 0 R /ParentTree <</Nums [0 [8 0 R] 1 9 0 R]>>>>")
        .object(7, "<</Type /StructElem /S /Document /P 6 0 R /K [8 0 R 9 0 R]>>")
        .object(8, "<</Type /StructElem /S /H1 /P 7 0 R /Pg 3 0 R /K 0>>")
        .object(9, "<</Type /StructElem /S /Link /P 7 0 R /Pg 3 0 R /K <</Type /OBJR /Obj 5 0 R>>>>");
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

/// A tagged page after an untagged copy of the page of [`attached`]. With
/// `stamped`, the content of the copy is in a form XObject.
fn combined(stamped: bool) -> Vec<u8> {
    let copy = if stamped {
        "/Contents 10 0 R /Resources <</XObject <</Below 11 0 R>>>>"
    } else {
        "/Contents 11 0 R"
    };
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 90 90]";
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /Lang (en) /StructTreeRoot 6 0 R>>",
    )
    .object(2, "<</Type /Pages /Count 2 /Kids [9 0 R 3 0 R]>>")
    .object(
        3,
        "<</Type /Page /Parent 2 0 R /MediaBox [0 0 90 90] /StructParents 0 /Contents 4 0 R>>",
    )
    .stream(4, "", MARKS)
    .object(
        6,
        "<</Type /StructTreeRoot /K 7 0 R /ParentTree <</Nums [0 [8 0 R]]>>>>",
    )
    .object(7, "<</Type /StructElem /S /Document /P 6 0 R /K [8 0 R]>>")
    .object(8, "<</Type /StructElem /S /P /P 7 0 R /Pg 3 0 R /K 0>>")
    .object(
        9,
        &format!("<</Type /Page /Parent 2 0 R /MediaBox [0 0 90 90] /Annots [12 0 R] {copy}>>"),
    )
    .stream(10, "", b"/Below Do")
    .stream(11, if stamped { form } else { "" }, MARKS)
    .object(
        12,
        "<</Type /Annot /Subtype /Link /Rect [0 0 9 9] /Contents (Link)>>",
    );
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn merge(pdf: &[u8], before: &[&[u8]], metadata: Option<&[u8]>) -> Result<Vec<u8>, CosError> {
    let pdf = SliceSource(pdf);
    let pdf = CosDoc::open(&pdf, no_repair())?;
    let files: Vec<_> = before.iter().map(|file| SliceSource(*file)).collect();
    let before: Vec<_> = files
        .iter()
        .map(|file| CosDoc::open(file, no_repair()).unwrap())
        .collect();
    let sources = TagSources {
        before: &before,
        after: &[],
        form_name: FORM,
        metadata,
    };
    let mut out = Vec::new();
    merge_tags(&pdf, &sources, &no_repair(), &mut out)?;
    Ok(out)
}

fn dict(doc: &CosDoc<'_>, value: Option<&Object>) -> Dict {
    doc.resolve(value.unwrap()).unwrap().dict().unwrap().clone()
}

fn catalog(doc: &CosDoc<'_>) -> Dict {
    dict(doc, Some(&Object::Ref(doc.root().unwrap())))
}

fn kids(dict: &Dict) -> &[Object] {
    dict.get(b"K").unwrap().as_array().unwrap()
}

/// The entry of the parent tree for the key `name` of an object.
fn parent(doc: &CosDoc<'_>, owner: &Dict, name: &[u8]) -> Object {
    let tree = dict(doc, catalog(doc).get(b"StructTreeRoot"));
    let nums = dict(doc, tree.get(b"ParentTree"));
    let nums = nums.get(b"Nums").unwrap().as_array().unwrap();
    let key = Object::Int(owner.get_int(name).unwrap());
    let mut pairs = nums.chunks(2);
    pairs.find(|pair| pair[0] == key).unwrap()[1].clone()
}

#[test]
fn the_tags_of_a_file_name_the_copies_of_its_page() {
    for stamped in [false, true] {
        let out = merge(
            &combined(stamped),
            &[&attached("/MarkInfo <</Marked true>>")],
            None,
        );
        let out = out.unwrap();
        let source = SliceSource(&out[..]);
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let pages = doc.pages().unwrap();
        assert_eq!(pages.len(), 2);

        let catalog = catalog(&doc);
        assert_eq!(
            catalog.get(b"Lang").unwrap().as_string().unwrap().bytes,
            b"en"
        );
        let mark_info = dict(&doc, catalog.get(b"MarkInfo"));
        assert_eq!(mark_info.get(b"Marked"), Some(&Object::Bool(true)));
        let root = dict(&doc, catalog.get(b"StructTreeRoot"));
        let document = dict(&doc, root.get(b"K"));
        let parts: Vec<Dict> = kids(&document)
            .iter()
            .map(|kid| dict(&doc, Some(kid)))
            .collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(
            parts[0].get(b"Lang").unwrap().as_string().unwrap().bytes,
            b"de"
        );
        assert!(parts[1].get(b"Lang").is_none());

        let [heading, link] = kids(&parts[0]) else {
            panic!("the first part has {} elements", kids(&parts[0]).len());
        };
        let copy = &pages[0];
        let content = kids(&dict(&doc, Some(heading)))[0].clone();
        let owner = if stamped {
            let content = content.as_dict().unwrap();
            assert_eq!(content.get_ref(b"Pg"), Some(copy.r));
            assert_eq!(content.get_int(b"MCID"), Some(0));
            let forms = dict(&doc, dict(&doc, copy.get(b"Resources")).get(b"XObject"));
            assert_eq!(content.get_ref(b"Stm"), forms.get_ref(FORM.as_bytes()));
            assert!(copy.dict.get(b"StructParents").is_none());
            dict(&doc, content.get(b"Stm"))
        } else {
            assert_eq!(content, Object::Int(0));
            copy.dict.clone()
        };
        let marks = parent(&doc, &owner, b"StructParents");
        assert_eq!(marks, Object::Array(vec![heading.clone()]));

        let annots = copy.dict.get(b"Annots").unwrap().as_array().unwrap();
        let object = dict(&doc, kids(&dict(&doc, Some(link))).first());
        assert_eq!(object.get(b"Obj"), annots.first());
        let annot = dict(&doc, annots.first());
        assert_eq!(parent(&doc, &annot, b"StructParent"), *link);

        let body = &kids(&parts[1])[0];
        let marks = parent(&doc, &pages[1].dict, b"StructParents");
        assert_eq!(marks, Object::Array(vec![body.clone()]));
    }
}

#[test]
fn a_pdf_with_an_unmarked_file_is_not_marked() {
    let out = merge(
        &combined(true),
        &[&attached("/MarkInfo <</Marked false>>")],
        None,
    )
    .unwrap();
    let source = SliceSource(&out[..]);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let mark_info = dict(&doc, catalog(&doc).get(b"MarkInfo"));
    assert_eq!(mark_info.get(b"Marked"), Some(&Object::Bool(false)));
}

#[test]
fn the_new_packet_is_the_metadata_of_the_file() {
    let packet = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
        xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
        xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\" pdfuaid:part=\"1\"/></rdf:RDF></x:xmpmeta>";
    let attached = attached("/MarkInfo <</Marked true>>");
    for (metadata, claim) in [(None, false), (Some(packet.as_bytes()), true)] {
        let out = merge(&combined(false), &[&attached], metadata).unwrap();
        let source = SliceSource(&out[..]);
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        assert_eq!(StandardClaims::of(&doc).unwrap().is_pdfua1(), claim);
    }
}

#[test]
fn a_pdf_without_the_pages_of_its_files_gives_an_error() {
    let attached = attached("");
    let error = merge(&combined(false), &[&attached[..]; 3], None).unwrap_err();
    assert!(matches!(error, CosError::Malformed { .. }), "{error}");
}

#[test]
fn the_other_objects_of_the_pdf_stay() {
    let base = combined(true);
    let out = merge(&base, &[&attached("")], None).unwrap();
    let source = SliceSource(&out[..]);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let page = &doc.pages().unwrap()[0];
    let stream = |r: ObjRef| match doc.get_object(r).unwrap() {
        Indirect::Stream(stream) => doc.decode_stream(&stream).unwrap(),
        Indirect::Object(object) => panic!("no stream: {object:?}"),
    };
    assert_eq!(
        stream(page.dict.get_ref(b"Contents").unwrap()),
        b"/Below Do"
    );
    let forms = dict(&doc, dict(&doc, page.get(b"Resources")).get(b"XObject"));
    assert_eq!(stream(forms.get_ref(FORM.as_bytes()).unwrap()), MARKS);
}
