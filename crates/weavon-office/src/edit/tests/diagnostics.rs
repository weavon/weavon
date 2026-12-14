use weavon_core::Limits;
use weavon_core::locator::{BlockNo, Loc, Part};
use weavon_core::revision::Sha256Digest;

use super::pptx::set;
use super::xlsx::{one, text};
use super::{TRANSITIONAL, block, deck, loc, options, page, part, patched, workbook};
use crate::edit::{
    CellTarget, CellValue, EditError, EditOptions, PptxEdit, TextTarget, XlsxEdit, edit_pptx,
    edit_xlsx,
};

const SLIDE3: &str = "ppt/slides/slide3.xml";

fn secondary(error: &EditError) -> Vec<(String, String)> {
    error
        .secondary()
        .iter()
        .map(|(loc, label)| (loc.to_string(), label.clone()))
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(loc, label)| ((*loc).to_owned(), (*label).to_owned()))
        .collect()
}

fn tight(input: &[u8]) -> Limits {
    Limits {
        max_input_size: input.len() as u64,
        max_output_size: 4 * input.len() as u64,
        ..Limits::default()
    }
}

#[test]
fn an_output_larger_than_the_input_limit_is_checked_with_the_output_limit() {
    let input = deck(TRANSITIONAL);
    let options = options().with_limits(tight(&input));
    let copy = PptxEdit::DuplicateSlide {
        slide: Part::Page { page: page(1) },
        to: page(2),
    };
    let output = edit_pptx(&input, &copy, &options).unwrap().into_bytes();
    assert!(output.len() > input.len());
    let noise: String = (0..4_000_u32)
        .map(|n| char::from(b'a' + (n.wrapping_mul(2_654_435_761) >> 27) as u8 % 26))
        .collect();
    let output = edit_pptx(&input, &set(block(1, 1), &noise), &options)
        .unwrap()
        .into_bytes();
    assert!(output.len() > input.len());

    let book = workbook(TRANSITIONAL, false);
    let options = super::xlsx::options().with_limits(tight(&book));
    let output = edit_xlsx(&book, &one("Report/A2:A2", text(&noise)), &options)
        .unwrap()
        .into_bytes();
    assert!(output.len() > book.len());
}

#[test]
fn an_ambiguous_target_names_each_candidate() {
    let input = deck(TRANSITIONAL);
    let open = PptxEdit::ReplaceText {
        target: TextTarget::Part(Part::Page { page: page(1) }),
        find: "{{".to_owned(),
        replace: "<".to_owned(),
        all: false,
    };
    let error = edit_pptx(&input, &open, &options()).unwrap_err();
    assert_eq!(error.code(), "E_AMBIGUOUS_LOCATOR");
    assert_eq!(
        secondary(&error),
        pairs(&[
            ("deck.pptx#p1/b2", "The block has 1 of the matches"),
            ("deck.pptx#p1/b4", "The block has 1 of the matches"),
            ("deck.pptx#p1/b5", "The block has 1 of the matches"),
        ])
    );

    let twin = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Twin"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>Twin</a:t></a:r></a:p></p:txBody></p:sp></p:spTree>"#;
    let slide = part(&input, SLIDE3).replace("</p:spTree>", twin);
    let twins = patched(&input, &[(SLIDE3, Some(&slide))]);
    let shape = PptxEdit::SetText {
        target: TextTarget::Shape {
            slide: page(3),
            shape: 2,
            paragraph: BlockNo::new(1),
            notes: false,
        },
        text: "x".to_owned(),
    };
    let error = edit_pptx(&twins, &shape, &options()).unwrap_err();
    assert_eq!(error.code(), "E_AMBIGUOUS_LOCATOR");
    let found: Vec<String> = secondary(&error).into_iter().map(|(loc, _)| loc).collect();
    assert_eq!(found, ["deck.pptx#p3/b1", "deck.pptx#p3/b2"]);

    let book = workbook(TRANSITIONAL, false);
    let names = part(&book, "xl/workbook.xml").replace(
        "</definedNames>",
        r#"<definedName name="Local" localSheetId="2">Report!$A$1</definedName></definedNames>"#,
    );
    let names = patched(&book, &[("xl/workbook.xml", Some(&names))]);
    let local = XlsxEdit::SetCells {
        target: CellTarget::Name("Local".to_owned()),
        values: vec![vec![CellValue::Number(1.0)]],
    };
    let error = edit_xlsx(&names, &local, &super::xlsx::options()).unwrap_err();
    assert_eq!(error.code(), "E_AMBIGUOUS_LOCATOR");
    let found: Vec<String> = secondary(&error).into_iter().map(|(loc, _)| loc).collect();
    assert_eq!(found, ["book.xlsx#Sales/A2:A2", "book.xlsx#Report/A1:A1"]);

    let sheets = part(&book, "xl/workbook.xml").replace(
        r#"<sheet name="Report" sheetId="3" r:id="rId3"/>"#,
        r#"<sheet name="Report" sheetId="3" r:id="rId3"/><sheet name="REPORT" sheetId="4" r:id="rId3"/>"#,
    );
    let sheets = patched(&book, &[("xl/workbook.xml", Some(&sheets))]);
    let error = edit_xlsx(
        &sheets,
        &one("report/A1:A1", text("z")),
        &super::xlsx::options(),
    )
    .unwrap_err();
    assert_eq!(error.code(), "E_AMBIGUOUS_LOCATOR");
    let found: Vec<String> = secondary(&error).into_iter().map(|(loc, _)| loc).collect();
    assert_eq!(found, ["book.xlsx#Report/A1:A1", "book.xlsx#REPORT/A1:A1"]);
}

