#![allow(
    clippy::expect_used,
    reason = "Invalid fixture data must stop the test"
)]
//! Gives the readers documents that try to break them.

mod common;

use common::{link, link_with, linkbase, millions, page};
use weavon_ixbrl::{Calculations, Document, Error, ErrorKind, Filing, NumberGraph};

const PAGE: &str = include_str!("data/annual.htm");
const LINKBASE: &str = include_str!("data/annual_cal.xml");

fn read_filing(text: &[u8]) -> Result<Filing, Error> {
    Filing::read(&[Document::new("a.htm", text)?])
}

fn read_linkbase(text: &[u8]) -> Result<Calculations, Error> {
    Calculations::read(&[Document::new("a_cal.xml", text)?])
}

/// The error that both readers give.
fn refusal(text: &str) -> ErrorKind {
    let filing = read_filing(text.as_bytes())
        .expect_err("invalid filing fixture")
        .kind;
    let calculations = read_linkbase(text.as_bytes())
        .expect_err("invalid filing fixture")
        .kind;
    assert_eq!(filing, calculations);
    filing
}

#[test]
fn refuses_each_document_type_definition() {
    for definition in [
        r#"<!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]>"#,
        r#"<!DOCTYPE x [<!ENTITY % e SYSTEM "http://example.com/x.dtd"> %e;]>"#,
        r#"<!DOCTYPE x SYSTEM "http://example.com/x.dtd">"#,
        r#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Strict//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd">"#,
        r#"<!DOCTYPE x [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;&a;&a;">]>"#,
        "<!DOCTYPE html [",
    ] {
        let text = format!("<?xml version=\"1.0\"?>{definition}<x>&e;</x>");
        assert_eq!(refusal(&text), ErrorKind::DocumentType, "{definition}");
    }
}

#[test]
fn accepts_only_the_plain_html_document_type() {
    let text = page(&millions("A", "1"));
    assert!(read_filing(format!("<!DOCTYPE html>{text}").as_bytes()).is_ok());
}

#[test]
fn refuses_an_entity_that_has_no_definition() {
    let text = page(&millions("A", "&laugh;"));
    let error = read_filing(text.as_bytes()).expect_err("invalid filing fixture");
    assert_eq!(error.kind, ErrorKind::UndefinedEntity("laugh".to_owned()));
}

#[test]
fn refuses_text_that_is_not_utf_8() {
    for bytes in [&b"<x>\xff</x>"[..], b"\xff\xfe<\0x\0/\0>\0"] {
        assert_eq!(
            read_filing(bytes).expect_err("invalid filing fixture").kind,
            ErrorKind::Encoding
        );
        assert_eq!(
            read_linkbase(bytes)
                .expect_err("invalid filing fixture")
                .kind,
            ErrorKind::Encoding
        );
    }
    let label = "<?xml version=\"1.0\" encoding=\"UTF-7\"?><x/>";
    assert_eq!(refusal(label), ErrorKind::Encoding);
}

#[test]
fn stops_at_a_limit_and_not_at_the_end_of_the_memory() {
    for text in [
        "<x>".repeat(1_000_000),
        format!(
            "<x{}/>",
            (0..10_000)
                .map(|index| format!(" a{index}=''"))
                .collect::<String>()
        ),
    ] {
        assert!(matches!(refusal(&text), ErrorKind::Limit(_)));
    }
}

#[test]
fn stops_at_a_product_of_locators() {
    // One arc between 2000 totals and 2000 parts names 4000000 calculations.
    let locators: String = (0..2_000)
        .map(|index| {
            format!(
                r##"<link:loc xlink:type="locator" xlink:href="x.xsd#t{index}" xlink:label="t"/>
<link:loc xlink:type="locator" xlink:href="x.xsd#p{index}" xlink:label="p"/>"##
            )
        })
        .collect();
    let arc = r#"<link:calculationArc xlink:type="arc" xlink:from="t" xlink:to="p" weight="1"/>"#;
    let text = linkbase(&[link_with("R", &(locators + arc))]);
    let error = read_linkbase(text.as_bytes()).expect_err("invalid filing fixture");
    assert!(matches!(error.kind, ErrorKind::Limit(_)));
}

