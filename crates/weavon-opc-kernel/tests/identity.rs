//! Stable identities of parts and nodes, and their alignment after an edit.

mod support;

use support::with;
use weavon_base::hash::Sha256;
use weavon_opc_kernel::{
    Error, Fuel, Result, Session,
    identity::{self, DocumentPin, Origin, StableId},
    opc::Package,
    xml_ns::XmlDoc,
};

fn fuel() -> Fuel {
    Fuel::new(64 << 20, 100 << 20, 128)
}
fn session() -> Session<'static> {
    with(fuel())
}
fn word(body: &str) -> Result<Vec<StableId<'static>>> {
    let s = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="http://schemas.microsoft.com/office/word/2010/wordml">{body}</w:document>"#
    );
    let tree = XmlDoc::parse(s.as_bytes(), &mut fuel())?;
    identity::extract("word/document.xml", &tree, &mut fuel())
}
#[test]
fn unique_and_repeated_paragraph_ids() -> Result<()> {
    let p = word("<w:p v:paraId='00AB4567'/><w:p v:paraId='000000AA'/><w:p v:paraId='000000aa'/>")?;
    assert_eq!(p[0].id, "docx_paragraph:00ab4567");
    assert!(p[1].id.starts_with("docx_paragraph:at:"));
    assert!(p[2].id.starts_with("docx_paragraph:at:"));
    assert_ne!(p[1].id, p[2].id);
    assert_eq!(
        p[0].id,
        word("<w:p v:paraId='00ab4567'><w:r><w:t>Changed</w:t></w:r></w:p>")?[0].id
    );
    Ok(())
}
#[test]
fn structural_fingerprints_ignore_run_splits_prefixes_and_revision_noise() -> Result<()> {
    let original =
        word("<w:p w:rsidR='aa'><w:r><w:rPr><w:b/></w:rPr><w:t>A &amp; B</w:t></w:r></w:p>")?;
    let split = word(
        "<w:p w:rsidP='ff'><x:r xmlns:x='http://schemas.openxmlformats.org/wordprocessingml/2006/main'><x:rPr><x:b/></x:rPr><x:t xml:space='preserve'>A </x:t></x:r>\n<w:r w:rsidDel='b'><w:rPr><w:b/></w:rPr><w:t>&#38; B</w:t></w:r></w:p>",
    )?;
    assert_eq!(original[0].fingerprint, split[0].fingerprint);
    for changed in [
        "<w:p><w:r><w:t>A &amp; B</w:t></w:r></w:p>",
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>A &amp; C</w:t></w:r></w:p>",
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>A</w:t><w:br/><w:t> &amp; B</w:t></w:r></w:p>",
    ] {
        assert_ne!(original[0].fingerprint, word(changed)?[0].fingerprint);
    }
    Ok(())
}
#[test]
fn word_kinds_and_foreign_namespaces() -> Result<()> {
    let ids = word(
        "<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:bookmarkStart w:name='First'/><w:comment w:id='8'/><w:footnote w:id='-1'/><w:endnote w:id='1'/><w:hdr/><w:ftr/><w:style w:styleId='Body'/><p xmlns='urn:alien'/><w:drawing/>",
    )?;
    assert_eq!(
        ids.iter().map(|id| id.kind).collect::<Vec<_>>(),
        [
            "docx_table",
            "docx_row",
            "docx_cell",
            "docx_paragraph",
            "docx_bookmark",
            "docx_comment",
            "docx_footnote",
            "docx_endnote",
            "docx_header",
            "docx_footer",
            "docx_style",
            "docx_drawing"
        ]
    );
    assert_eq!(ids[5].origin, Origin::Derived);
    assert_eq!(ids[5].rfc9().kind, "package_part");
    assert_eq!(ids[3].rfc9().kind, "docx_paragraph");
    Ok(())
}
#[test]
fn spreadsheet_keys_and_formula_changes() -> Result<()> {
    let xml = r#"<worksheet xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships"><sheet name="Data" sheetId="7" r:id="rId2"/><cols><col min="2" max="4"/></cols><sheetData><row r="42"><c r="B42"><f>7+5</f><v>12</v></c><c r="C42"/></row></sheetData><definedName name="ä name"/><tableParts><tablePart r:id="rId3"/></tableParts><si><t>Foo</t></si></worksheet>"#;
    let parse = |s: &str| -> Result<_> {
        let d = XmlDoc::parse(s.as_bytes(), &mut fuel())?;
        identity::extract("xl/workbook.xml", &d, &mut fuel())
    };
    let ids = parse(xml)?;
    assert_eq!(
        ids.iter().map(|id| id.kind).collect::<Vec<_>>(),
        [
            "xlsx_sheet",
            "xlsx_column",
            "xlsx_row",
            "xlsx_cell",
            "xlsx_cell",
            "xlsx_defined_name",
            "xlsx_table",
            "xlsx_shared_string"
        ]
    );
    assert_eq!(ids[0].id, "xlsx_sheet:7");
    assert_eq!(ids[3].id, "xlsx_cell:B42");
    assert!(ids[3].formula);
    assert!(!ids[4].formula);
    assert_eq!(ids[3].id, parse(&xml.replace("7+5", "A1"))?[3].id);
    for id in ids {
        let wire = id.rfc9();
        assert!(
            wire.id.len() <= 128
                && wire.id.as_bytes()[0].is_ascii_alphanumeric()
                && wire
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.:/-".contains(&b))
        );
    }
    Ok(())
}
#[test]
fn pptx_group_paths_and_slide_ids() -> Result<()> {
    let xml=br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldId id="257"/><p:sldMasterId id="1"/><p:sldLayoutId id="2"/><p:grpSp><p:nvGrpSpPr><p:cNvPr id="9"/></p:nvGrpSpPr><p:sp><p:nvSpPr><p:cNvPr id="3"/></p:nvSpPr></p:sp></p:grpSp><p:sp><p:nvSpPr><p:cNvPr id="3"/></p:nvSpPr></p:sp></p:presentation>"#;
    let d = XmlDoc::parse(xml, &mut fuel())?;
    let ids = identity::extract("ppt/presentation.xml", &d, &mut fuel())?;
    assert_eq!(
        ids.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        [
            "pptx_slide:257",
            "pptx_slide_master:1",
            "pptx_slide_layout:2",
            "pptx_shape:9",
            "pptx_shape:9/3",
            "pptx_shape:3"
        ]
    );
    Ok(())
}
#[test]
fn package_pin_and_identity_survive_reopening() -> Result<()> {
    let mut p = Package::new();
    let s = &mut session();
    p.put_part(
        "word/document.xml",
        "application/xml",
        br#"<p xmlns="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#,
        s,
    )?;
    let data = p.write_bytes(s)?;
    let pin = p.pin(s)?;
    assert_eq!(pin.digest_sha256, Sha256::digest(&data));
    assert_eq!(pin.byte_size, data.len() as u64);
    assert_eq!(pin, DocumentPin::from_bytes(&data, &mut s.fuel)?);
    let reopened = Package::open(&data, s)?;
    assert_eq!(reopened.identities(s)?, p.identities(s)?);
    assert_eq!(
        reopened
            .identities(s)?
            .first()
            .ok_or(Error::InvalidEdit)?
            .kind,
        "docx_paragraph"
    );
    assert_eq!(reopened.write_bytes(s)?, data);
    Ok(())
}

