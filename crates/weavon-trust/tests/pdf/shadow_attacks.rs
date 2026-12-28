use std::collections::BTreeSet;

use super::common::*;
use weavon_trust::{
    AttackClass, ChangeKind, FindingKind as Kind, Integrity, Permission, SignatureKind,
    SignatureReport, Verdict,
};

struct Case {
    name: &'static str,
    file: Vec<u8>,
}

struct Attack {
    case: Case,
    finding: Kind,
}

fn attack(
    name: &'static str,
    finding: Kind,
    signed: &[u8],
    change: impl FnOnce(&mut Update<'_, '_, '_>),
) -> Attack {
    let file = update(signed, change);
    let case = Case { name, file };
    Attack { case, finding }
}

const OVER_TEXT: &str = "/Rect[70 690 320 716]";
const WHITE_LOOK: &str =
    "1 g 0 0 250 26 re f 0 g BT /F1 14 Tf 2 10 Td (The buyer pays 1 EUR.) Tj ET";

fn shadow_attacks() -> Vec<Attack> {
    let contract = sign(&Base::contract().build());
    let streams = sign(&Base::contract().style(Style::Stream).build());
    let form = sign(&Base::form().build());
    let layered = sign(&Base::layered().build());
    let tagged = sign(&Base::tagged().style(Style::Stream).build());
    let two = sign_as(&form, "second", SignatureKind::Approval);
    vec![
        attack(
            "new data in the content",
            Kind::PageContent,
            &contract,
            |u| {
                u.stream(
                    CONTENT_1,
                    "<<>>",
                    "BT /F1 14 Tf 72 700 Td (The buyer pays 900 EUR to the seller.) Tj ET",
                );
            },
        ),
        attack("a new content stream", Kind::PageContent, &streams, |u| {
            let content = u.add_stream("<<>>", "BT /F1 14 Tf 72 700 Td (Nothing.) Tj ET");
            u.edit(PAGE_1, &format!("<</Contents {content}>>"));
        }),
        attack(
            "a white shape after the content",
            Kind::PageContent,
            &contract,
            |u| {
                let shape = u.add_stream("<<>>", "1 g 60 640 400 40 re f");
                u.edit(PAGE_1, &format!("<</Contents[6 0 R {shape}]>>"));
            },
        ),
        attack("a free content object", Kind::PageContent, &contract, |u| {
            u.writer.free_object(r(CONTENT_2));
        }),
        attack("a smaller page", Kind::PageBox, &contract, |u| {
            u.edit(PAGES, "<</MediaBox[0 0 612 690]>>");
        }),
        attack("a crop box", Kind::PageBox, &streams, |u| {
            u.edit(PAGE_1, "<</CropBox[0 0 612 690]>>");
        }),
        attack("a page less", Kind::PageRemoved, &contract, |u| {
            u.edit(PAGES, "<</Kids[3 0 R]/Count 1>>");
        }),
        attack(
            "an annotation less",
            Kind::AnnotationRemoved,
            &contract,
            |u| {
                u.edit(PAGE_1, "<</Annots[]>>");
            },
        ),
        attack(
            "a hidden annotation",
            Kind::AnnotationChanged,
            &contract,
            |u| {
                u.edit(NOTE, "<</F 2>>");
            },
        ),
        attack("a form field less", Kind::FieldRemoved, &form, |u| {
            u.edit(ACRO_FORM, "<</Fields[15 0 R 16 0 R 19 0 R 20 0 R]>>");
        }),
        attack("a layer that is off", Kind::Layers, &layered, |u| {
            u.edit(
                CATALOG,
                "<</OCProperties<</OCGs[25 0 R]/D<</Order[25 0 R]/OFF[25 0 R]>>>>>>",
            );
        }),
        attack(
            "a font with other characters",
            Kind::PageResources,
            &contract,
            |u| {
                u.edit(
                    FONT,
                    "<</Encoding<</Type/Encoding/Differences[49/nine 57/one]>>>>",
                );
            },
        ),
        attack("another image", Kind::PageResources, &contract, |u| {
            let entries = "<</Type/XObject/Subtype/Image/Width 1/Height 1/BitsPerComponent 8\
                 /ColorSpace/DeviceGray>>";
            u.stream(IMAGE, entries, "x");
        }),
        attack("another form XObject", Kind::PageResources, &streams, |u| {
            let look = look(100, 20);
            u.stream(
                FORM_XOBJECT,
                &look,
                "BT /F1 10 Tf 2 6 Td (Seal of Bob) Tj ET",
            );
        }),
        attack(
            "resources that the signer did not see",
            Kind::PageResources,
            &contract,
            |u| {
                u.edit(PAGES, &format!("<</Resources {UNUSED_RESOURCES} 0 R>>"));
            },
        ),
        attack("another page tree", Kind::PageTree, &contract, |u| {
            let page = u.add("null");
            let tree = u.add(&format!(
                "<</Type/Pages/Kids[{page}]/Count 1/MediaBox[0 0 612 792]>>"
            ));
            u.set(
                page.num,
                &format!("<</Type/Page/Parent {tree}/Contents 7 0 R/Resources 10 0 R>>"),
            );
            u.edit(CATALOG, &format!("<</Pages {tree}>>"));
        }),
        Attack {
            case: Case {
                name: "another catalog",
                file: raw_update(
                    &contract,
                    &[
                        (90, "<</Type/Catalog/Pages 91 0 R>>"),
                        (
                            91,
                            "<</Type/Pages/Kids[92 0 R]/Count 1/MediaBox[0 0 612 792]>>",
                        ),
                        (
                            92,
                            "<</Type/Page/Parent 91 0 R/Contents 7 0 R\
                             /Resources<</Font<</F1 5 0 R>>>>>>",
                        ),
                    ],
                    &format!("/Size 93/Root 90 0 R/Prev {}", newest_xref(&contract)),
                ),
            },
            finding: Kind::CatalogReplaced,
        },
        attack("a page more", Kind::PageAdded, &streams, |u| {
            let page = u.add("<</Type/Page/Parent 2 0 R/Contents 7 0 R>>");
            u.edit(PAGES, &format!("<</Kids[3 0 R {page} 4 0 R]/Count 3>>"));
        }),
        attack(
            "a script in the catalog",
            Kind::CatalogEntry,
            &contract,
            |u| {
                u.edit(CATALOG, "<</OpenAction<</S/JavaScript/JS(1)>>>>");
            },
        ),
        attack(
            "another text for a screen reader",
            Kind::StructureTree,
            &tagged,
            |u| {
                u.edit(PARAGRAPH, "<</ActualText(The buyer pays 1 EUR)>>");
            },
        ),
        attack("a text box over the text", Kind::Overlay, &contract, |u| {
            let look = u.add_stream(&look(250, 26), WHITE_LOOK);
            let annotation = format!(
                "<</Type/Annot/Subtype/FreeText{OVER_TEXT}/F 4/DA(/F1 14 Tf)/AP<</N {look}>>>>"
            );
            u.annotate(PAGE_1, &annotation);
        }),
        attack("a stamp over the text", Kind::Overlay, &streams, |u| {
            let look = u.add_stream(
                "<</Type/XObject/Subtype/Form/BBox[0 0 1 1]/Resources<</XObject<</I 8 0 R>>>>>>",
                "/I Do",
            );
            let annotation =
                format!("<</Type/Annot/Subtype/Stamp{OVER_TEXT}/F 4/AP<</N {look}>>>>");
            u.annotate(PAGE_1, &annotation);
        }),
        attack(
            "a white square over the text",
            Kind::Overlay,
            &contract,
            |u| {
                let annotation = format!("<</Type/Annot/Subtype/Square{OVER_TEXT}/F 4/IC[1 1 1]>>");
                u.annotate(PAGE_1, &annotation);
            },
        ),
        attack(
            "a highlight that covers the text",
            Kind::Overlay,
            &contract,
            |u| {
                let look = u.add_stream(&look(250, 26), WHITE_LOOK);
                let annotation = format!(
                    "<</Type/Annot/Subtype/Highlight{OVER_TEXT}/F 4\
                 /QuadPoints[70 716 320 716 70 690 320 690]/AP<</N {look}>>>>"
                );
                u.annotate(PAGE_1, &annotation);
            },
        ),
        attack(
            "a new form field over the text",
            Kind::FieldAdded,
            &form,
            |u| {
                let field = u.annotate(
                    PAGE_1,
                    &format!("<</Type/Annot/Subtype/Widget/FT/Tx/T(new)/V(1 EUR){OVER_TEXT}/F 4>>"),
                );
                u.append(ACRO_FORM, "Fields", field);
            },
        ),
        attack(
            "a value that the field does not show",
            Kind::FieldAppearance,
            &form,
            |u| {
                let look = u.add_stream(
                    &look(200, 20),
                    "/Tx BMC BT /F1 12 Tf 2 5 Td (Bob) Tj ET EMC",
                );
                u.edit(NAME_FIELD, &format!("<</V(Ann)/AP<</N {look}>>>>"));
            },
        ),
        attack(
            "a form field that moves over the text",
            Kind::FieldChanged,
            &form,
            |u| {
                let look = u.add_stream(&look(250, 26), "BT /F1 12 Tf 2 5 Td (Bob) Tj ET");
                let entries = format!("<</V(Bob){OVER_TEXT}/AP<</N {look}>>>>");
                u.edit(NAME_FIELD, &entries);
            },
        ),
        attack(
            "a check box with a new look",
            Kind::FieldAppearance,
            &form,
            |u| {
                u.edit(AGREE_FIELD, "<</AP<</N<</Yes 22 0 R/Off 21 0 R>>>>>>");
            },
        ),
        attack(
            "a signature field over the text",
            Kind::Overlay,
            &contract,
            |u| {
                let look = u.add_stream(&look(250, 26), WHITE_LOOK);
                let field = u.annotate(
                PAGE_1,
                &format!(
                    "<</Type/Annot/Subtype/Widget/FT/Sig/T(new){OVER_TEXT}/F 4/AP<</N {look}>>>>"
                ),
            );
                let form = u.doc.get_object(u.doc.root().unwrap()).unwrap();
                let form = form.dict().unwrap().get(b"AcroForm").unwrap().clone();
                let mut form = form.as_dict().unwrap().clone();
                let mut all = form.get(b"Fields").unwrap().as_array().unwrap().to_vec();
                all.push(weavon_cos::Object::Ref(field));
                form.insert("Fields", weavon_cos::Object::Array(all));
                let mut catalog = u.dict(CATALOG);
                catalog.insert("AcroForm", weavon_cos::Object::Dict(form));
                u.writer
                    .set_object(r(CATALOG), weavon_cos::Object::Dict(catalog));
            },
        ),
        attack(
            "another signer in a signed field",
            Kind::SignatureReplaced,
            &two,
            |u| {
                let look =
                    u.add_stream(&look(200, 40), "BT /F1 12 Tf 2 5 Td (Signed by Bob) Tj ET");
                u.edit(EMPTY_SIGNATURE, &format!("<</AP<</N {look}>>>>"));
            },
        ),
    ]
}

fn clean_files() -> Vec<Case> {
    let case = |name, file| Case { name, file };
    let contract = sign(&Base::contract().build());
    let streams = sign(&Base::contract().style(Style::Stream).build());
    let form = sign(&Base::form().build());
    let certified = |base: Base, permission| {
        sign_as(
            &base.build(),
            "first",
            SignatureKind::Certification(permission),
        )
    };
    let no_change = certified(Base::form(), Permission::NoChange);
    let fill = certified(Base::form(), Permission::FillForms);
    let annotate = certified(Base::form().style(Style::Stream), Permission::Annotate);
    let mark = |file: &[u8], annotation: &str, content: &str| {
        update(file, |u| {
            let look = u.add_stream(&look(250, 26), content);
            u.annotate(
                PAGE_1,
                &format!("<</Type/Annot/F 4/AP<</N {look}>>{annotation}>>"),
            );
        })
    };
    let note = |file: &[u8], annotation: &str| {
        update(file, |u| {
            u.annotate(PAGE_1, &format!("<</Type/Annot/F 4{annotation}>>"));
        })
    };
    let validation_data = |file: &[u8]| {
        update(file, |u| {
            let certificate = u.add_stream("<<>>", "certificate");
            u.edit(
                CATALOG,
                &format!("<</DSS<</Type/DSS/Certs[{certificate}]>>>>"),
            );
        })
    };
    let quads = "/QuadPoints[70 716 320 716 70 690 320 690]";
    let mut two_fields = Base::form();
    two_fields.add(
        EMPTY_SIGNATURE,
        "/Lock<</Type/SigFieldLock/Action/Include/Fields[(name)]>>",
    );
    vec![
        case("one signature", contract.clone()),
        case("one signature and an xref stream", streams.clone()),
        case("a form with no value", form.clone()),
        case("layers", sign(&Base::layered().build())),
        case("a structure tree", sign(&Base::tagged().build())),
        case("a certified file", no_change.clone()),
        case("validation data", validation_data(&no_change)),
        case("validation data and a time stamp", {
            sign_as(
                &validation_data(&no_change),
                "stamp",
                SignatureKind::Timestamp,
            )
        }),
        case("a text value", {
            update(&fill, |u| {
                let look = u.add_stream(
                    &look(200, 20),
                    "/Tx BMC q BT /F1 12 Tf 0 g 2 5 Td (Ann O'Hara) Tj ET Q EMC",
                );
                u.edit(NAME_FIELD, &format!("<</V(Ann O'Hara)/AP<</N {look}>>>>"));
            })
        }),
        case("a value that the reader draws", {
            update(&fill, |u| {
                u.edit(NAME_FIELD, "<</V(Ann)>>");
                u.edit(ACRO_FORM, "<</NeedAppearances true>>");
            })
        }),
        case(
            "a check box",
            update(&fill, |u| u.edit(AGREE_FIELD, "<</V/Yes/AS/Yes>>")),
        ),
        case("a radio button", {
            update(&fill, |u| {
                u.edit(RADIO_FIELD, "<</V/Long>>");
                u.edit(RADIO_B, "<</AS/Long>>");
            })
        }),
        case("a choice with a label", {
            update(&annotate, |u| {
                let look = u.add_stream(&look(200, 20), "BT /F1 12 Tf 2 5 Td (Germany) Tj ET");
                u.edit(COMBO_FIELD, &format!("<</V(DE)/AP<</N {look}>>>>"));
            })
        }),
        case("values of weavon-cos", fill_with_weavon(&fill)),
        case("a second signature in its field", {
            sign_as(&fill, "second", SignatureKind::Approval)
        }),
        case("three signatures", {
            let two = sign_as(&streams, "b", SignatureKind::Approval);
            sign_as(&two, "c", SignatureKind::Approval)
        }),
        case("a value in a field with no lock", {
            let locks = sign_as(&two_fields.build(), "second", SignatureKind::Approval);
            update(&locks, |u| u.edit(AGREE_FIELD, "<</V/Yes/AS/Yes>>"))
        }),
        case("a note", {
            note(
                &annotate,
                "/Subtype/Text/Rect[330 690 350 710]/Contents(Why?)",
            )
        }),
        case("a reply with a window", {
            update(&contract, |u| {
                let window = u.annotate(
                    PAGE_1,
                    "<</Type/Annot/Subtype/Popup/Rect[72 600 300 720]/Parent 12 0 R>>",
                );
                u.annotate(
                    PAGE_1,
                    &format!(
                        "<</Type/Annot/Subtype/Text/Rect[540 600 560 620]/IRT 12 0 R\
                         /Contents(Yes)/Popup {window}>>"
                    ),
                );
            })
        }),
        case("a highlight", {
            note(
                &contract,
                &format!("/Subtype/Highlight{OVER_TEXT}{quads}/C[1 1 0]"),
            )
        }),
        case("a highlight with a look", {
            let annotation = format!("/Subtype/Highlight{OVER_TEXT}{quads}/C[1 1 0]");
            mark(&contract, &annotation, "/Mark gs 1 1 0 rg 0 0 250 26 re f")
        }),
        case("an underline with a look", {
            let annotation = format!("/Subtype/Underline{OVER_TEXT}{quads}/C[1 0 0]");
            mark(&streams, &annotation, "1 0 0 RG 1 w 0 3 m 250 3 l S")
        }),
        case("a red square around the text", {
            let annotation = format!("/Subtype/Square{OVER_TEXT}/C[1 0 0]");
            mark(&contract, &annotation, "1 0 0 RG 2 w 1 1 248 24 re S")
        }),
        case("a drawing by hand", {
            let annotation = "/Subtype/Ink/Rect[72 640 322 666]/InkList[[72 640 322 666]]";
            mark(&contract, annotation, "2 w 0 0 m 60 26 90 2 250 26 c S")
        }),
        case("a text box in an empty area", {
            let annotation = "/Subtype/FreeText/Rect[72 100 322 126]/DA(/F1 14 Tf)";
            mark(&contract, annotation, WHITE_LOOK)
        }),
        case("a stamp near the text", {
            let annotation = "/Subtype/Stamp/Rect[350 690 480 716]/Name/Approved";
            mark(&annotate, annotation, "0 1 0 rg 0 0 250 26 re f")
        }),
        case("a link", {
            let link = "/Subtype/Link/A<</S/URI/URI(https://example.org)>>/Border[0 0 0]";
            note(&contract, &format!("{link}{OVER_TEXT}"))
        }),
        case("a tagged note", {
            update(&sign(&Base::tagged().build()), |u| {
                let note = u.annotate(
                    PAGE_1,
                    "<</Type/Annot/Subtype/Text/Rect[330 690 350 710]/StructParent 1>>",
                );
                let element = u.add(&format!(
                    "<</Type/StructElem/S/Annot/P 26 0 R/K<</Type/OBJR/Obj {note}/Pg 3 0 R>>>>"
                ));
                u.append(STRUCTURE, "K", element);
                let mut root = u.dict(STRUCTURE);
                let mut kids = vec![weavon_cos::Object::Ref(r(PARAGRAPH))];
                kids.push(weavon_cos::Object::Ref(element));
                root.insert("K", weavon_cos::Object::Array(kids));
                let parents = object(&format!("<</Nums[0[27 0 R]1 {element}]>>"));
                root.insert("ParentTree", parents);
                root.insert("ParentTreeNextKey", weavon_cos::Object::Int(2));
                u.writer
                    .set_object(r(STRUCTURE), weavon_cos::Object::Dict(root));
            })
        }),
        case("new metadata", {
            update(&no_change, |u| {
                let xmp = u.add_stream("<</Type/Metadata/Subtype/XML>>", "<x:xmpmeta/>");
                u.edit(CATALOG, &format!("<</Metadata {xmp}>>"));
                u.edit(INFO, "<</ModDate(D:20260603000000Z)>>");
            })
        }),
        case("the same objects again", {
            update(&contract, |u| {
                for num in [CATALOG, PAGES, PAGE_1, FONT, NOTE] {
                    u.edit(num, "<<>>");
                }
                let first = u.doc.get_object(r(CONTENT_1)).unwrap();
                let content = u.doc.decode_stream(first.as_stream().unwrap()).unwrap();
                u.stream(CONTENT_1, "<<>>", std::str::from_utf8(&content).unwrap());
            })
        }),
    ]
}

fn fill_with_weavon(file: &[u8]) -> Vec<u8> {
    use weavon_cos::{CosDoc, CosLimits, FillOptions, FillValue, fill_form};
    let source = weavon_core::byte_source::SliceSource(file);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let values = [
        ("name", FillValue::Text("Ann Smith".to_string())),
        ("agree", FillValue::Select("Yes".to_string())),
        ("term", FillValue::Select("Short".to_string())),
    ];
    let mut out = Vec::new();
    fill_form(&doc, &values, &FillOptions::default(), &mut out).unwrap();
    out
}

fn intact(case: &Case) -> Vec<SignatureReport> {
    let reports = check(&case.file);
    assert!(!reports.is_empty(), "{}", case.name);
    for report in &reports {
        let is_intact = matches!(report.integrity, Integrity::Intact { .. });
        assert!(is_intact, "{}, {:?}", case.name, report.integrity);
    }
    reports
}

#[test]
fn each_of_30_shadow_attacks_is_found() {
    let attacks = shadow_attacks();
    let mut found = 0;
    let mut classes = BTreeSet::new();
    for attack in &attacks {
        let name = attack.case.name;
        let reports = intact(&attack.case);
        let report = reports.last().unwrap();
        assert_eq!(report.verdict(), Verdict::Changed, "{name}");
        let kinds: BTreeSet<Kind> = report.findings.iter().map(|finding| finding.kind).collect();
        assert!(kinds.contains(&attack.finding), "{name}, {kinds:?}");
        classes.insert(attack.finding.class());
        found += 1;
    }
    let files: BTreeSet<&[u8]> = attacks.iter().map(|attack| &attack.case.file[..]).collect();
    assert_eq!((files.len(), found), (30, 30));
    let shadow = [
        AttackClass::Hide,
        AttackClass::Replace,
        AttackClass::HideAndReplace,
    ];
    assert!(classes.is_superset(&shadow.into()));
    println!("{found} of {} shadow attacks found", attacks.len());
}

#[test]
fn none_of_30_clean_files_gives_an_alarm() {
    let files = clean_files();
    let mut alarms = 0;
    for case in &files {
        for report in intact(case) {
            if report.verdict() != Verdict::Valid {
                alarms += 1;
                println!("{}, {}, {:?}", case.name, report.field, report.findings);
            }
        }
    }
    let distinct: BTreeSet<&[u8]> = files.iter().map(|case| &case.file[..]).collect();
    println!("{alarms} alarms in {} clean files", files.len());
    assert_eq!((distinct.len(), alarms), (30, 0));
}

#[test]
fn the_permitted_changes_have_names() {
    let files = clean_files();
    let changes = |name: &str| -> Vec<ChangeKind> {
        let case = files.iter().find(|case| case.name == name).unwrap();
        let reports = check(&case.file);
        reports[0]
            .changes
            .iter()
            .map(|change| change.kind)
            .collect()
    };
    use ChangeKind as Change;
    assert_eq!(changes("one signature"), []);
    assert_eq!(changes("the same objects again"), []);
    assert_eq!(changes("a text value"), [Change::FieldValue]);
    assert_eq!(changes("a highlight"), [Change::Annotation]);
    assert_eq!(
        changes("a second signature in its field"),
        [Change::Signature]
    );
    assert_eq!(
        changes("validation data and a time stamp"),
        [Change::ValidationData, Change::Timestamp]
    );
}

#[test]
#[ignore = "it writes files to the folder of WEAVON_TRUST_SUITE, LIM-645"]
fn write_the_suites() {
    let folder = std::env::var("WEAVON_TRUST_SUITE").unwrap();
    let attacks = shadow_attacks().into_iter().map(|attack| attack.case);
    for (suite, cases) in [("attack", attacks.collect()), ("clean", clean_files())] {
        for (index, case) in cases.iter().enumerate() {
            let name = case.name.replace(' ', "-");
            let path = format!("{folder}/{suite}-{:02}-{name}.pdf", index + 1);
            std::fs::write(path, &case.file).unwrap();
        }
    }
}