#[test]
fn stops_at_a_product_of_calculations_and_contexts() {
    let parts: Vec<String> = (0..3_000).map(|index| format!("P{index}")).collect();
    let arcs: Vec<(&str, &str, &str)> = parts
        .iter()
        .map(|part| ("Total", part.as_str(), "1"))
        .collect();
    let contexts: String = (0..2_000)
        .map(|index| {
            common::context(
                &format!("c{index}"),
                common::YEAR_2025,
                &common::segment(&format!("ex:M{index}")),
            )
        })
        .collect();
    let facts: String = (0..2_000)
        .map(|index| {
            common::fact(
                "Total",
                &format!(r#"contextRef="c{index}" unitRef="usd" decimals="0""#),
                "1",
            )
        })
        .collect();
    let filing = common::read(&common::page_with(&contexts, &facts));
    let calculations = common::read_calculations(&linkbase(&[link("R", &arcs)]));
    let error = NumberGraph::check(&filing, &calculations).expect_err("invalid filing fixture");
    assert!(matches!(error.kind, ErrorKind::Limit(_)));
}

#[test]
fn refuses_a_linkbase_with_an_incomplete_arc() {
    let good = common::arc("T", "A", r#"weight="1""#);
    assert!(read_linkbase(linkbase(&[link_with("R", &good)]).as_bytes()).is_ok());
    for (from, to) in [
        (r#" weight="1""#, ""),
        (r#"weight="1""#, r#"weight="0""#),
        (r#"weight="1""#, r#"weight="one""#),
        (r#"weight="1""#, r#"weight="1" order="first""#),
        (r#"weight="1""#, r#"weight="1" priority="1.5""#),
        (r#"xlink:to="T.A.to""#, r#"xlink:to="nowhere""#),
        (r#"xlink:to="T.A.to""#, ""),
        ("#ex_A", ""),
    ] {
        let arc = good.replace(from, to);
        assert_ne!(arc, good);
        let error = read_linkbase(linkbase(&[link_with("R", &arc)]).as_bytes())
            .expect_err("invalid filing fixture");
        assert!(
            matches!(error.kind, ErrorKind::Linkbase(_)),
            "{from}: {error}"
        );
    }
}

#[test]
fn a_document_name_must_make_a_clear_locator() {
    for name in ["", "a#b", "a\nb"] {
        assert_eq!(
            Document::new(name, b"<x/>")
                .expect_err("invalid filing fixture")
                .kind,
            ErrorKind::DocumentName
        );
    }
    let twice = [
        Document::new("a", b"<x/>").expect("valid filing fixture"),
        Document::new("a", b"<x/>").expect("valid filing fixture"),
    ];
    assert_eq!(
        Filing::read(&twice)
            .expect_err("invalid filing fixture")
            .kind,
        ErrorKind::RepeatedDocument
    );
    assert_eq!(
        Filing::read(&[]).expect_err("invalid filing fixture").kind,
        ErrorKind::NoDocument
    );
}

/// Reads both documents and writes the JSON. A result or an error is good, and a
/// panic fails the test.
fn survives(filing: &[u8], calculations: &[u8]) -> bool {
    let (Ok(filing), Ok(calculations)) = (read_filing(filing), read_linkbase(calculations)) else {
        return false;
    };
    NumberGraph::check(&filing, &calculations).is_ok_and(|graph| {
        let json = graph.to_json();
        json.starts_with('{') && json.trim_end().ends_with('}')
    })
}

#[test]
fn a_truncated_document_is_an_error_and_not_a_panic() {
    for length in (0..PAGE.trim_end().len()).step_by(101) {
        assert!(read_filing(&PAGE.as_bytes()[..length]).is_err(), "{length}");
    }
    for length in (0..LINKBASE.trim_end().len()).step_by(53) {
        assert!(
            read_linkbase(&LINKBASE.as_bytes()[..length]).is_err(),
            "{length}"
        );
    }
}

#[test]
fn a_changed_document_never_causes_a_panic() {
    const BYTES: &[u8] = b"<>&;\"'=/#:-+.,0 9aZ\0\xc3\n";
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    let mut readable = 0;
    for round in 0..400 {
        let mut page = PAGE.as_bytes().to_vec();
        let mut linkbase = LINKBASE.as_bytes().to_vec();
        let document = if round % 2 == 0 {
            &mut page
        } else {
            &mut linkbase
        };
        for _ in 0..1 + round % 3 {
            let start = next(document.len());
            match next(4) {
                0 | 1 => document[start] = BYTES[next(BYTES.len())],
                2 => drop(document.drain(start..document.len().min(start + next(40)))),
                _ => {
                    let copy = document[start..document.len().min(start + next(200))].to_vec();
                    let target = next(document.len());
                    document.splice(target..target, copy);
                }
            }
        }
        readable += usize::from(survives(&page, &linkbase));
    }
    assert!(
        readable > 20,
        "only {readable} changed documents were readable"
    );
}

#[test]
fn invalid_xml_is_rejected_by_both_readers() {
    for text in [
        "<x xmlns:a='one' xmlns:a='two'/>",
        "<x>]]></x>",
        "<x><!--a--b--></x>",
        "<x>\u{ffff}</x>",
        "<x xmlns:p='http://www.w3.org/XML/1998/namespace'/>",
    ] {
        assert!(matches!(refusal(text), ErrorKind::Malformed(_)), "{text}");
    }
    assert!(read_filing(b"<x xmlns:xml='http://www.w3.org/XML/1998/namespace'/>").is_ok());
}

#[test]
fn a_context_at_the_depth_limit_uses_a_bounded_stack() {
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            let segment = format!("{}x{}", "<ex:a>".repeat(505), "</ex:a>".repeat(505));
            let context = common::context("y25", common::YEAR_2025, &segment);
            let source = common::page_with(&context, &millions("A", "1"));
            assert_eq!(
                read_filing(source.as_bytes())
                    .expect("valid filing fixture")
                    .facts()
                    .len(),
                1
            );
            let deeper = source.replacen(">x</ex:a>", "><ex:a/></ex:a>", 1);
            assert!(matches!(refusal(&deeper), ErrorKind::Limit(_)));
        })
        .expect("valid filing fixture")
        .join()
        .expect("valid filing fixture");
}

#[test]
fn malformed_links_do_not_replace_or_activate_arcs() {
    let good = common::arc("T", "A", r#"weight="1""#);
    let signed = good.replace(r#"weight="1""#, r#"weight="1" priority="-1""#);
    assert!(read_linkbase(linkbase(&[link_with("R", &signed)]).as_bytes()).is_ok());
    for content in [
        good.replace("#ex_A", "#"),
        good.replace(r#"weight="1""#, r#"weight="1" use="invalid""#),
        format!("{good}{}", link_with("Nested", &good)),
    ] {
        let source = linkbase(&[link_with("R", &content)]);
        assert!(
            matches!(
                read_linkbase(source.as_bytes()),
                Err(Error {
                    kind: ErrorKind::Linkbase(_),
                    ..
                })
            ),
            "{content}"
        );
    }
}