#[test]
fn moving_a_paragraph_changes_only_its_locator() -> Result<()> {
    let a = word("<w:p v:paraId='00AB4567'/>")?;
    let b = word("<w:bookmarkStart w:id='42'/><w:p v:paraId='00AB4567'/>")?;
    assert_ne!(a[0].node, b[1].node);
    assert_eq!(a[0], b[1]);
    Ok(())
}

#[test]
fn one_letter_edit_keeps_table_row_cell_and_paragraph() -> Result<()> {
    let body = "<w:tbl><w:tr v:paraId='2933918C'><w:tc><w:p><w:r><w:t>10</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
    let before = word(body)?;
    let after = word(&body.replace("10", "11"))?;
    for (a, b) in before.iter().zip(&after) {
        assert_eq!(a.id, b.id, "{}", a.kind);
    }
    assert_eq!(before[1].id, "docx_row:2933918c");
    Ok(())
}

#[test]
fn twin_deletion_keeps_survivors_between_anchors() -> Result<()> {
    let mut body = String::new();
    for n in 1..=335 {
        body.push_str(&format!("<w:p v:paraId='{n:08X}'/><w:p>Total</w:p>"));
    }
    let before = word(&body)?;
    let after = word(&body.replacen("<w:p>Total</w:p>", "", 1))?;
    for (a, b) in before[2..].iter().zip(&after[1..]) {
        assert_eq!(a.id, b.id);
    }
    Ok(())
}

