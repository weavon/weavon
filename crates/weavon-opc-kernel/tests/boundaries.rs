//! Packages that break a rule or a budget, and parts that stay opaque.

mod support;

use support::{read_all, with};
use weavon_opc_kernel::{
    BudgetError, Error, Fuel, Result, Session,
    opc::{Package, Target},
    xml_ns::XmlDoc,
    zip,
};

fn fuel() -> Fuel {
    Fuel::new(16 << 20, 50 << 20, 128)
}
fn session() -> Session<'static> {
    with(fuel())
}

fn read(bytes: &[u8]) -> Result<()> {
    read_all(bytes, &mut session()).map(drop)
}
fn sample() -> Result<Vec<u8>> {
    zip::write([("x", b"abc".as_slice())], &mut session())
}
#[test]
fn crc_is_computed_from_data() -> Result<()> {
    let mut bytes = sample()?;
    bytes[31] ^= 1;
    assert_eq!(read(&bytes), Err(Error::Crc));
    Ok(())
}
#[test]
fn unlisted_local_header_is_rejected() -> Result<()> {
    let mut b = sample()?;
    let local = b[..34].to_vec();
    b.splice(34..34, local);
    let end = b.len();
    b[end - 6..end - 2].copy_from_slice(&68u32.to_le_bytes());
    assert_eq!(read(&b), Err(Error::EntryRange));
    Ok(())
}
#[test]
fn case_aliases_and_traversal_are_rejected_by_reader_and_writer() -> Result<()> {
    let data = b"x".as_slice();
    let mut b = zip::write(
        [("word/Document.xml", data), ("word/bocument.xml", data)],
        &mut session(),
    )?;
    for i in 0..b.len() - 16 {
        if b[i..].starts_with(b"word/bocument.xml") {
            b[i + 5] = b'd';
        }
    }
    assert_eq!(read(&b), Err(Error::DuplicateName));
    assert_eq!(
        zip::write(
            [("word/Document.xml", data), ("word/document.xml", data)],
            &mut session()
        ),
        Err(Error::DuplicateName)
    );
    for s in [
        "../evil",
        "/evil",
        "a\\b",
        "a\0b",
        "a//b",
        "a/./b",
        "a/%2F",
        "%2e%2E/evil",
        "C:/evil",
        "a/%00",
        "a/%5c",
    ] {
        let good = "a".repeat(s.len());
        let mut b = zip::write([(good.as_str(), data)], &mut session())?;
        b[30..30 + s.len()].copy_from_slice(s.as_bytes());
        let c = 30 + s.len() + 1 + 46;
        b[c..c + s.len()].copy_from_slice(s.as_bytes());
        assert_eq!(read(&b), Err(Error::PartName), "{s:?}");
        assert_eq!(
            zip::write([(s, data)], &mut session()),
            Err(Error::PartName)
        );
    }
    Ok(())
}
#[test]
fn advertised_expansion_fails_before_inflate() -> Result<()> {
    let b = zip::write([("x", vec![0; 1 << 20].as_slice())], &mut session())?;
    assert!(b.len() < 16000);
    let mut s = with(Fuel::new(16384, 1 << 22, 16));
    assert_eq!(
        read_all(&b, &mut s).map(drop),
        Err(Error::Budget(BudgetError::BytesExhausted))
    );
    assert!(s.fuel.bytes_left() > 15000);
    Ok(())
}
#[test]
fn namespace_aliases_and_malformed_utf8_fail() {
    assert_eq!(
        XmlDoc::parse(
            br#"<r xmlns:a="urn:same" xmlns:b="urn:same" a:k="1" b:k="2"/>"#,
            &mut fuel()
        )
        .map(drop),
        Err(Error::DuplicateAttribute)
    );
    assert_eq!(
        XmlDoc::parse(b"<r>\xff</r>", &mut fuel()).map(drop),
        Err(Error::InvalidUtf8)
    );
}
const CT:&[u8]=br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
fn links(target: &str) -> String {
    format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="{target}" Type="urn:ref"/></Relationships>"#
    )
}
fn graph(a: &str, b: &str) -> Result<()> {
    let bytes = zip::write(
        [
            ("[Content_Types].xml", CT),
            ("a.xml", b"<a/>"),
            ("b.xml", b"<b/>"),
            ("_rels/a.xml.rels", a.as_bytes()),
            ("_rels/b.xml.rels", b.as_bytes()),
        ],
        &mut session(),
    )?;
    Package::open(&bytes, &mut session()).map(drop)
}
#[test]
fn cycles_and_missing_targets_open_but_duplicate_and_escaping_links_fail() {
    assert_eq!(graph(&links("b.xml"), &links("a.xml")), Ok(()));
    assert_eq!(graph(&links("b.xml"), &links("b.xml")), Ok(()));
    assert_eq!(graph(&links("b.xml"), &links("c.xml")), Ok(()));
    assert_eq!(
        graph(&links("b.xml"), &links("../b.xml")),
        Err(Error::PartName)
    );
    let dup = links("a.xml").replace(
        "</Relationships>",
        r#"<Relationship Id="rId1" Target="b.xml" Type="urn:ref"/></Relationships>"#,
    );
    assert_eq!(graph(&dup, &links("a.xml")), Err(Error::DuplicateId));
}

