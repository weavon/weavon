//! Source written for the weavon-archive 0.3.0 API still compiles and works.

use std::panic::catch_unwind;
use std::thread;

use weavon_archive::xml::{
    self, DEFAULT_MAX_DOM_BYTES, DEFAULT_MAX_DOM_NODES, XmlError, XmlLimits, XmlOptions,
};
use weavon_archive::zip::{Archive, ArchiveError, ArchiveLimits, ArchiveWriter};
use weavon_core::{CompatMode, Limits};

#[test]
fn an_xml_limits_literal_with_the_0_3_0_fields_limits_a_parse() {
    let limits = XmlLimits {
        max_depth: 8,
        max_entity_bytes: 1024,
        max_entities: 8,
        max_attr_bytes: 1024,
        max_nodes: 2,
        max_dom_bytes: DEFAULT_MAX_DOM_BYTES,
    };
    let copy = limits;
    assert_eq!(copy, limits);
    assert_eq!(
        xml::parse("<a><b/><c/></a>", &limits, XmlOptions::default()),
        Err(XmlError::DomBudget)
    );
    let roomy = XmlLimits {
        max_nodes: DEFAULT_MAX_DOM_NODES,
        ..limits
    };
    assert!(xml::parse("<a><b/><c/></a>", &roomy, XmlOptions::default()).is_ok());
}

#[test]
fn xml_limits_from_0_3_0_limits_keep_the_xml_memory_of_the_limits() {
    let restricted = XmlLimits::from_limits(&Limits::restricted());
    let default = XmlLimits::from_limits(&Limits::default());
    assert!(restricted.max_dom_bytes < default.max_dom_bytes);
    assert_eq!(default, XmlLimits::default());
}

#[test]
fn an_xml_error_match_with_the_0_3_0_variants_is_exhaustive() {
    let error = xml::parse(
        r#"<!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/hosts">]><r>&x;</r>"#,
        &XmlLimits::default(),
        XmlOptions::default(),
    )
    .err();
    let name = match error {
        Some(XmlError::UnknownEntity { name, .. }) => name,
        Some(
            XmlError::Syntax { .. }
            | XmlError::Depth(_)
            | XmlError::EntityBudget
            | XmlError::DomBudget
            | XmlError::NotUtf8 { .. },
        )
        | None => unreachable!("{error:?}"),
    };
    assert_eq!(name.as_str(), "x");
}

#[test]
fn an_archive_error_match_with_the_0_3_0_variants_is_exhaustive() {
    let mut compound = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
    compound.resize(1024, 0);
    let error = Archive::open(&compound, ArchiveLimits::default()).err();
    let message = match &error {
        Some(error @ ArchiveError::NoCentralDirectory) => error.to_string(),
        Some(
            ArchiveError::InputTooLarge { .. }
            | ArchiveError::NotEnoughBytes
            | ArchiveError::TooManyEntries { .. }
            | ArchiveError::DuplicateNames
            | ArchiveError::EntryTooLarge { .. }
            | ArchiveError::TotalTooLarge { .. }
            | ArchiveError::CompressionRatioExceeded { .. }
            | ArchiveError::Corrupt { .. }
            | ArchiveError::Write { .. },
        )
        | None => unreachable!("{error:?}"),
    };
    let native = Archive::open_in_mode(&compound, ArchiveLimits::default(), CompatMode::Native)
        .err()
        .and_then(|error| error.native_refusal("DOCX", CompatMode::Native));
    assert!(native.is_some(), "the cause stays in native mode");
    assert_eq!(message, "Did not find end of central directory signature");
}

#[test]
fn the_archive_types_cross_a_thread_and_a_panic_boundary_as_in_0_3_0() {
    let mut writer = ArchiveWriter::new();
    writer.write_deflated("a", b"text").expect("one entry");
    let bytes = thread::spawn(move || catch_unwind(move || writer.finish()))
        .join()
        .expect("no panic in the thread")
        .expect("no panic in the closure")
        .expect("a full archive");
    let archive = Archive::open_in_mode(&bytes, ArchiveLimits::default(), CompatMode::Native)
        .expect("a valid archive");
    let count = || archive.entry_names().len();
    let found = thread::scope(|scope| scope.spawn(|| catch_unwind(count)).join());
    let found = found.expect("no panic in the thread");
    assert_eq!(found.expect("no panic in the closure"), 1);
}
