use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, Dict, EmbeddedFont, FillOptions, FillValue, ObjRef, Object, fill_form};

use crate::common::{Pdf, contains, no_repair};
use crate::redact::page_content;
use crate::redact_tags::{text_of, untagged_paint};

const CLAIM: &str = "<x:xmpmeta xmlns:x='adobe:ns:meta/'>\
    <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\
    <rdf:Description rdf:about='' xmlns:pdfuaid='http://www.aiim.org/pdfua/ns/id/'>\
    <pdfuaid:part>1</pdfuaid:part></rdf:Description></rdf:RDF></x:xmpmeta>";

/// One tagged page with a text field, a check box with no appearance, a
/// hidden text field, and a text field that is in no structure element. The
/// parent tree has two levels.
fn tagged_form(metadata: &str) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /StructTreeRoot 30 0 R /MarkInfo <</Marked true>> \
         /Metadata 40 0 R /AcroForm <</Fields [10 0 R 11 0 R 12 0 R 13 0 R] \
         /DA (/Helv 12 Tf 0 g) /DR <</Font <</Helv 9 0 R>>>>>>>>",
    )
    .object(
        2,
        "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
    )
    .object(
        3,
        "<</Type /Page /Parent 2 0 R /Contents 4 0 R /StructParents 0 \
         /Resources <</Font <</F1 9 0 R>>>> /Annots [10 0 R 11 0 R 12 0 R 13 0 R]>>",
    )
    .stream(
        4,
        "",
        b"/P <</MCID 0>> BDC BT /F1 12 Tf 72 750 Td (Form page) Tj ET EMC",
    )
    .object(
        9,
        "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
    )
    .object(
        10,
        "<</Type /Annot /Subtype /Widget /FT /Tx /T (name) /TU (Full name) \
         /Rect [72 700 272 720] /F 4 /StructParent 1>>",
    )
    .object(
        11,
        "<</Type /Annot /Subtype /Widget /FT /Btn /T (agree) /V /Off /AS /Off \
         /Rect [72 660 92 680] /F 4 /StructParent 2>>",
    )
    .object(
        12,
        "<</Type /Annot /Subtype /Widget /FT /Tx /T (secret) /Rect [72 620 272 640] /F 2 \
         /StructParent 3>>",
    )
    .object(
        13,
        "<</Type /Annot /Subtype /Widget /FT /Tx /T (note) /Rect [72 580 272 600] /F 4>>",
    )
    .object(
        30,
        "<</Type /StructTreeRoot /K [31 0 R] /ParentTree 32 0 R /ParentTreeNextKey 4>>",
    )
    .object(
        31,
        "<</Type /StructElem /S /Document /P 30 0 R /K [33 0 R 34 0 R 35 0 R 36 0 R]>>",
    )
    .object(32, "<</Kids [37 0 R 38 0 R]>>")
    .object(33, "<</Type /StructElem /S /P /P 31 0 R /Pg 3 0 R /K 0>>")
    .object(37, "<</Limits [0 1] /Nums [0 [33 0 R] 1 34 0 R]>>")
    .object(38, "<</Limits [2 3] /Nums [2 35 0 R 3 36 0 R]>>")
    .stream(40, "/Type /Metadata /Subtype /XML", metadata.as_bytes());
    for (num, widget) in [(34, 10), (35, 11), (36, 12)] {
        pdf.object(
            num,
            &format!(
                "<</Type /StructElem /S /Form /P 31 0 R \
                 /K <</Type /OBJR /Pg 3 0 R /Obj {widget} 0 R>>>>"
            ),
        );
    }
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn latin() -> EmbeddedFont {
    let mut font = EmbeddedFont::new("Latin Sans", b"a TrueType program".to_vec());
    for (glyph, c) in (1..).zip(' '..='~') {
        font.glyphs.insert(c, (glyph, 500.0));
    }
    font.ascent = 900.0;
    font.descent = -200.0;
    font
}

fn fill(base: &[u8], options: &FillOptions) -> Vec<u8> {
    let source = SliceSource(base);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let values = [
        ("name", FillValue::Text("Ada Lovelace".into())),
        ("agree", FillValue::Checked(true)),
        ("note", FillValue::Text("A note".into())),
    ];
    let mut out = Vec::new();
    fill_form(&doc, &values, options, &mut out).unwrap();
    out
}

fn dict(doc: &CosDoc<'_>, value: &Object) -> Dict {
    doc.resolve(value).unwrap().dict().unwrap().clone()
}

fn array(doc: &CosDoc<'_>, value: &Object) -> Vec<Object> {
    let found = doc.resolve(value).unwrap();
    found.as_object().unwrap().as_array().unwrap().to_vec()
}

/// The font dictionaries of the normal appearance of `widget`.
fn appearance_fonts(bytes: &[u8], widget: u32) -> Vec<Dict> {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let widget = dict(&doc, &Object::Ref(ObjRef::new(widget, 0)));
    let mut normal = dict(&doc, widget.get(b"AP").unwrap());
    normal = dict(&doc, normal.get(b"N").unwrap());
    if let Some(state) = widget.get_name(b"AS") {
        normal = dict(&doc, normal.get(state.as_bytes()).unwrap());
    }
    let resources = dict(&doc, normal.get(b"Resources").unwrap());
    match resources.get(b"Font") {
        Some(fonts) => dict(&doc, fonts)
            .iter()
            .map(|(_, font)| dict(&doc, font))
            .collect(),
        None => Vec::new(),
    }
}