#[test]
fn missing_input_targets_survive_edits_but_cannot_be_added() -> Result<()> {
    let source = Some("word/document.xml");
    for target in [
        "media/image9.png",
        "../NULL",
        "null",
        "c.xml",
        "gone.rels",
        "NULL",
        "../%C3%A9.xml#p",
    ] {
        let s = &mut session();
        let xml = links(target);
        let bytes = zip::write(
            [
                ("[Content_Types].xml", CT),
                ("word/document.xml", b"<d/>"),
                ("word/_rels/document.xml.rels", xml.as_bytes()),
                ("word/b.xml", b"<b/>"),
            ],
            s,
        )?;
        let mut package = Package::open(&bytes, s)?;
        let check = |p: &Package| -> Result<()> {
            let link = p
                .relationships(source)
                .and_then(|s| s.get("rId1"))
                .ok_or(Error::Relationship)?;
            assert_eq!(link.resolved, Target::Missing);
            assert_eq!(link.target, target);
            Ok(())
        };
        check(&package)?;
        assert_eq!(
            package.add_relationship(source, "urn:ref", target, false, s),
            Err(Error::Dangling)
        );
        assert_eq!(package.write_bytes(s)?, bytes);
        assert_eq!(
            package.add_relationship(source, "urn:ref", "b.xml", false, s)?,
            "rId2"
        );
        check(&package)?;
        package.remove_part_with_links("word/b.xml", s)?;
        check(&Package::open(&package.write_bytes(s)?, s)?)?;
        let links = package
            .part("word/_rels/document.xml.rels")
            .ok_or(Error::Relationship)?;
        assert_eq!(&*links.read(s)?, xml.as_bytes());
    }
    Ok(())
}

#[test]
fn a_changed_missing_picture_is_visible_to_alignment() -> Result<()> {
    let drawing = br#"<w:drawing xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:embed="rId1"/>"#;
    let fingerprint = |target| -> Result<_> {
        let s = &mut session();
        let bytes = zip::write(
            [
                ("[Content_Types].xml", CT),
                ("word/document.xml", drawing),
                ("word/_rels/document.xml.rels", links(target).as_bytes()),
            ],
            s,
        )?;
        let p = Package::open(&bytes, s)?;
        p.part_identities("word/document.xml", s)?[0]
            .fingerprint
            .ok_or(Error::InvalidEdit)
    };
    assert_ne!(fingerprint("media/a.png")?, fingerprint("media/b.png")?);
    Ok(())
}

#[test]
fn supplying_a_missing_part_restores_the_link_until_removal() -> Result<()> {
    let s = &mut session();
    let bytes = zip::write(
        [
            ("[Content_Types].xml", CT),
            ("_rels/.rels", links("c.xml").as_bytes()),
        ],
        s,
    )?;
    let mut p = Package::open(&bytes, s)?;
    p.put_part("C.xml", "application/xml", b"<c/>", s)?;
    assert!(matches!(
        p.relationships(None)
            .and_then(|r| r.get("rId1"))
            .map(|l| &l.resolved),
        Some(Target::Internal(_))
    ));
    let removed = p
        .remove_part_with_links("c.xml", s)?
        .ok_or(Error::Dangling)?;
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].id, "rId1");
    Ok(())
}

#[test]
fn an_absent_relationship_source_is_still_an_error() -> Result<()> {
    let s = &mut session();
    let bytes = zip::write(
        [
            ("[Content_Types].xml", CT),
            ("_rels/a.xml.rels", links("b.xml").as_bytes()),
        ],
        s,
    )?;
    assert_eq!(Package::open(&bytes, s).map(drop), Err(Error::Dangling));
    Ok(())
}

#[test]
fn malformed_metadata_is_opaque_only_on_input() -> Result<()> {
    for name in [
        "customXml/item1.xml",
        "docProps/app.xml",
        "docProps/core.xml",
    ] {
        for xml in [
            b"<x>".as_slice(),
            b"<!DOCTYPE x><x/>",
            b"<x:q/>",
            b"<x>\xff</x>",
        ] {
            let s = &mut session();
            let bytes = zip::write([("[Content_Types].xml", CT), (name, xml)], s)?;
            let mut p = Package::open(&bytes, s)?;
            let content = p.part(name).ok_or(Error::Dangling)?.read(s)?;
            assert!(content.xml(&mut s.fuel).is_err());
            assert_eq!(&*content, xml);
            let ids = p.identities(s)?;
            assert_eq!(ids.len(), 1);
            assert_eq!(ids[0].kind, "package_part");
            assert!(p.put_part(name, "application/xml", b"<bad>", s).is_err());
            assert_eq!(p.write_bytes(s)?, bytes);
        }
    }
    Ok(())
}

