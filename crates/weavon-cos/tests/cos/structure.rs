use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosError, CosLimits, Dict, Limit, Object, extract_pages, merge_documents,
};

use crate::common::{Pdf, contains, no_repair};
use crate::poppler;

fn tagged(lang: &str, role: &str, class: &str) -> Pdf {
    let mut pdf = Pdf::new();
    pdf.object(1, &format!("<</Type /Catalog /Pages 2 0 R /Lang ({lang}) /MarkInfo <</Marked true>> /StructTreeRoot 8 0 R>>"))
        .object(2, "<</Type /Pages /Count 2 /Kids [3 0 R 4 0 R] /MediaBox [0 0 200 200] /Resources <</Font <</F 7 0 R>>>>>>")
        .object(3, "<</Type /Page /Parent 2 0 R /StructParents 8 /Contents 5 0 R /Annots [12 0 R]>>")
        .object(4, "<</Type /Page /Parent 2 0 R /StructParents 3 /Contents 6 0 R>>")
        .stream(5, "", b"/P <</MCID 0>> BDC BT /F 12 Tf 20 100 Td (First) Tj ET EMC")
        .stream(6, "", b"/P <</MCID 1>> BDC BT /F 12 Tf 20 100 Td (Second) Tj ET EMC")
        .object(7, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>")
        .object(8, &format!("<</Type /StructTreeRoot /K 9 0 R /ParentTree 13 0 R /ParentTreeNextKey 10 /IDTree <</Names [(a) 10 0 R (b) 11 0 R]>> /RoleMap <</Para /{role}>> /ClassMap <</Style <</O /Layout /TextAlign /{class}>>>>>>"))
        .object(9, "<</Type /StructElem /S /Document /P 8 0 R /K [10 0 R 11 0 R]>>")
        .object(10, "<</Type /StructElem /P 9 0 R /S /Link /Pg 3 0 R /ID (a) /K [0 <</Type /OBJR /Obj 12 0 R>>]>>")
        .object(11, "<</Type /StructElem /P 9 0 R /S /Para /C [/Style 1] /ID (b) /K <</Type /MCR /Pg 4 0 R /MCID 1>>>>")
        .object(12, "<</Type /Annot /Subtype /Link /P 3 0 R /Rect [20 100 60 112] /StructParent 9 /Contents (First link)>>")
        .object(13, "<</Kids [14 0 R]>>")
        .object(14, "<</Limits [3 9] /Nums [3 [null 11 0 R] 8 [10 0 R] 9 10 0 R]>>");
    pdf
}

fn dict(doc: &CosDoc<'_>, value: &Object) -> Dict {
    doc.resolve(value).unwrap().dict().unwrap().clone()
}

fn children(node: &Dict) -> &[Object] {
    match node.get(b"K").unwrap() {
        Object::Array(kids) => kids,
        child => std::slice::from_ref(child),
    }
}

fn check_tags(bytes: &[u8], order: &[&str]) {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let pages = doc.pages().unwrap();
    let catalog = dict(&doc, &Object::Ref(doc.root().unwrap()));
    assert!(
        catalog.get(b"StructTreeRoot").is_some(),
        "missing structure tree"
    );
    let root_ref = catalog.get(b"StructTreeRoot").unwrap();
    let root = dict(&doc, root_ref);
    assert_eq!(
        dict(&doc, catalog.get(b"MarkInfo").unwrap()).get(b"Marked"),
        Some(&Object::Bool(true))
    );
    assert_eq!(
        catalog.get(b"Lang").unwrap().as_string().unwrap().bytes,
        b"en"
    );
    let roles = dict(&doc, root.get(b"RoleMap").unwrap());
    let classes = dict(&doc, root.get(b"ClassMap").unwrap());
    let parents = dict(&doc, root.get(b"ParentTree").unwrap());
    let nums = parents.get(b"Nums").unwrap().as_array().unwrap();
    let parent = |key| {
        &nums
            .chunks_exact(2)
            .find(|pair| pair[0] == Object::Int(key))
            .unwrap()[1]
    };
    let ids = dict(&doc, root.get(b"IDTree").unwrap());
    let names = ids.get(b"Names").unwrap().as_array().unwrap();
    assert_eq!(names.len(), 2 * order.len());
    assert!(
        names
            .chunks_exact(2)
            .map(|pair| &pair[0].as_string().unwrap().bytes)
            .is_sorted()
    );
    assert_eq!(
        nums.len(),
        2 * (order.len() + order.iter().filter(|&&s| s == "First").count())
    );
    assert_eq!(
        root.get_int(b"ParentTreeNextKey"),
        Some((nums.len() / 2) as i64)
    );
    let mut reading = Vec::new();
    for (index, section) in children(&root).iter().enumerate() {
        let node = dict(&doc, section);
        assert_eq!(node.get(b"P"), Some(root_ref));
        if index == 1 {
            assert_eq!(node.get(b"Lang").unwrap().as_string().unwrap().bytes, b"fr");
        }
        for elem in children(&node) {
            let tag = dict(&doc, elem);
            assert_eq!(tag.get(b"P"), Some(section));
            assert!(
                names
                    .chunks_exact(2)
                    .any(|pair| Some(&pair[0]) == tag.get(b"ID") && &pair[1] == elem)
            );
            let (page, mcid, text) = if tag.has_name(b"S", b"Link") {
                let objr = dict(&doc, &children(&tag)[1]);
                let annot = dict(&doc, objr.get(b"Obj").unwrap());
                assert_eq!(parent(annot.get_int(b"StructParent").unwrap()), elem);
                assert_eq!(annot.get(b"P"), tag.get(b"Pg"));
                let r = tag.get_ref(b"Pg").unwrap();
                let page = pages.iter().find(|p| p.r == r).unwrap();
                assert_eq!(
                    page.get(b"Annots").unwrap().as_array().unwrap().first(),
                    objr.get(b"Obj")
                );
                (r, 0, "First")
            } else {
                let role = tag.get_name(b"S").unwrap();
                assert!(roles.has_name(role.as_bytes(), [b"P".as_slice(), b"H1"][index]));
                let class = tag.get(b"C").unwrap().as_array().unwrap()[0]
                    .as_name()
                    .unwrap();
                assert!(
                    dict(&doc, classes.get(class.as_bytes()).unwrap())
                        .has_name(b"TextAlign", [b"Start".as_slice(), b"End"][index])
                );
                let mcr = dict(&doc, &children(&tag)[0]);
                (mcr.get_ref(b"Pg").unwrap(), 1, "Second")
            };
            let at = pages.iter().position(|p| p.r == page).unwrap();
            assert_eq!(order[at], text);
            let key = pages[at].dict.get_int(b"StructParents").unwrap();
            let owners = parent(key).as_array().unwrap();
            assert_eq!(&owners[mcid], elem);
            if mcid == 1 {
                assert_eq!(owners[0], Object::Null);
            }
            reading.push(text);
        }
    }
    let expected = if order.len() == 1 {
        order.to_vec()
    } else {
        ["First", "Second"].repeat(order.len() / 2)
    };
    assert_eq!(reading, expected);
    if let Some(info) = poppler::run("pdfinfo", &["-"], bytes) {
        assert!(info.lines().any(|line| {
            line.strip_prefix("Tagged:")
                .is_some_and(|v| v.trim() == "yes")
        }));
    }
    if let Some(text) = poppler::pdftotext(bytes) {
        assert_eq!(text.split_whitespace().collect::<Vec<_>>(), order);
    }
}

#[test]
fn extraction_keeps_logical_order_and_only_selected_content() {
    let mut pdf = tagged("en", "P", "Start");
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    for (range, order) in [
        ("2", &["Second"][..]),
        ("1", &["First"]),
        ("2,1", &["Second", "First"]),
    ] {
        let mut out = Vec::new();
        extract_pages(&doc, &range.parse().unwrap(), &mut out).unwrap();
        check_tags(&out, order);
        if range == "2" {
            assert!(!contains(&out, b"First"));
            assert!(!contains(&out, b"OBJR"));
        }
    }
}

#[test]
fn merge_separates_parent_keys_roles_classes_languages_and_ids() {
    let mut a = tagged("en", "P", "Start");
    let mut b = tagged("fr", "H1", "End");
    a.xref_table("/Root 1 0 R");
    b.xref_table("/Root 1 0 R");
    let a = SliceSource(a.bytes);
    let b = SliceSource(b.bytes);
    let docs = [
        &CosDoc::open(&a, no_repair()).unwrap(),
        &CosDoc::open(&b, no_repair()).unwrap(),
    ];
    let mut out = Vec::new();
    merge_documents(&docs, &no_repair(), &mut out).unwrap();
    check_tags(&out, &["First", "Second", "First", "Second"]);
}

fn invalid(kids: &str, limits: CosLimits) -> CosError {
    let mut pdf = tagged("en", "P", "Start");
    pdf.object(
        9,
        &format!("<</Type /StructElem /S /Document /P 8 0 R /K {kids}>>"),
    );
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let mut out = Vec::new();
    let error = merge_documents(&[&doc], &limits, &mut out).unwrap_err();
    assert!(out.is_empty());
    error
}

#[test]
fn invalid_structure_stops_before_output() {
    assert!(matches!(
        invalid("[9 0 R]", no_repair()),
        CosError::Cycle(_)
    ));
    assert!(matches!(
        invalid("<</Type /MCR /MCID 0 /Pg 99 0 R>>", no_repair()),
        CosError::Malformed { .. }
    ));
    assert!(matches!(
        invalid("0", no_repair()),
        CosError::Malformed { .. }
    ));
    assert!(matches!(
        invalid("<</Type /MCR /MCID 2147483647 /Pg 3 0 R>>", no_repair()),
        CosError::Limit(Limit::Entries)
    ));
    let shallow = CosLimits {
        max_depth: 2,
        ..no_repair()
    };
    assert!(matches!(
        invalid("[10 0 R]", shallow),
        CosError::Limit(Limit::Depth)
    ));
}
