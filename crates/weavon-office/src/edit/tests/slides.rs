use weavon_core::locator::Part;

use super::pptx::{NOTES1, code, edit, slide_ids};
use super::{TRANSITIONAL, changed_entries, deck, names, options, page, part, patched};
use crate::edit::{PptxEdit, edit_pptx};

const PRESENTATION_RELS: &str = "ppt/_rels/presentation.xml.rels";
const SLIDE1_RELS: &str = "ppt/slides/_rels/slide1.xml.rels";

fn duplicate(slide: u32, to: u32) -> PptxEdit {
    PptxEdit::DuplicateSlide {
        slide: Part::Page { page: page(slide) },
        to: page(to),
    }
}

fn section_ids(bytes: &[u8]) -> Vec<u32> {
    part(bytes, "ppt/presentation.xml")
        .split("<p14:sldId id=\"")
        .skip(1)
        .map(|item| item[..item.find('"').unwrap()].parse().unwrap())
        .collect()
}

fn with_rel(bytes: &[u8], rels: &str, rel: &str) -> Vec<u8> {
    let text = part(bytes, rels).replace("</Relationships>", &format!("{rel}</Relationships>"));
    patched(bytes, &[(rels, Some(&text))])
}

#[test]
fn duplicate_takes_a_free_id_after_the_largest_relationship_id() {
    let input = deck(TRANSITIONAL);
    let rels =
        part(&input, PRESENTATION_RELS).replace(r#"Id="rId5""#, r#"Id="rId18446744073709551615""#);
    let input = patched(&input, &[(PRESENTATION_RELS, Some(&rels))]);
    let outcome = edit(&input, &duplicate(1, 2));
    let output = outcome.bytes();
    assert!(part(output, PRESENTATION_RELS).contains(r#"Id="rId5""#));
    assert!(part(output, "ppt/presentation.xml").contains(r#"<p:sldId id="259" r:id="rId5"/>"#));
}

#[test]
fn duplicate_keeps_the_sections_in_the_order_of_the_slides() {
    for (to, ids) in [
        (1, [259, 256, 257, 258]),
        (2, [256, 259, 257, 258]),
        (3, [256, 257, 259, 258]),
        (4, [256, 257, 258, 259]),
    ] {
        let outcome = edit(&deck(TRANSITIONAL), &duplicate(1, to));
        assert_eq!(slide_ids(outcome.bytes()), ids, "to {to}");
        assert_eq!(section_ids(outcome.bytes()), ids, "to {to}");
    }
}

#[test]
fn a_move_to_the_same_position_keeps_every_entry() {
    let input = deck(TRANSITIONAL);
    let outcome = edit(
        &input,
        &PptxEdit::MoveSlide {
            slide: Part::Page { page: page(2) },
            to: page(2),
        },
    );
    assert!(changed_entries(&input, outcome.bytes()).is_empty());
    assert!(outcome.touched_parts().is_empty());
    assert!(outcome.receipt().moves.is_empty());
}

#[test]
fn a_target_in_single_quotes_takes_an_escaped_apostrophe() {
    let input = deck(TRANSITIONAL);
    let notes = "ppt/my'notes/notesSlide1.xml";
    let slide_rels = part(&input, SLIDE1_RELS).replace(
        r#"Target="../notesSlides/notesSlide1.xml""#,
        "Target='../my&apos;notes/notesSlide1.xml'",
    );
    let types = part(&input, "[Content_Types].xml").replace(
        "/ppt/notesSlides/notesSlide1.xml",
        "/ppt/my'notes/notesSlide1.xml",
    );
    let notes_rels = part(&input, "ppt/notesSlides/_rels/notesSlide1.xml.rels");
    let input = patched(
        &input,
        &[
            (SLIDE1_RELS, Some(&slide_rels)),
            ("[Content_Types].xml", Some(&types)),
            (notes, Some(&part(&input, NOTES1))),
            ("ppt/my'notes/_rels/notesSlide1.xml.rels", Some(&notes_rels)),
            (NOTES1, None),
            ("ppt/notesSlides/_rels/notesSlide1.xml.rels", None),
        ],
    );
    let outcome = edit(&input, &duplicate(1, 2));
    let output = outcome.bytes();
    assert!(
        part(output, "ppt/slides/_rels/slide4.xml.rels")
            .contains("Target='../my&#39;notes/notesSlide2.xml'")
    );
    assert_eq!(
        part(output, "ppt/my'notes/notesSlide2.xml"),
        part(&input, notes)
    );
}

#[test]
fn a_new_part_name_differs_from_each_name_in_any_case() {
    let input = deck(TRANSITIONAL);
    let slide3 = part(&input, "ppt/slides/slide3.xml");
    for extra in ["ppt/slides/Slide4.xml", "ppt/slides/_rels/slide4.xml.rels"] {
        let text = if extra.ends_with(".rels") {
            part(&input, "ppt/slides/_rels/slide3.xml.rels")
        } else {
            slide3.clone()
        };
        let input = patched(&input, &[(extra, Some(&text))]);
        let output = edit(&input, &duplicate(3, 4)).into_bytes();
        let left = names(&output);
        assert!(
            left.iter().any(|name| name == "ppt/slides/slide5.xml"),
            "{extra}"
        );
        assert!(
            !left.iter().any(|name| name == "ppt/slides/slide4.xml"),
            "{extra}"
        );
        assert_eq!(part(&output, extra), text);
        assert!(part(&output, PRESENTATION_RELS).contains(r#"Target="slides/slide5.xml""#));
    }
}

#[test]
fn duplicate_refuses_more_parts_that_belong_to_one_slide() {
    for (kind, target) in [
        (
            "http://schemas.microsoft.com/office/2014/relationships/chartEx",
            "../charts/chartEx1.xml",
        ),
        (
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing",
            "../drawings/vmlDrawing1.vml",
        ),
        (
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/tags",
            "../tags/tag1.xml",
        ),
    ] {
        let rel = format!(r#"<Relationship Id="rId9" Type="{kind}" Target="{target}"/>"#);
        let input = with_rel(&deck(TRANSITIONAL), SLIDE1_RELS, &rel);
        assert_eq!(
            code(&input, &duplicate(1, 2)),
            "E_UNSUPPORTED_EDIT",
            "{kind}"
        );
    }
    let chart = format!(
        r#"<Relationship Id="rId9" Type="{}/chart" Target="../charts/chart1.xml"/>"#,
        TRANSITIONAL.rel
    );
    let input = with_rel(
        &deck(TRANSITIONAL),
        "ppt/notesSlides/_rels/notesSlide1.xml.rels",
        &chart,
    );
    assert_eq!(code(&input, &duplicate(1, 2)), "E_UNSUPPORTED_EDIT");
}

#[test]
fn delete_refuses_notes_that_another_part_links_to() {
    let rel = r#"<Relationship Id="rId9" Type="http://schemas.example.com/link" Target="../notesSlides/notesSlide1.xml"/>"#;
    let input = with_rel(&deck(TRANSITIONAL), "ppt/slides/_rels/slide2.xml.rels", rel);
    let delete = PptxEdit::DeleteSlide {
        slide: Part::Page { page: page(1) },
    };
    let error = edit_pptx(&input, &delete, &options()).unwrap_err();
    assert_eq!(error.code(), "E_UNSUPPORTED_EDIT");
    assert!(error.message().contains(NOTES1), "{}", error.message());
}

#[test]
fn delete_refuses_a_slide_that_a_relationship_part_in_upper_case_links_to() {
    let input = deck(TRANSITIONAL);
    let lower = "ppt/slides/_rels/slide2.xml.rels";
    let links = part(&input, lower);
    let delete = PptxEdit::DeleteSlide {
        slide: Part::Page { page: page(3) },
    };
    for name in [
        "ppt/slides/_rels/slide2.xml.RELS",
        "ppt/slides/_RELS/slide2.xml.rels",
    ] {
        let renamed = patched(&input, &[(lower, None), (name, Some(&links))]);
        let error = edit_pptx(&renamed, &delete, &options()).unwrap_err();
        assert_eq!(error.code(), "E_UNSUPPORTED_EDIT", "{name}");
        assert!(
            error.message().contains("ppt/slides/slide2.xml links to"),
            "{}",
            error.message()
        );
    }
}
