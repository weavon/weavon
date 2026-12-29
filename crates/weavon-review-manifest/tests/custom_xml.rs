//! The `customXml` parts and their removal from a package.

mod common;

use std::num::NonZeroU32;

use common::{Review, TestResult, para, with_id};
use weavon_review_manifest::*;

const MAIN_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="../customXml/item1.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="../customXml/item2.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://weavon.org/?a=1&amp;b=>" TargetMode="External"/></Relationships>"#;

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/customXml/itemProps1.xml" ContentType="application/vnd.openxmlformats-officedocument.customXmlProperties+xml"/><Override PartName="/customXml/itemProps2.xml" ContentType="application/vnd.openxmlformats-officedocument.customXmlProperties+xml"></Override></Types>"#;

fn embedded() -> Result<EmbeddedCustomXmlManifest, Box<dyn std::error::Error>> {
    let review = Review::of(&[with_id(para("One"), 161)?, para("Two")])?;
    let packaging = CustomXmlPackaging::new(NonZeroU32::new(2).ok_or("zero")?);
    Ok(review.sidecar.to_embedded(packaging)?)
}

fn part(name: &str, data: impl Into<Vec<u8>>) -> PackagePart {
    PackagePart {
        name: name.to_owned(),
        data: data.into(),
    }
}

fn utf16(text: &str) -> Vec<u8> {
    let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
    units.flat_map(u16::to_le_bytes).collect()
}

/// A DOCX with a bibliography in `item1` and the manifest in `item2`.
fn package() -> Result<Vec<PackagePart>, Box<dyn std::error::Error>> {
    let parts = embedded()?.custom_xml_parts();
    Ok(vec![
        part("[Content_Types].xml", CONTENT_TYPES),
        part(
            "word/document.xml",
            format!("<w:t>{MANIFEST_NAMESPACE}</w:t>"),
        ),
        part("word/_rels/document.xml.rels", MAIN_RELS),
        part("customXml/item1.xml", "<b:Sources xmlns:b=\"urn:b\"/>"),
        part("customXml/itemProps1.xml", "<ds:datastoreItem/>"),
        part(
            "customXml/_rels/item1.xml.rels",
            String::from_utf8(parts.item_rels.data.clone())?.replace("itemProps2", "itemProps1"),
        ),
        parts.item,
        parts.item_props,
        parts.item_rels,
    ])
}

fn text(parts: &[PackagePart], name: &str) -> Result<String, Box<dyn std::error::Error>> {
    let part = parts.iter().find(|part| part.name == name);
    Ok(String::from_utf8(part.ok_or("no such part")?.data.clone())?)
}

#[test]
fn the_envelope_gives_the_same_manifest_back() -> TestResult {
    let manifest = embedded()?;
    let xml = manifest.to_custom_xml();
    assert_eq!(
        EmbeddedCustomXmlManifest::from_custom_xml(xml.as_bytes())?,
        manifest
    );
    Ok(())
}

#[test]
fn the_reader_accepts_the_changes_of_an_editor() -> TestResult {
    let manifest = embedded()?;
    let json = manifest.to_json();
    let quoted = json.replace('"', "&#x22;").replace(',', "&#44;");
    let uri = MANIFEST_NAMESPACE;
    let forms = [
        format!("\u{FEFF}<reviewManifest xmlns='{uri}'>\n{quoted}\n</reviewManifest>\n"),
        format!(
            "<!-- a > b --><ns0:reviewManifest a=\"x>y\" xmlns:ns0 = \"{uri}\">{quoted}</ns0:reviewManifest ><?p x?>"
        ),
        format!("<reviewManifest xmlns=\"{uri}\"><![CDATA[{json}]]></reviewManifest>"),
    ];
    for form in &forms {
        assert_eq!(
            EmbeddedCustomXmlManifest::from_custom_xml(form.as_bytes())?,
            manifest
        );
        assert_eq!(
            EmbeddedCustomXmlManifest::from_custom_xml(&utf16(
                form.trim_start_matches('\u{FEFF}')
            ))?,
            manifest
        );
    }
    Ok(())
}

#[test]
fn the_reader_rejects_what_is_not_one_manifest_element() -> TestResult {
    let xml = embedded()?.to_custom_xml();
    let one = xml.split_once('\n').ok_or("no declaration")?.1;
    for bad in [
        String::new(),
        "text".to_owned(),
        one.replace(MANIFEST_NAMESPACE, "urn:other"),
        one.replace("reviewManifest", "other"),
        one.replace("</reviewManifest>", ""),
        one.replace("</reviewManifest>", "<x/></reviewManifest>"),
        format!("{one}{one}"),
        format!("<!DOCTYPE x [<!ENTITY e \"v\">]>{one}"),
        one.replace("&quot;schema&quot;", "&e;schema&quot;"),
        format!("<reviewManifest xmlns=\"{MANIFEST_NAMESPACE}\"/>"),
        "<".to_owned(),
        "<!--".to_owned(),
        "<![CDATA[".to_owned(),
        "<![CDATA[]]>".to_owned(),
        "<>".to_owned(),
        "</>".to_owned(),
    ] {
        assert!(
            EmbeddedCustomXmlManifest::from_custom_xml(bad.as_bytes()).is_err(),
            "{bad}"
        );
    }
    assert!(EmbeddedCustomXmlManifest::from_custom_xml(&[0xFF, 0xFE, 0x3C]).is_err());
    assert!(EmbeddedCustomXmlManifest::from_custom_xml(&[0xC3, 0x28]).is_err());
    Ok(())
}

