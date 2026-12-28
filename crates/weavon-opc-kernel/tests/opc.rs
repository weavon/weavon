//! Part names, content types, relationships and edits of a package.

mod support;

use support::{content, with};
use weavon_opc_kernel::{
    BudgetError, Error, Fuel, Result, Session,
    opc::{ContentTypes, Package, PartName, Relationships},
    zip,
};

fn fuel() -> Fuel {
    Fuel::new(64 << 20, 300 << 20, 128)
}
fn session() -> Session<'static> {
    with(fuel())
}
const START: &str =
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#;
fn ct(body: &str) -> Result<ContentTypes> {
    ContentTypes::parse(format!("{START}{body}</Types>").as_bytes(), &mut fuel())
}
#[test]
fn override_and_default_rules() -> Result<()> {
    let types = ct(
        r#"<Default Extension="xml" ContentType="application/xml"/><Override PartName="/a.XML" ContentType="text/xml"/>"#,
    )?;
    assert_eq!(types.content_type("a.xml"), Some("text/xml"));
    assert_eq!(types.content_type("X.XML"), Some("application/xml"));
    for body in [
        r#"<Default Extension="xml" ContentType="application/xml"/><Default Extension="XML" ContentType="text/xml"/>"#,
        r#"<Override PartName="/a" ContentType="x/y"/><Override PartName="/A" ContentType="x/z"/>"#,
        r#"<Override PartName="foo" ContentType="x/y"/>"#,
        r#"<Default Extension="a" ContentType="x y"/>"#,
        r#"<Bad/>"#,
    ] {
        assert!(ct(body).is_err());
    }
    let t = format!("{START}</Types>");
    let b = zip::write(
        [("[Content_Types].xml", t.as_bytes()), ("a.xml", b"<a/>")],
        &mut session(),
    )?;
    assert_eq!(
        Package::open(&b, &mut session()).map(drop),
        Err(Error::ContentTypes)
    );
    Ok(())
}

#[test]
fn resolve_targets_and_increment_arbitrary_precision_ids() -> Result<()> {
    let s = &mut session();
    let p = PartName::resolve(Some("d/m/a.xml"), ".././b.xml#p1", &mut s.fuel)?;
    assert_eq!(p, PartName::new("D/B.xml", &mut s.fuel)?);
    assert_eq!(
        p,
        PartName::resolve(Some("foo/c.xml"), "/d/b.xml", &mut s.fuel)?
    );
    for t in [
        "..",
        "../../x",
        "//host/path",
        "file:///a",
        "x/%2f",
        "%2E./x",
        "a?b",
        "..\\a",
    ] {
        assert!(PartName::resolve(Some("a/b"), t, &mut s.fuel).is_err());
    }
    let xml=br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="x" Type="urn:t"/><Relationship Id="rId3" Target="y" Type="urn:t"/><Relationship Id="rId18446744073709551616" Target="z" Type="urn:t"/></Relationships>"#;
    let rel = Relationships::parse("d/_rels/a.rels", xml, &mut s.fuel)?;
    assert_eq!(rel.source(), Some("d/a"));
    assert_eq!(rel.next_id(&mut s.fuel)?, "rId18446744073709551617");
    Ok(())
}

#[test]
fn mutations_keep_untouched_bytes_and_reject_missing_targets_atomically() -> Result<()> {
    let s = &mut session();
    let mut p = Package::new();
    let raw = b"<?xml version='1.0'?> \n<r z='a'/>\r\n";
    p.put_part("word/a.xml", "application/xml", raw, s)?;
    p.put_part("b.bin", "application/octet-stream", b"xyz", s)?;
    p.put_part("other.bin", "application/octet-stream", b"abc", s)?;
    assert_eq!(
        p.add_relationship(None, "urn:doc", "word/a.xml", false, s)?,
        "rId1"
    );
    assert_eq!(
        p.add_relationship(Some("word/a.xml"), "urn:file", "../b.bin", false, s)?,
        "rId1"
    );
    assert_eq!(
        p.add_relationship(
            Some("word/a.xml"),
            "urn:url",
            "https://example.org/?a=1&b=2",
            true,
            s
        )?,
        "rId2"
    );
    let snapshot = p.write_bytes(s)?;
    let before = Package::open(&snapshot, s)?;
    assert_eq!(
        p.add_relationship(None, "urn:d", "missing", false, s),
        Err(Error::Dangling)
    );
    assert_eq!(snapshot, p.write_bytes(s)?);
    p.put_part("B.bin", "application/octet-stream", b"123", s)?;
    let saved = p.write_bytes(s)?;
    let after = Package::open(&saved, s)?;
    for entry in before.entries() {
        if entry.name() != "b.bin" {
            let same = after
                .entries()
                .find(|e| e.name() == entry.name())
                .ok_or(Error::Dangling)?;
            assert_eq!(entry.read(s)?, same.read(s)?);
        }
    }
    assert_eq!(content(&after, "b.bin", s)?, b"123");
    assert!(p.remove_part("b.bin", s)?);
    assert!(!p.remove_part("b.bin", s)?);
    let set = p
        .relationships(Some("WORD/a.xml"))
        .ok_or(Error::Relationship)?;
    assert_eq!(set.links().len(), 1);
    assert_eq!(set.next_id(&mut s.fuel)?, "rId3");
    assert_eq!(content(&p, "word/a.xml", s)?, raw);
    assert!(p.remove_part("word/a.xml", s)?);
    let saved = p.write_bytes(s)?;
    let reread = Package::open(&saved, s)?;
    assert!(reread.relationships(Some("word/a.xml")).is_none());
    assert_eq!(
        reread
            .relationships(None)
            .ok_or(Error::Relationship)?
            .links()
            .len(),
        0
    );
    assert_eq!(content(&reread, "other.bin", s)?, b"abc");
    Ok(())
}