#[test]
fn a_stale_digest_points_at_the_target() {
    let input = deck(TRANSITIONAL);
    let digest = Sha256Digest::of(b"an older revision");
    let stale = options().expect_sha256(digest);
    let error = edit_pptx(&input, &set(block(1, 1), "x"), &stale).unwrap_err();
    assert_eq!(error.code(), "E_ADDRESS_STALE");
    assert_eq!(error.loc(), Some(&Loc::Locator(loc("deck.pptx#p1/b1"))));

    let hashed = EditOptions::new("my#deck.pptx").expect_sha256(digest);
    let error = edit_pptx(&input, &set(block(1, 1), "x"), &hashed).unwrap_err();
    let Some(Loc::Locator(locator)) = error.loc() else {
        panic!("{:?}", error.loc());
    };
    assert_eq!(locator.path(), "my#deck.pptx");
    assert_eq!(locator.part(), &block(1, 1));
}

#[test]
fn an_output_that_fails_its_own_check_is_a_verify_failure() {
    let input = deck(TRANSITIONAL);
    let broken = patched(&input, &[(SLIDE3, Some("<p:sld><unclosed></p:sld>"))]);
    let moved = PptxEdit::MoveSlide {
        slide: Part::Page { page: page(1) },
        to: page(2),
    };
    let error = edit_pptx(&broken, &moved, &options()).unwrap_err();
    assert_eq!(error.code(), "E_VERIFY_FAILED");
}

#[test]
fn a_part_nested_past_the_depth_limit_is_a_limit_error() {
    let input = deck(TRANSITIONAL);
    let shallow = options().with_limits(Limits {
        max_nesting_depth: 4,
        ..Limits::default()
    });
    let error = edit_pptx(&input, &set(block(1, 1), "x"), &shallow).unwrap_err();
    assert_eq!(error.code(), "E_LIMIT");
}

#[test]
fn a_bad_value_for_a_defined_name_points_at_its_cells() {
    let input = workbook(TRANSITIONAL, false);
    let total = XlsxEdit::SetCells {
        target: CellTarget::Name("Total".to_owned()),
        values: vec![vec![CellValue::Number(1.0), CellValue::Number(2.0)]],
    };
    let error = edit_xlsx(&input, &total, &super::xlsx::options()).unwrap_err();
    assert_eq!(error.code(), "E_INVALID_VALUE");
    assert_eq!(
        error.loc().map(ToString::to_string).as_deref(),
        Some("book.xlsx#Data Sheet/B2:B2")
    );
}
