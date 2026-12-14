use weavon_archive::zip::{ArchiveLimits, ArchiveOverlay, OverlayOutput};
use weavon_core::Limits;

use super::{Entry, PNG, TRANSITIONAL, deck, names, zip};
use crate::edit::verify::package;
use crate::edit::{EditError, EditErrorKind};
use crate::pptx::PptxReader;

const SLIDE1: &str = "ppt/slides/slide1.xml";

fn written(input: &[u8], change: impl FnOnce(&mut ArchiveOverlay<'_>)) -> OverlayOutput {
    let mut overlay = ArchiveOverlay::open(input, ArchiveLimits::default()).unwrap();
    change(&mut overlay);
    overlay.write().unwrap()
}

fn check(input: &[u8], output: &OverlayOutput) -> Result<usize, EditError> {
    package(input, output, &Limits::default(), &PptxReader)
}

fn edited_slide(input: &[u8]) -> OverlayOutput {
    written(input, |overlay| {
        let slide = String::from_utf8(overlay.part(SLIDE1).unwrap().unwrap().into_owned()).unwrap();
        let slide = slide.replace("Quarterly ", "Annual ");
        overlay.replace(SLIDE1, slide.into_bytes()).unwrap();
    })
}

fn position(bytes: &[u8], what: &[u8]) -> usize {
    let found: Vec<usize> = bytes
        .windows(what.len())
        .enumerate()
        .filter(|(_, window)| *window == what)
        .map(|(at, _)| at)
        .collect();
    assert_eq!(found.len(), 1);
    found[0]
}

fn refused(result: Result<usize, EditError>) -> String {
    let error = result.unwrap_err();
    assert_eq!(error.kind(), EditErrorKind::VerifyFailed);
    assert_eq!(error.code(), "E_VERIFY_FAILED");
    error.message().to_owned()
}

#[test]
fn a_valid_output_counts_its_byte_copies() {
    let input = deck(TRANSITIONAL);
    let output = edited_slide(&input);
    assert_eq!(check(&input, &output).unwrap(), names(&input).len() - 1);
}

#[test]
fn a_changed_untouched_entry_is_refused() {
    let input = deck(TRANSITIONAL);
    let mut output = edited_slide(&input);
    let at = output
        .bytes
        .windows(PNG.len())
        .position(|window| window == PNG)
        .unwrap();
    output.bytes[at + PNG.len() - 1] ^= 0xff;
    let message = refused(check(&input, &output));
    assert!(message.contains("ppt/media/image1.png"), "{message}");
}

#[test]
fn a_changed_part_that_does_not_parse_is_refused() {
    let input = deck(TRANSITIONAL);
    let output = written(&input, |overlay| {
        overlay
            .replace(SLIDE1, b"<p:sld><unclosed></p:sld>".to_vec())
            .unwrap();
    });
    let message = refused(check(&input, &output));
    assert!(message.contains(SLIDE1), "{message}");
}

#[test]
fn entries_the_edit_did_not_name_are_refused() {
    let input = deck(TRANSITIONAL);
    let mut extra = edited_slide(&input);
    extra.added_parts.push("ppt/slides/slide9.xml".to_owned());
    refused(check(&input, &extra));

    let mut lost = written(&input, |overlay| {
        overlay.remove("ppt/media/image1.png").unwrap()
    });
    lost.removed_parts.clear();
    refused(check(&input, &lost));

    let mut junk = edited_slide(&input);
    junk.bytes = b"not a zip".to_vec();
    refused(check(&input, &junk));
}

#[test]
fn an_output_that_the_reader_cannot_read_is_refused() {
    let input = deck(TRANSITIONAL);
    let output = written(&input, |overlay| {
        overlay.remove("ppt/presentation.xml").unwrap()
    });
    refused(check(&input, &output));
}

#[test]
fn entry_names_compare_as_bytes() {
    let mut input = zip(vec![
        Entry::Stored("ppt/X.xml".to_owned(), b"<kept>KEEP</kept>".to_vec()),
        Entry::Stored("ppt/\u{FFFD}.xml".to_owned(), b"<old/>".to_vec()),
    ]);
    for _ in 0..2 {
        let at = input
            .windows(9)
            .position(|window| window == b"ppt/X.xml")
            .unwrap();
        input[at + 4] = 0x80;
    }
    let changed = "ppt/\u{FFFD}.xml";
    let mut output = written(&input, |overlay| {
        overlay.replace(changed, b"<new/>".to_vec()).unwrap();
    });
    assert_eq!(check(&input, &output).unwrap(), 1);
    let at = position(&output.bytes, b"KEEP");
    output.bytes[at] ^= 0x20;
    refused(check(&input, &output));

    let removed = written(&input, |overlay| overlay.remove(changed).unwrap());
    assert_eq!(check(&input, &removed).unwrap(), 1);
}

#[test]
fn a_changed_central_header_is_refused() {
    let input = deck(TRANSITIONAL);
    let mut output = edited_slide(&input);
    let name = b"ppt/media/image1.png";
    let central = output
        .bytes
        .windows(4 + 42 + name.len())
        .position(|window| window.starts_with(b"PK\x01\x02") && window.ends_with(name))
        .unwrap();
    output.bytes[central + 38] ^= 0x01;
    let message = refused(check(&input, &output));
    assert!(message.contains("ppt/media/image1.png"), "{message}");
}

#[test]
fn an_added_part_in_upper_case_is_checked_as_xml() {
    let input = deck(TRANSITIONAL);
    for name in ["ppt/extra.XML", "ppt/_rels/extra.xml.RELS"] {
        let output = written(&input, |overlay| {
            overlay.add(name, b"<unclosed>".to_vec()).unwrap();
        });
        let message = refused(check(&input, &output));
        assert!(message.contains(name), "{message}");
    }
}