#[test]
fn structural_xml_and_metadata_budgets_remain_strict() -> Result<()> {
    for name in [
        "word/document.xml",
        "xl/worksheets/sheet1.xml",
        "ppt/slides/slide1.xml",
        "customXml/_rels/a.xml.rels",
        "[Content_Types].xml",
    ] {
        for xml in [b"<x>".as_slice(), b"<!DOCTYPE x><x/>"] {
            let s = &mut session();
            let mut entries = vec![(name, xml)];
            if name != "[Content_Types].xml" {
                entries.push(("[Content_Types].xml", CT));
            }
            let bytes = zip::write(entries, s)?;
            assert!(
                matches!(Package::open(&bytes, s), Err(Error::Xml(_))),
                "{name}"
            );
        }
    }
    let xml = "<x>".repeat(130) + &"</x>".repeat(130);
    let bytes = zip::write(
        [
            ("[Content_Types].xml", CT),
            ("docProps/core.xml", xml.as_bytes()),
        ],
        &mut session(),
    )?;
    assert_eq!(
        Package::open(&bytes, &mut session()).map(drop),
        Err(Error::Budget(BudgetError::DepthExceeded))
    );
    Ok(())
}

#[test]
fn structural_xml_stays_strict_with_an_incorrect_content_type() -> Result<()> {
    let types = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/octet-stream"/></Types>"#;
    for name in [
        "word/document.xml",
        "xl/workbook.xml",
        "ppt/presentation.xml",
    ] {
        let s = &mut session();
        let data = zip::write(
            [("[Content_Types].xml", types.as_slice()), (name, b"<x>")],
            s,
        )?;
        assert!(
            matches!(Package::open(&data, s), Err(Error::Xml(_))),
            "{name}"
        );
        assert!(matches!(
            Package::new().put_part(name, "application/octet-stream", b"<x>", s),
            Err(Error::Xml(_))
        ));
    }
    Ok(())
}

#[test]
fn first_relationship_reserves_input_references_without_a_relationship_part() -> Result<()> {
    for attr in ["embed", "id", "link"] {
        let s = &mut session();
        let xml = format!(
            "<x xmlns:r='http://schemas.openxmlformats.org/officeDocument/2006/relationships' r:{attr}='rId&#49;'/>"
        );
        let source = "word/document.xml";
        let bytes = zip::write([("[Content_Types].xml", CT), (source, xml.as_bytes())], s)?;
        let mut p = Package::open(&bytes, s)?;
        assert!(p.relationships(Some(source)).is_none());
        assert_eq!(
            p.add_relationship(Some(source), "urn:image", "https://example.org", true, s)?,
            "rId2"
        );
    }
    Ok(())
}

#[test]
fn ordinary_parts_get_the_same_namespace_checks_as_metadata() -> Result<()> {
    let cases: &[(&[u8], Error)] = &[
        (
            br#"<x xmlns:a="u&amp;v" xmlns:b="u&#38;v" a:k="1" b:k="2"/>"#,
            Error::DuplicateAttribute,
        ),
        (
            b"<x xmlns:a='u'><a:t/></x:bad>",
            Error::Xml(weavon_base::xml::XmlError::MismatchedTag),
        ),
        (b"<x><p:q/></x>", Error::Namespace),
        (b"<x>\x80</x>", Error::InvalidUtf8),
        (b"\xff\xfe\x00\xd8", Error::InvalidUtf8),
    ];
    for &(xml, err) in cases {
        let bytes = zip::write(
            [("[Content_Types].xml", CT), ("x.xml", xml)],
            &mut session(),
        )?;
        assert_eq!(Package::open(&bytes, &mut session()).map(drop), Err(err));
    }
    Ok(())
}
#[test]
fn word_and_spreadsheet_utf16_payloads_stay_byte_exact() -> Result<()> {
    for le in [false, true] {
        let data:Vec<u8>="\u{feff}<?xml version='1.0' encoding='UTF-16'?><w:p xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'>𝄞</w:p>".encode_utf16().flat_map(|c|if le{c.to_le_bytes()}else{c.to_be_bytes()}).collect();
        let mut p = Package::new();
        p.put_part(
            "word/document.xml",
            "application/xml",
            &data,
            &mut session(),
        )?;
        let saved = p.write_bytes(&mut session())?;
        let b = Package::open(&saved, &mut session())?;
        let part = b.part("word/document.xml").ok_or(Error::Dangling)?;
        assert_eq!(&*part.read(&mut session())?, data);
        assert_eq!(b.identities(&mut session())?[0].kind, "docx_paragraph");
    }
    Ok(())
}
#[test]
fn bounded_mutations_never_unwind() -> Result<()> {
    let base = zip::write(
        [("[Content_Types].xml", CT), ("a.xml", b"<x>hello</x>")],
        &mut session(),
    )?;
    for i in 0..base.len() {
        for mask in [1, 0x80, 0xff] {
            let mut altered = base.clone();
            altered[i] ^= mask;
            let mut s = with(Fuel::new(1 << 16, 1 << 18, 16));
            let _ = Package::open(&altered, &mut s);
            assert_eq!(s.fuel.depth(), 0);
        }
    }
    Ok(())
}