#[test]
fn word_proofing_marks_do_not_change_fingerprints() -> Result<()> {
    let plain = word("<w:p><w:r><w:t>Hello</w:t></w:r></w:p>")?;
    let marked = word(
        "<w:p><w:proofErr/><w:r><w:rPr/><w:lastRenderedPageBreak/><w:t>Hello</w:t></w:r></w:p>",
    )?;
    assert_eq!(plain[0].fingerprint, marked[0].fingerprint);
    Ok(())
}

#[test]
fn underlined_tab_differs_from_plain_tab() -> Result<()> {
    let a = word("<w:p><w:r><w:tab/></w:r></w:p>")?;
    let b = word("<w:p><w:r><w:rPr><w:u/></w:rPr><w:tab/></w:r></w:p>")?;
    assert_ne!(a[0].fingerprint, b[0].fingerprint);
    Ok(())
}

fn spreadsheet(xml: &str) -> Result<Vec<StableId<'static>>> {
    let xml = format!(r#"<{xml}"#);
    let doc = XmlDoc::parse(xml.as_bytes(), &mut fuel())?;
    identity::extract("xl/workbook.xml", &doc, &mut fuel())
}
const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

#[test]
fn sheet_and_table_names_and_relationships_can_change() -> Result<()> {
    for body in [
        "<sheet sheetId='7' name='Data' r:id='rId2'/>",
        "<table id='8' name='Data'/>",
        "<tablePart r:id='rId2'/>",
    ] {
        let xml = format!("workbook xmlns='{S}' xmlns:r='{R}'>{body}</workbook>");
        let b = spreadsheet(&xml.replace("Data", "Sales").replace("rId2", "rId7"))?;
        assert_eq!(spreadsheet(&xml)?[0].id, b[0].id);
    }
    Ok(())
}

#[test]
fn drawing_ignores_relationship_number() -> Result<()> {
    let body = format!("<w:drawing xmlns:r='{R}' r:embed='rId5'/>");
    assert_eq!(
        word(&body)?[0].id,
        word(&body.replace("rId5", "rId6"))?[0].id
    );
    Ok(())
}

#[test]
fn note_insertion_does_not_capture_old_note_id() -> Result<()> {
    for kind in ["footnote", "endnote", "comment"] {
        let note = |i, t: &str| format!("<w:{kind} w:id='{i}'><w:p>{t}</w:p></w:{kind}>");
        let a = word(&note(1, "Alpha"))?;
        let b = identity::align(
            &a,
            word(&(note(1, "New") + &note(2, "Alpha")))?,
            &mut fuel(),
        )?;
        assert_eq!(a[0].id, b[2].id);
        assert_ne!(a[0].id, b[0].id);
    }
    Ok(())
}