#[test]
fn failed_budget_does_not_publish_half_an_edit() -> Result<()> {
    let s = &mut session();
    let mut p = Package::new();
    p.put_part("a", "text/plain", b"x", s)?;
    let bytes = p.write_bytes(s)?;
    let mut succeeded = false;
    for cap in (0..32000).step_by(61) {
        match p.put_part(
            "b",
            "application/xml",
            b"<b/>",
            &mut with(Fuel::new(cap, 50000, 10)),
        ) {
            Err(Error::Budget(BudgetError::BytesExhausted)) => assert_eq!(p.write_bytes(s)?, bytes),
            Ok(()) => {
                succeeded = true;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    assert!(succeeded);
    Ok(())
}

#[test]
fn cannot_derive_parts_from_parts_or_hide_invalid_segments() -> Result<()> {
    let mut p = Package::new();
    let s = &mut session();
    p.put_part("a", "text/plain", b"x", s)?;
    assert_eq!(
        p.put_part("A/x", "text/plain", b"y", s),
        Err(Error::PartName)
    );
    assert_eq!(p.parts().count(), 1);
    for target in ["%2e/../x", "b\\a/../x", "urn:bad/../x"] {
        assert_eq!(
            PartName::resolve(None, target, &mut s.fuel),
            Err(Error::PartName)
        );
    }
    Ok(())
}

#[test]
fn reciprocal_links_are_independent_of_roles_and_types() -> Result<()> {
    let mut p = Package::new();
    let s = &mut session();
    let prefix = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let ty = "application/vnd.openxmlformats-officedocument.presentationml";
    for (path, role) in [("m.xml", "slideMaster"), ("l.xml", "slideLayout")] {
        p.put_part(path, &format!("{ty}.{role}+xml"), b"<p/>", s)?;
    }
    p.add_relationship(
        Some("m.xml"),
        &format!("{prefix}/slideLayout"),
        "l.xml",
        false,
        s,
    )?;
    p.add_relationship(Some("l.xml"), "urn:slideMaster", "m.xml", false, s)?;
    p.add_relationship(
        Some("l.xml"),
        &format!("{prefix}/slideMaster"),
        "m.xml",
        false,
        s,
    )?;
    p.put_part("m.xml", "application/xml", b"<m/>", s)?;
    let b = p.write_bytes(s)?;
    assert_eq!(Package::open(&b, s)?.all_relationships().len(), 2);
    Ok(())
}

const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const SLIDE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";

fn with_links(xml: &str) -> Result<Vec<u8>> {
    let types = format!(
        r#"{START}<Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>"#
    );
    zip::write(
        [
            ("[Content_Types].xml", types.as_bytes()),
            ("d.xml", b"<d/>"),
            ("a.xml", b"<a/>"),
            ("_rels/d.xml.rels", xml.as_bytes()),
        ],
        &mut session(),
    )
}

#[test]
fn reciprocal_and_self_slide_navigation() -> Result<()> {
    let s = &mut session();
    let mut p = Package::new();
    for slide in ["ppt/slides/1.xml", "ppt/slides/2.xml"] {
        p.put_part(
            slide,
            "application/vnd.openxmlformats-officedocument.presentationml.slide+xml",
            b"<sld/>",
            s,
        )?;
    }
    for (source, target) in [("1", "2"), ("2", "1"), ("1", "1")] {
        p.add_relationship(
            Some(&format!("ppt/slides/{source}.xml")),
            SLIDE,
            &format!("{target}.xml"),
            false,
            s,
        )?;
    }
    let saved = p.write_bytes(s)?;
    let p = Package::open(&saved, s)?;
    assert_eq!(
        p.relationships(Some("ppt/slides/1.xml"))
            .ok_or(Error::Relationship)?
            .links()
            .len(),
        2
    );
    Ok(())
}

#[test]
fn removed_picture_never_rebinds() -> Result<()> {
    let s = &mut session();
    let mut p = Package::new();
    let source = Some("d.xml");
    p.put_part(
        "d.xml",
        "application/xml",
        br#"<x xmlns:r="urn:r" r:embed="rId1"/>"#,
        s,
    )?;
    p.put_part("old.png", "image/png", b"1", s)?;
    assert_eq!(
        p.add_relationship(source, "urn:ref", "old.png", false, s)?,
        "rId1"
    );
    p.remove_part("old.png", s)?;
    p.put_part("new.png", "image/png", b"2", s)?;
    assert_eq!(
        p.add_relationship(source, "urn:ref", "new.png", false, s)?,
        "rId2"
    );
    assert!(
        p.relationships(source)
            .and_then(|s| s.get("rId1"))
            .is_none()
    );
    Ok(())
}

#[test]
fn word_null_is_a_placeholder_only_on_input() -> Result<()> {
    let xml = format!(
        r#"<Relationships xmlns="{REL}"><Relationship Id="b" Type="urn:image" Target="NULL"/></Relationships>"#
    );
    let s = &mut session();
    let input = with_links(&xml)?;
    let mut p = Package::open(&input, s)?;
    let before = p.write_bytes(s)?;
    assert_eq!(
        p.add_relationship(Some("d.xml"), "urn:image", "NULL", false, s),
        Err(Error::Dangling)
    );
    assert_eq!(before, p.write_bytes(s)?);
    p.add_relationship(Some("d.xml"), "urn:ref", "a.xml", false, s)?;
    let saved = p.write_bytes(s)?;
    let reopened = Package::open(&saved, s)?;
    assert_eq!(
        reopened
            .relationships(Some("d.xml"))
            .and_then(|s| s.get("b"))
            .ok_or(Error::Dangling)?
            .target,
        "NULL"
    );
    Ok(())
}

#[test]
fn unrelated_xml_does_not_consume_the_edit_budget() -> Result<()> {
    let mut p = Package::new();
    let xml = format!("<sheet>{}</sheet>", "<c r='1'/>".repeat(5000));
    p.put_part(
        "sheet.xml",
        "application/xml",
        xml.as_bytes(),
        &mut session(),
    )?;
    p.put_part("tiny.xml", "application/xml", b"<a/>", &mut session())?;
    let s = &mut with(Fuel::new(1 << 20, 1 << 22, 64));
    for i in 0..500 {
        p.put_part(
            "tiny.xml",
            "application/xml",
            format!("<a>{i}</a>").as_bytes(),
            s,
        )?;
    }
    assert_eq!(content(&p, "tiny.xml", s)?, b"<a>499</a>");
    Ok(())
}

#[test]
fn unrelated_edit_copies_local_member_and_central_attributes() -> Result<()> {
    let s = &mut session();
    let mut p = Package::new();
    p.put_part("keep", "text/plain", &[42; 4096], s)?;
    p.put_part("edit", "text/plain", b"a", s)?;
    let mut b = p.write_bytes(s)?;
    let find = |b: &[u8], sig: &[u8], off: usize| {
        b.windows(off + 4)
            .position(|s| s.starts_with(sig) && s[off..] == *b"keep")
            .ok_or(Error::Zip)
    };
    let start = find(&b, b"PK\x03\x04", 30)?;
    let cd = find(&b, b"PK\x01\x02", 46)?;
    let end = b
        .windows(4)
        .position(|s| s == b"PK\x01\x02")
        .ok_or(Error::Zip)?;
    b[start + 10] = 17;
    b[cd + 12] = 17;
    b[cd + 38] = 7;
    assert_eq!(b[start + 8], 8);
    let mut p = Package::open(&b, s)?;
    p.put_part("edit", "text/plain", b"longer", s)?;
    let output = p.write_bytes(s)?;
    let new = find(&output, b"PK\x03\x04", 30)?;
    assert_eq!(&output[new..new + end - start], &b[start..end]);
    assert_eq!(output[find(&output, b"PK\x01\x02", 46)? + 38], 7);
    Package::open(&output, s)?;
    Ok(())
}

#[test]
fn encoded_utf8_target_resolves_to_zip_name() -> Result<()> {
    let s = &mut session();
    assert_eq!(
        PartName::resolve(None, "%C3%A9.bin", &mut s.fuel)?.as_str(),
        "é.bin"
    );
    let mut p = Package::new();
    p.put_part("é.bin", "image/png", b"a", s)?;
    p.add_relationship(None, "urn:ref", "%C3%A9.bin", false, s)?;
    Package::open(&p.write_bytes(s)?, s)?;
    Ok(())
}

#[test]
fn blank_segment_cannot_be_a_report_path() {
    for name in ["\u{a0}", "a/\u{a0}/b"] {
        assert_eq!(
            Package::new().put_part(name, "text/plain", b"x", &mut session()),
            Err(Error::PartName)
        );
    }
}

#[test]
fn relationship_edits_preserve_existing_lexical_xml() -> Result<()> {
    let start = format!("<p:Relationships xmlns:p='{REL}' xmlns:x='urn:vendor'><!--retain-->\n");
    let old = "<p:Relationship Id='rId4' Target='a.xml' TargetMode='Internal' Type='urn:a' x:custom='q' />";
    let xml = format!("{start}{old}</p:Relationships>");
    let s = &mut session();
    let input = with_links(&xml)?;
    let mut p = Package::open(&input, s)?;
    p.add_relationship(Some("d.xml"), "urn:e", "https://example.org", true, s)?;
    let edited = String::from_utf8(content(&p, "_rels/d.xml.rels", s)?).unwrap();
    assert!(edited.starts_with(&format!("{start}{old}")), "{edited}");
    p.remove_part("a.xml", s)?;
    assert_eq!(
        content(&p, "_rels/d.xml.rels", s)?,
        edited.replace(old, "").as_bytes()
    );
    Ok(())
}

#[test]
fn reopened_source_reserves_stale_references() -> Result<()> {
    let s = &mut session();
    let mut p = Package::new();
    p.put_part(
        "d.xml",
        "application/xml",
        br#"<x xmlns:r="urn:r" r:embed="rId&#49;"/>"#,
        s,
    )?;
    p.put_part("old.png", "image/png", b"old", s)?;
    let source = Some("d.xml");
    let id = p.add_relationship(source, "urn:image", "old.png", false, s)?;
    let removed = p
        .remove_part_with_links("old.png", s)?
        .ok_or(Error::Dangling)?;
    assert_eq!(removed[0].source.as_deref(), source);
    assert_eq!(removed[0].id, id);
    let saved = p.write_bytes(s)?;
    let mut p = Package::open(&saved, s)?;
    p.put_part("new.png", "image/png", b"new", s)?;
    assert_ne!(
        p.add_relationship(source, "urn:image", "new.png", false, s)?,
        id
    );
    Ok(())
}

#[test]
fn custom_xml_with_doctype_is_opaque_on_input() -> Result<()> {
    let types = format!("{START}<Default Extension='xml' ContentType='application/xml'/></Types>");
    let xml = b"<!DOCTYPE data><data/>";
    let s = &mut session();
    let b = zip::write(
        [
            ("[Content_Types].xml", types.as_bytes()),
            ("customXml/item1.xml", xml),
        ],
        s,
    )?;
    let p = Package::open(&b, s)?;
    let part = p.part("customXml/item1.xml").ok_or(Error::Dangling)?;
    let bytes = part.read(s)?;
    assert_eq!(&*bytes, xml);
    assert_eq!(
        bytes.xml(&mut s.fuel).map(drop),
        Err(Error::Xml(weavon_base::xml::XmlError::ForbiddenDeclaration))
    );
    assert_eq!(p.write_bytes(s)?, b);
    Ok(())
}

#[test]
fn batched_parts_and_spans_commit_only_after_validation() -> Result<()> {
    let s = &mut session();
    let mut p = Package::new();
    for name in ["a.xml", "b.xml"] {
        p.put_part(name, "application/xml", b"<a>abc</a>", s)?;
    }
    let before = p.write_bytes(s)?;
    assert!(
        p.replace_parts(&[("a.xml", b"<x/>"), ("b.xml", b"<z>")], s)
            .is_err()
    );
    assert!(p.edit_xml("a.xml", &[(3..5, "q"), (4..6, "z")], s).is_err());
    assert_eq!(p.write_bytes(s)?, before);
    p.replace_parts(&[("a.xml", b"<x/>"), ("b.xml", b"<y/>")], s)?;
    assert_eq!(content(&p, "a.xml", s)?, b"<x/>");
    assert_eq!(content(&p, "b.xml", s)?, b"<y/>");
    Ok(())
}

#[test]
fn recreating_a_source_keeps_its_relationship_counter() -> Result<()> {
    let mut p = Package::new();
    let s = &mut session();
    p.put_part("a.xml", "application/xml", b"<a/>", s)?;
    p.put_part("old.png", "image/png", b"1", s)?;
    let first = p.add_relationship(Some("a.xml"), "urn:image", "old.png", false, s)?;
    p.remove_part("a.xml", s)?;
    p.put_part("A.xml", "application/xml", b"<a/>", s)?;
    let second = p.add_relationship(Some("A.xml"), "urn:image", "old.png", false, s)?;
    assert_ne!(first, second);
    assert_eq!(second, "rId2");
    Ok(())
}