fn names(fonts: &[Dict]) -> Vec<String> {
    fonts
        .iter()
        .map(|font| String::from_utf8_lossy(font.get_name(b"BaseFont").unwrap().as_bytes()).into())
        .collect()
}

#[test]
fn a_value_in_a_file_that_claims_pdfua_shows_in_the_font_of_the_fill() {
    let options = FillOptions::default().with_font(latin());
    let shown = names(&appearance_fonts(&fill(&tagged_form(CLAIM), &options), 10));
    assert!(
        matches!(shown.as_slice(), [name] if name.ends_with("+LatinSans")),
        "{shown:?}"
    );
    let shown = names(&appearance_fonts(&fill(&tagged_form(""), &options), 10));
    assert_eq!(shown, ["Helvetica"], "a file with no claim keeps its font");
    let shown = names(&appearance_fonts(
        &fill(&tagged_form(CLAIM), &FillOptions::default()),
        10,
    ));
    assert_eq!(shown, ["Helvetica"], "the caller gives no font");
}

#[test]
fn a_check_mark_needs_no_font() {
    let out = fill(&tagged_form(CLAIM), &FillOptions::default());
    assert_eq!(names(&appearance_fonts(&out, 11)), [""; 0]);
    assert!(!contains(&out, b"ZapfDingbats"));
}

/// The kids of the document element with their marked-content IDs.
struct Tags {
    elements: Vec<(ObjRef, Dict)>,
    on_page: Vec<Object>,
    parent_keys: Vec<i64>,
}

fn tags(doc: &CosDoc<'_>) -> Tags {
    let catalog = dict(doc, &Object::Ref(doc.root().unwrap()));
    let tree = dict(doc, catalog.get(b"StructTreeRoot").unwrap());
    let top = dict(doc, &array(doc, tree.get(b"K").unwrap())[0]);
    let elements = array(doc, top.get(b"K").unwrap())
        .iter()
        .map(|kid| (kid.as_reference().unwrap(), dict(doc, kid)))
        .collect();
    let parents = dict(doc, tree.get(b"ParentTree").unwrap());
    let nums = array(doc, parents.get(b"Nums").unwrap());
    let page = doc.pages().unwrap().remove(0);
    let key = page.dict.get_int(b"StructParents").unwrap();
    let (parent_keys, values): (Vec<i64>, Vec<&Object>) = nums
        .chunks(2)
        .map(|pair| (pair[0].as_int().unwrap(), &pair[1]))
        .unzip();
    let at = parent_keys.iter().position(|&found| found == key).unwrap();
    Tags {
        elements,
        on_page: array(doc, values[at]),
        parent_keys,
    }
}

#[test]
fn a_flatten_keeps_each_value_in_a_form_element() {
    let options = FillOptions::flatten().with_font(latin());
    let out = fill(&tagged_form(CLAIM), &options);
    let source = SliceSource(out.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let content = page_content(&doc);
    assert_eq!(untagged_paint(&content), [""; 0]);

    let Tags {
        elements,
        on_page,
        parent_keys,
    } = tags(&doc);
    let shape: Vec<_> = elements
        .iter()
        .map(|(_, element)| String::from_utf8_lossy(element.get_name(b"S").unwrap().as_bytes()))
        .collect();
    assert_eq!(
        shape,
        ["P", "Form", "Form", "Form"],
        "the hidden field leaves and the untagged field comes last"
    );
    assert_eq!(parent_keys, [0], "no key of a removed widget stays");
    assert!(!contains(&out, b"/OBJR") && !contains(&out, b"/Widget"));

    let page = doc.pages().unwrap()[0].r;
    let mut roles = Vec::new();
    for (r, element) in &elements[1..] {
        let kids = array(&doc, element.get(b"K").unwrap());
        let kid = dict(&doc, &kids[0]);
        assert_eq!(kids.len(), 1);
        assert_eq!(kid.get_ref(b"Pg"), Some(page));
        let mcid = kid.get_int(b"MCID").unwrap();
        assert_eq!(on_page[mcid as usize], Object::Ref(*r));
        assert!(contains(
            &content,
            format!("/Form <</MCID {mcid}>> BDC").as_bytes()
        ));
        let print = dict(&doc, element.get(b"A").unwrap());
        assert!(print.has_name(b"O", b"PrintField"));
        roles.push((
            String::from_utf8_lossy(print.get_name(b"Role").unwrap().as_bytes()).into_owned(),
            print.has_name(b"checked", b"on"),
            text_of(&print, b"Desc"),
        ));
    }
    assert_eq!(
        roles,
        [
            ("tv".to_owned(), false, Some("Full name".to_owned())),
            ("cb".to_owned(), true, Some("agree".to_owned())),
            ("tv".to_owned(), false, Some("note".to_owned())),
        ]
    );
}