#[test]
fn runs_charts_and_images_have_report_targets() -> Result<()> {
    let mut p = Package::new();
    let s = &mut session();
    p.put_part("word/document.xml","application/xml",br#"<p xmlns="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><r><t>A</t></r></p>"#,s)?;
    p.put_part("xl/charts/chart1.xml","application/xml",br#"<chartSpace xmlns="http://schemas.openxmlformats.org/drawingml/2006/chart"><chart/></chartSpace>"#,s)?;
    p.put_part("word/media/image1.png", "image/png", b"image", s)?;
    let ids = p.identities(s)?;
    for (path, kind) in [
        ("word/document.xml", "docx_run"),
        ("xl/charts/chart1.xml", "xlsx_chart"),
        ("word/media/image1.png", "package_part"),
    ] {
        assert!(
            ids.iter()
                .any(|id| id.part_path == path && id.rfc9().kind == kind),
            "{kind} missing {ids:?}"
        );
    }
    Ok(())
}

#[test]
fn calculation_chain_is_not_a_worksheet() -> Result<()> {
    let ids = spreadsheet(&format!(
        "calcChain xmlns='{S}'><c r='A1'/><c r='A1'/></calcChain>"
    ))?;
    assert!(ids.is_empty(), "{ids:?}");
    Ok(())
}

#[test]
fn unanchored_twin_deletion_rebases_only_the_surviving_nodes() -> Result<()> {
    let mut body = String::new();
    for n in 0..335 {
        body.push_str(&format!("<w:p>Total</w:p><w:p>Label{n}</w:p>"));
    }
    let base = word(&body)?;
    let branch = word(&body.replacen("<w:p>Total</w:p>", "", 1))?;
    let aligned = identity::align(&base, branch, &mut fuel())?;
    assert_eq!(aligned.len(), 669);
    for (id, old) in aligned.iter().zip(&base[1..]) {
        assert_eq!(id, old);
        assert_eq!(id.origin, Origin::Aligned);
    }
    Ok(())
}

#[test]
fn mixed_insertion_and_edit_transport_nested_keys() -> Result<()> {
    let base = word("<w:p><w:r><w:t>First</w:t></w:r></w:p><w:p>Anchor</w:p><w:p>Total</w:p>")?;
    let branch = word(
        "<w:p><w:r><w:t>FirsT</w:t></w:r></w:p><w:p>Anchor</w:p><w:p>Total</w:p><w:p>New</w:p>",
    )?;
    let aligned = identity::align(&base, branch, &mut fuel())?;
    assert_eq!(base, aligned[..4]);
    assert_eq!(aligned[4].origin, Origin::Inserted);
    assert!(!base.contains(&aligned[4]));
    Ok(())
}

#[test]
fn duplicate_native_key_recovers_the_original_from_context() -> Result<()> {
    let original = "<w:p v:paraId='00ABCDEF'>One</w:p><w:p>Anchor</w:p>";
    let base = word(original)?;
    let branch = word(&format!("{original}<w:p v:paraId='00ABCDEF'>Two</w:p>"))?;
    let aligned = identity::align(&base, branch, &mut fuel())?;
    assert_eq!(base, aligned[..2]);
    assert!(!base.contains(&aligned[2]));
    Ok(())
}

#[test]
fn adjacent_indistinguishable_twins_do_not_silently_alias() -> Result<()> {
    let base = word("<w:p>X</w:p><w:p>X</w:p>")?;
    let branch = word("<w:p>X</w:p>")?;
    let aligned = identity::align(&base, branch, &mut fuel())?;
    assert_eq!(aligned[0].origin, Origin::Ambiguous);
    assert!(!base.contains(&aligned[0]));
    Ok(())
}

#[test]
fn an_insert_and_a_delete_do_not_shift_twins() -> Result<()> {
    let base = word("<w:p>Sig</w:p><w:p>Sig</w:p><w:p>Old</w:p>")?;
    let branch = word("<w:p>New</w:p><w:p>Sig</w:p><w:p>Sig</w:p>")?;
    let aligned = identity::align(&base, branch, &mut fuel())?;
    assert_ne!(aligned[1], base[1], "{:?}", aligned[1].origin);
    assert_ne!(aligned[2], base[2], "{:?}", aligned[2].origin);
    Ok(())
}

#[test]
fn a_large_gap_checks_every_position_with_subquadratic_fuel() -> Result<()> {
    fn steps(n: usize) -> Result<usize> {
        let base = word(&"<w:p>Sig</w:p>".repeat(n))?;
        let body = "<w:p>New</w:p>".repeat(n - 1) + "<w:p>Sig</w:p>";
        let mut budget = Fuel::new(8 << 20, n * n, 128);
        let aligned = identity::align(&base, word(&body)?, &mut budget)?;
        assert_eq!(aligned.len(), n);
        assert!(aligned.iter().all(|id| id.origin == Origin::Ambiguous));
        let spent = n * n - budget.steps_left();
        let mut short = Fuel::new(8 << 20, spent - 1, 128);
        assert_eq!(
            identity::align(&base, word(&body)?, &mut short),
            Err(Error::Budget(
                weavon_opc_kernel::BudgetError::StepsExhausted
            ))
        );
        Ok(spent)
    }
    let small = steps(4096)?;
    let large = steps(8192)?;
    assert!(large > small && large < 3 * small, "{small} and {large}");
    Ok(())
}

#[test]
fn a_renumbered_worksheet_can_use_its_base_identity_scope() -> Result<()> {
    let sheet = |path: &str, value: u8| -> Result<_> {
        let xml = format!(
            "<worksheet xmlns='{S}'><sheetData><row r='1'><c r='A1'><v>{value}</v></c></row></sheetData></worksheet>"
        );
        let mut package = Package::new();
        package.put_part(path, "application/xml", xml.as_bytes(), &mut session())?;
        Ok(package)
    };
    let old = "xl/worksheets/sheet1.xml";
    let new = "xl/worksheets/sheet2.xml";
    let before = sheet(old, 1)?;
    let after = sheet(new, 2)?;
    let base = before.part_identities(old, &mut session())?;
    let branch = || after.part_identities(new, &mut session());
    assert_eq!(
        identity::align(&base, branch()?, &mut fuel()),
        Err(Error::InvalidEdit)
    );
    let mut mixed = branch()?;
    mixed[0].part_path = "xl/worksheets/sheet3.xml";
    assert_eq!(
        identity::align_renamed_part(&base, mixed, &mut fuel()),
        Err(Error::InvalidEdit)
    );
    let aligned = identity::align_renamed_part(&base, branch()?, &mut fuel())?;
    assert_eq!(aligned, base);
    assert!(aligned.iter().any(|id| id.id == "xlsx_cell:A1"));
    assert!(aligned.iter().any(|id| id.kind == "package_part"));
    Ok(())
}

#[test]
fn resolved_drawing_and_table_anchors_ignore_only_renumbering() -> Result<()> {
    let s = &mut session();
    let mut build = |target: &str, shift: bool| -> Result<_> {
        let mut p = Package::new();
        for name in ["a", "b"] {
            p.put_part(name, "image/png", b"image", s)?;
        }
        let path = "xl/worksheets/sheet1.xml";
        let id = if shift { "rId2" } else { "rId1" };
        p.put_part(path,"application/xml",format!("<worksheet xmlns='{S}' xmlns:r='{R}'><tableParts><tablePart r:id='{id}'/></tableParts><w:drawing xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main' r:embed='{id}'/></worksheet>").as_bytes(),s)?;
        if shift {
            p.add_relationship(Some(path), "urn:external", "https://example.org", true, s)?;
        }
        assert_eq!(
            p.add_relationship(Some(path), "urn:part", &format!("../../{target}"), false, s)?,
            id
        );
        let ids = p.part_identities(path, s)?;
        Ok((ids[0].id.clone(), ids[1].fingerprint))
    };
    let a = build("a", false)?;
    let b = build("a", true)?;
    let c = build("b", true)?;
    assert_eq!(a, b);
    assert_ne!(a.0, c.0);
    assert_ne!(a.1, c.1);
    Ok(())
}

#[test]
fn note_reference_in_native_paragraph_survives_reorder_and_text_change() -> Result<()> {
    fn make(changed: bool) -> Result<Package<'static>> {
        let mut p = Package::new();
        let s = &mut session();
        let prefix = "xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main' xmlns:v='http://schemas.microsoft.com/office/word/2010/wordml'";
        let original = if changed { 2 } else { 1 };
        let extra = if changed {
            "<w:p v:paraId='00AB1234'><w:r><w:footnoteReference w:id='1'/></w:r></w:p>"
        } else {
            ""
        };
        let body = format!(
            "<w:document {prefix}>{extra}<w:p v:paraId='00ABCDEF'><w:r><w:footnoteReference w:id='{original}'/></w:r></w:p></w:document>"
        );
        let notes = if changed {
            "<w:footnote w:id='1'>Alpha</w:footnote><w:footnote w:id='2'>Alpha edited</w:footnote>"
        } else {
            "<w:footnote w:id='1'>Alpha</w:footnote>"
        };
        p.put_part("word/document.xml", "application/xml", body.as_bytes(), s)?;
        p.put_part(
            "word/footnotes.xml",
            "application/xml",
            format!("<w:footnotes {prefix}>{notes}</w:footnotes>").as_bytes(),
            s,
        )?;
        p.add_relationship(
            Some("word/document.xml"),
            &format!("{R}/footnotes"),
            "footnotes.xml",
            false,
            s,
        )?;
        Ok(p)
    }
    let p = make(false)?;
    let q = make(true)?;
    let a = p.part_identities("word/footnotes.xml", &mut session())?;
    let b = identity::align(
        &a,
        q.part_identities("word/footnotes.xml", &mut session())?,
        &mut fuel(),
    )?;
    assert_eq!(a[0], b[1]);
    assert_ne!(a[0], b[0]);
    Ok(())
}