#[test]
fn a_filing_destination_that_rejects_custom_xml_gets_no_manifest() -> TestResult {
    let packaging =
        CustomXmlPackaging::new(NonZeroU32::MIN).with_filing_profile("court-x".parse()?);
    assert!(packaging.embeds_for(None));
    assert!(packaging.embeds_for(Some(&"journal-y".parse()?)));
    assert!(!packaging.embeds_for(Some(&"uspto-docx".parse()?)));
    assert!(!packaging.embeds_for(Some(&"court-x".parse()?)));

    let json = embedded()?
        .to_json()
        .replace(",\"strip_on_filing_profiles\":[\"uspto-docx\"]", "");
    let without_list = EmbeddedCustomXmlManifest::from_json(&json)?;
    assert!(
        without_list
            .packaging()
            .strip_on_filing_profiles()
            .is_empty()
    );
    assert!(
        !without_list
            .packaging()
            .embeds_for(Some(&"uspto-docx".parse()?))
    );
    Ok(())
}

#[test]
fn the_removal_takes_the_manifest_and_each_reference_to_it() -> TestResult {
    let mut parts = package()?;
    assert!(!review_manifest_stripped(&parts)?);
    let report = strip_review_manifests(&mut parts)?;
    assert_eq!(
        report.removed,
        [
            "customXml/item2.xml",
            "customXml/itemProps2.xml",
            "customXml/_rels/item2.xml.rels"
        ]
    );
    assert_eq!(
        report.edited,
        ["[Content_Types].xml", "word/_rels/document.xml.rels"]
    );
    assert!(review_manifest_stripped(&parts)?);

    let rels = text(&parts, "word/_rels/document.xml.rels")?;
    let removed = r#"<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="../customXml/item2.xml"/>"#;
    assert_eq!(rels, MAIN_RELS.replace(removed, ""));
    let types = text(&parts, "[Content_Types].xml")?;
    assert!(types.contains("itemProps1.xml") && !types.contains("itemProps2.xml"));
    assert!(types.ends_with("customXmlProperties+xml\"/></Types>"));
    assert_eq!(parts.len(), 6);
    assert!(text(&parts, "word/document.xml")?.contains(MANIFEST_NAMESPACE));

    let before = parts.clone();
    assert_eq!(strip_review_manifests(&mut parts)?, StripReport::default());
    assert_eq!(parts, before);
    Ok(())
}

#[test]
fn the_removal_finds_a_manifest_that_an_editor_changed() -> TestResult {
    let changes: [fn(&mut PackagePart); 5] = [
        |item| item.data = utf16(&String::from_utf8_lossy(&item.data)),
        |item| item.data = format!("<broken {MANIFEST_SCHEMA}").into_bytes(),
        |item| {
            let encoded = MANIFEST_NAMESPACE
                .replace('/', "&#47;")
                .replace("weavon", "&#x77;eavon");
            item.data = format!("<x a=\"{encoded}\"/>").into_bytes();
        },
        |item| item.data.extend([0xC3, 0x28]),
        |item| item.name = "/CustomXML/Item2.xml".to_owned(),
    ];
    for (number, change) in changes.into_iter().enumerate() {
        let mut parts = package()?;
        change(&mut parts[6]);
        assert!(!review_manifest_stripped(&parts)?, "change {number}");
        strip_review_manifests(&mut parts)?;
        assert!(review_manifest_stripped(&parts)?, "change {number}");
        assert_eq!(parts.len(), 6, "change {number}");
    }
    Ok(())
}

#[test]
fn the_removal_follows_relationships_out_of_the_custom_xml_folder() -> TestResult {
    let mut parts = package()?;
    parts[6].name = "word/data/m.xml".to_owned();
    let strict = MAIN_RELS
        .replace("../customXml/item2.xml", "/word/data/m.xml")
        .replace(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
            "http://purl.oclc.org/ooxml/officeDocument/relationships",
        );
    parts[2].data = utf16(&strict.replace("UTF-8", "UTF-16"));
    strip_review_manifests(&mut parts)?;
    assert!(review_manifest_stripped(&parts)?);
    let rels = text(&parts, "word/_rels/document.xml.rels")?;
    assert!(!rels.contains("m.xml") && !rels.contains("UTF-16"));
    assert!(rels.contains("../customXml/item1.xml"));
    Ok(())
}

#[test]
fn the_removal_changes_nothing_when_a_part_is_not_readable() -> TestResult {
    let mut parts = package()?;
    parts[0].data = b"<Types><Override".to_vec();
    let before = parts.clone();
    let error = strip_review_manifests(&mut parts).err().ok_or("no error")?;
    assert_eq!(error.part(), "[Content_Types].xml");
    assert_eq!(parts, before);
    Ok(())
}
