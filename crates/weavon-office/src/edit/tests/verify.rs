use weavon_archive::zip::{ArchiveLimits, ArchiveOverlay, OverlayOutput};
use weavon_core::Limits;

use super::{PNG, TRANSITIONAL, deck, names};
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
