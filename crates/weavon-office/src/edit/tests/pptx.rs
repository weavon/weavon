use std::collections::BTreeMap;

use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::locator::{BlockNo, Part};
use weavon_core::revision::{EditChange, Sha256Digest};
use weavon_core::{BinaryWriter, Context, Limits, WriterOptions};

use super::{
    PNG, STRICT, TRANSITIONAL, block, changed_entries, deck, loc, mapping, names, options, page,
    part, patched,
};
use crate::edit::{
    EditErrorKind, EditOutcome, FillMode, PptxEdit, SEGMENTATION_VERSION, TextTarget, edit_pptx,
    fill_pptx,
};

pub(super) const SLIDE1: &str = "ppt/slides/slide1.xml";
pub(super) const NOTES1: &str = "ppt/notesSlides/notesSlide1.xml";

pub(super) fn paras(bytes: &[u8], name: &str) -> Vec<String> {
    let xml = part(bytes, name);
    let mut out = Vec::new();
    let mut rest = xml.as_str();
    while let Some(at) = [rest.find("<a:p>"), rest.find("<a:p ")]
        .into_iter()
        .flatten()
        .min()
    {
        let fallback = rest.find("<mc:Fallback>");
        if let Some(skip) = fallback.filter(|&skip| skip < at) {
            let end = rest[skip..].find("</mc:Fallback>").unwrap() + skip;
            rest = &rest[end..];
            continue;
        }
        let end = rest[at..].find("</a:p>").unwrap() + at;
        let body = &rest[at..end];
        let mut text = String::new();
        let mut inner = body;
        loop {
            let t = inner.find("<a:t>");
            let br = inner.find("<a:br/>");
            match (t, br) {
                (Some(t), br) if br.is_none_or(|br| t < br) => {
                    let close = inner[t..].find("</a:t>").unwrap() + t;
                    text.push_str(&inner[t + 5..close]);
                    inner = &inner[close..];
                }
                (_, Some(br)) => {
                    text.push('\n');
                    inner = &inner[br + 7..];
                }
                _ => break,
            }
        }
        out.push(
            text.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&amp;", "&"),
        );
        rest = &rest[end..];
    }
    out
}

pub(super) fn slide_ids(bytes: &[u8]) -> Vec<u32> {
    let xml = part(bytes, "ppt/presentation.xml");
    let list = &xml[xml.find("<p:sldIdLst").unwrap()..xml.find("</p:sldIdLst>").unwrap()];
    list.split("<p:sldId id=\"")
        .skip(1)
        .map(|item| item[..item.find('"').unwrap()].parse().unwrap())
        .collect()
}

pub(super) fn set(target: Part, text: &str) -> PptxEdit {
    PptxEdit::SetText {
        target: TextTarget::Part(target),
        text: text.to_owned(),
    }
}

pub(super) fn edit(bytes: &[u8], edit: &PptxEdit) -> EditOutcome {
    edit_pptx(bytes, edit, &options()).unwrap()
}

pub(super) fn code(bytes: &[u8], edit: &PptxEdit) -> &'static str {
    edit_pptx(bytes, edit, &options()).unwrap_err().code()
}

#[test]
fn set_text_across_runs_keeps_the_first_run_and_every_other_byte() {
    for names in [TRANSITIONAL, STRICT] {
        let input = deck(names);
        let outcome = edit(&input, &set(block(1, 1), "Annual Report"));
        let output = outcome.bytes();
        assert_eq!(paras(output, SLIDE1)[0], "Annual Report");
        let old_para = r#"<a:p><a:r><a:rPr lang="en-US" b="1"/><a:t>Quarterly </a:t></a:r><a:r><a:rPr lang="en-US" i="1"/><a:t>Rep</a:t></a:r><a:r><a:rPr lang="en-US"/><a:t>ort</a:t></a:r></a:p>"#;
        let new_para =
            r#"<a:p><a:r><a:rPr lang="en-US" b="1"/><a:t>Annual Report</a:t></a:r></a:p>"#;
        assert_eq!(
            part(output, SLIDE1),
            part(&input, SLIDE1).replacen(old_para, new_para, 1)
        );
        assert_eq!(changed_entries(&input, output), [SLIDE1]);
        assert_eq!(outcome.touched_parts(), [SLIDE1]);
        assert_eq!(outcome.untouched_entries(), names_len(&input) - 1);
        let receipt = outcome.receipt();
        assert_eq!(receipt.base.digest, Sha256Digest::of(&input));
        assert_eq!(receipt.result.digest, Sha256Digest::of(output));
        assert_eq!(
            receipt.base.analysis.segmentation_version,
            SEGMENTATION_VERSION
        );
        assert!(matches!(
            receipt.changes.as_slice(),
            [EditChange::Replaced { locator, before, after }]
                if *locator == loc("deck.pptx#p1/b1")
                    && *before == Sha256Digest::of(b"Quarterly Report")
                    && *after == Sha256Digest::of(b"Annual Report")
        ));
        assert!(receipt.moves.is_empty());
    }
}

fn names_len(bytes: &[u8]) -> usize {
    names(bytes).len()
}

#[test]
fn set_text_writes_breaks_escapes_and_any_unicode_text() {
    let input = deck(TRANSITIONAL);
    let texts = [
        "Line one\nLine two",
        "<tag> & \"quoted\" 'single'",
        "季度报告 🚀 Ünïcødé עברית",
        "  padded  ",
    ];
    for text in texts {
        let outcome = edit(&input, &set(block(1, 1), text));
        assert_eq!(paras(outcome.bytes(), SLIDE1)[0], text);
    }
    let escaped = edit(&input, &set(block(1, 1), "<tag> & \"quoted\""));
    assert!(part(escaped.bytes(), SLIDE1).contains("<a:t>&lt;tag&gt; &amp; \"quoted\"</a:t>"));
    let lines = edit(&input, &set(block(1, 1), "One\nTwo"));
    assert!(part(lines.bytes(), SLIDE1).contains(
        r#"<a:r><a:rPr lang="en-US" b="1"/><a:t>One</a:t></a:r><a:br/><a:r><a:rPr lang="en-US" b="1"/><a:t>Two</a:t></a:r>"#
    ));
}

#[test]
fn set_text_on_an_empty_paragraph_takes_the_end_properties() {
    let input = deck(STRICT);
    let outcome = edit(&input, &set(block(1, 3), "Line one\nLine two"));
    let props = r#"<a:rPr lang="en-US" sz="2000" dirty="0"/>"#;
    let expected = format!(
        r#"<a:p><a:pPr/><a:r>{props}<a:t>Line one</a:t></a:r><a:br/><a:r>{props}<a:t>Line two</a:t></a:r><a:endParaRPr lang="en-US" sz="2000" dirty="0"/></a:p>"#
    );
    assert!(part(outcome.bytes(), SLIDE1).contains(&expected));
    assert_eq!(paras(outcome.bytes(), SLIDE1)[2], "Line one\nLine two");
}

#[test]
fn set_text_refuses_characters_that_xml_cannot_hold() {
    let input = deck(TRANSITIONAL);
    for text in ["carriage\rreturn", "bell\u{7}", "nul\u{0}"] {
        assert_eq!(code(&input, &set(block(1, 1), text)), "E_INVALID_VALUE");
        assert_eq!(code(&input, &set(block(1, 3), text)), "E_INVALID_VALUE");
    }
}

#[test]
fn shape_targets_select_slide_and_notes_paragraphs() {
    let input = deck(TRANSITIONAL);
    let body = PptxEdit::SetText {
        target: TextTarget::Shape {
            slide: page(1),
            shape: 3,
            paragraph: BlockNo::new(1),
            notes: false,
        },
        text: "Hi".to_owned(),
    };
    let outcome = edit(&input, &body);
    assert_eq!(paras(outcome.bytes(), SLIDE1)[1], "Hi");
    assert_eq!(outcome.receipt().changes.len(), 1);

    let notes = PptxEdit::ReplaceText {
        target: TextTarget::Shape {
            slide: page(1),
            shape: 3,
            paragraph: None,
            notes: true,
        },
        find: "Speaker".to_owned(),
        replace: "Presenter".to_owned(),
        all: false,
    };
    let outcome = edit(&input, &notes);
    assert_eq!(
        paras(outcome.bytes(), NOTES1),
        ["Presenter notes for {{name}}"]
    );
    assert_eq!(changed_entries(&input, outcome.bytes()), [NOTES1]);
    assert!(matches!(
        outcome.receipt().changes.as_slice(),
        [EditChange::Replaced { locator, .. }] if *locator == loc("deck.pptx#p1/b5")
    ));
}

#[test]
fn blocks_count_table_cells_and_skip_fallback_content() {
    let input = deck(TRANSITIONAL);
    let outcome = edit(&input, &set(block(2, 3), "New choice"));
    let slide2 = "ppt/slides/slide2.xml";
    assert_eq!(
        paras(outcome.bytes(), slide2),
        ["Cell A", "Cell B", "New choice", "Go to the end"]
    );
    assert!(part(outcome.bytes(), slide2).contains("Fallback text"));
}

#[test]
fn replace_text_counts_matches_before_it_writes() {
    let input = deck(TRANSITIONAL);
    let replace = |find: &str, all: bool| PptxEdit::ReplaceText {
        target: TextTarget::Part(Part::Page { page: page(1) }),
        find: find.to_owned(),
        replace: "&".to_owned(),
        all,
    };
    assert_eq!(code(&input, &replace("e", false)), "E_AMBIGUOUS_LOCATOR");
    assert_eq!(code(&input, &replace("absent", true)), "E_NOT_FOUND");
    assert_eq!(code(&input, &replace("", true)), "E_INVALID_VALUE");
    let outcome = edit(&input, &replace("ly Rep", false));
    assert_eq!(paras(outcome.bytes(), SLIDE1)[0], "Quarter&ort");
    let outcome = edit(&input, &replace("r", true));
    let texts = paras(outcome.bytes(), SLIDE1);
    assert_eq!(texts[0], "Qua&te&ly Repo&t");
    assert_eq!(
        paras(outcome.bytes(), NOTES1),
        ["Speake& notes fo& {{name}}"]
    );
}

#[test]
fn bad_targets_give_typed_errors() {
    let input = deck(TRANSITIONAL);
    let missing = edit_pptx(&input, &set(block(1, 9), "x"), &options()).unwrap_err();
    assert_eq!(missing.kind(), EditErrorKind::NotFound);
    assert_eq!(
        missing.to_diagnostic_entry().loc().unwrap().to_string(),
        "deck.pptx#p1/b9"
    );
    assert_eq!(code(&input, &set(block(9, 1), "x")), "E_NOT_FOUND");
    let range = loc("book.xlsx#Sheet1/A1:B2").part().clone();
    assert_eq!(code(&input, &set(range, "x")), "E_INVALID_LOCATOR");
    assert_eq!(
        code(&input, &set(Part::Page { page: page(1) }, "x")),
        "E_INVALID_LOCATOR"
    );
    let shape = |shape: u32, paragraph: Option<BlockNo>| PptxEdit::SetText {
        target: TextTarget::Shape {
            slide: page(1),
            shape,
            paragraph,
            notes: false,
        },
        text: "x".to_owned(),
    };
    assert_eq!(code(&input, &shape(99, BlockNo::new(1))), "E_NOT_FOUND");
    assert_eq!(code(&input, &shape(3, BlockNo::new(9))), "E_NOT_FOUND");
    assert_eq!(code(&input, &shape(3, None)), "E_INVALID_LOCATOR");
    let slide = PptxEdit::DeleteSlide { slide: block(1, 1) };
    assert_eq!(code(&input, &slide), "E_INVALID_LOCATOR");
}

#[test]
fn a_stale_digest_is_refused_before_any_edit() {
    let input = deck(TRANSITIONAL);
    let stale = options().expect_sha256(Sha256Digest::of(b"an older revision"));
    let error = edit_pptx(&input, &set(block(1, 1), "x"), &stale).unwrap_err();
    assert_eq!(error.code(), "E_ADDRESS_STALE");
    let entry = error.to_diagnostic_entry();
    assert_eq!(entry.diagnostic().code, "E_ADDRESS_STALE");
    assert!(entry.fix().is_some());
    assert!(error.to_string().starts_with("E_ADDRESS_STALE: "));

    let fresh = options().expect_sha256(Sha256Digest::of(&input));
    let outcome = edit_pptx(&input, &set(block(1, 1), "x"), &fresh).unwrap();
    assert_eq!(outcome.receipt().base.digest, Sha256Digest::of(&input));
}

#[test]
fn duplicate_copies_the_slide_and_its_notes_and_shares_the_rest() {
    for names in [TRANSITIONAL, STRICT] {
        let input = deck(names);
        let outcome = edit(
            &input,
            &PptxEdit::DuplicateSlide {
                slide: Part::Page { page: page(1) },
                to: page(2),
            },
        );
        let output = outcome.bytes();
        assert_eq!(slide_ids(output), [256, 259, 257, 258]);
        assert_eq!(part(output, "ppt/slides/slide4.xml"), part(&input, SLIDE1));
        assert_eq!(
            part(output, "ppt/notesSlides/notesSlide2.xml"),
            part(&input, NOTES1)
        );
        let copy_rels = part(output, "ppt/slides/_rels/slide4.xml.rels");
        assert!(copy_rels.contains(r#"Target="../notesSlides/notesSlide2.xml""#));
        assert!(copy_rels.contains(r#"Target="../media/image1.png""#));
        let notes_rels = part(output, "ppt/notesSlides/_rels/notesSlide2.xml.rels");
        assert!(notes_rels.contains(r#"Target="../slides/slide4.xml""#));
        let presentation_rels = part(output, "ppt/_rels/presentation.xml.rels");
        assert!(presentation_rels.contains(r#"Id="rId7""#));
        assert!(presentation_rels.contains(r#"Target="slides/slide4.xml""#));
        let presentation = part(output, "ppt/presentation.xml");
        assert!(presentation.contains(r#"<p:sldId id="259" r:id="rId7"/>"#));
        assert!(presentation.contains(r#"<p14:sldId id="256"/><p14:sldId id="259"/>"#));
        let types = part(output, "[Content_Types].xml");
        assert!(types.contains(r#"<Override PartName="/ppt/slides/slide4.xml""#));
        assert!(types.contains(r#"<Override PartName="/ppt/notesSlides/notesSlide2.xml""#));
        assert_eq!(
            changed_entries(&input, output),
            [
                "[Content_Types].xml",
                "ppt/_rels/presentation.xml.rels",
                "ppt/notesSlides/_rels/notesSlide2.xml.rels",
                "ppt/notesSlides/notesSlide2.xml",
                "ppt/presentation.xml",
                "ppt/slides/_rels/slide4.xml.rels",
                "ppt/slides/slide4.xml",
            ]
        );
        assert!(matches!(
            outcome.receipt().changes.as_slice(),
            [EditChange::Inserted { locator, .. }] if *locator == loc("deck.pptx#p2")
        ));
        let moves = mapping(&outcome);
        assert!(moves.contains(&("deck.pptx#p2".into(), "deck.pptx#p3".into())));
        assert!(moves.contains(&("deck.pptx#p2/b4".into(), "deck.pptx#p3/b4".into())));
        assert!(moves.contains(&("deck.pptx#p3/b1".into(), "deck.pptx#p4/b1".into())));
        assert!(!moves.iter().any(|(old, _)| old.starts_with("deck.pptx#p1")));
    }
}

#[test]
fn duplicate_refuses_parts_that_belong_to_one_slide() {
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{}/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="{}/chart" Target="../charts/chart1.xml"/></Relationships>"#,
        TRANSITIONAL.rel, TRANSITIONAL.rel
    );
    let input = patched(
        &deck(TRANSITIONAL),
        &[("ppt/slides/_rels/slide3.xml.rels", Some(&rels))],
    );
    let duplicate = PptxEdit::DuplicateSlide {
        slide: Part::Page { page: page(3) },
        to: page(4),
    };
    assert_eq!(code(&input, &duplicate), "E_UNSUPPORTED_EDIT");
    let too_far = PptxEdit::DuplicateSlide {
        slide: Part::Page { page: page(1) },
        to: page(5),
    };
    assert_eq!(code(&deck(TRANSITIONAL), &too_far), "E_INVALID_VALUE");
}

#[test]
fn delete_removes_the_slide_notes_and_every_reference() {
    let input = deck(TRANSITIONAL);
    let outcome = edit(
        &input,
        &PptxEdit::DeleteSlide {
            slide: Part::Page { page: page(1) },
        },
    );
    let output = outcome.bytes();
    assert_eq!(slide_ids(output), [257, 258]);
    let left = names(output);
    for gone in [
        SLIDE1,
        "ppt/slides/_rels/slide1.xml.rels",
        NOTES1,
        "ppt/notesSlides/_rels/notesSlide1.xml.rels",
    ] {
        assert!(!left.iter().any(|name| name == gone), "{gone}");
    }
    assert!(left.iter().any(|name| name == "ppt/media/image1.png"));
    let presentation = part(output, "ppt/presentation.xml");
    assert!(!presentation.contains(r#"r:id="rId2""#));
    assert!(presentation.contains(r#"<p:sldLst><p:sld r:id="rId4"/></p:sldLst>"#));
    assert!(presentation.contains("<p14:sldIdLst></p14:sldIdLst>"));
    assert!(!part(output, "ppt/_rels/presentation.xml.rels").contains("slides/slide1.xml"));
    let types = part(output, "[Content_Types].xml");
    assert!(!types.contains("/ppt/slides/slide1.xml"));
    assert!(!types.contains("/ppt/notesSlides/notesSlide1.xml"));
    assert_eq!(
        part(output, "ppt/slides/slide2.xml"),
        part(&input, "ppt/slides/slide2.xml")
    );
    assert!(matches!(
        outcome.receipt().changes.as_slice(),
        [EditChange::Removed { locator, .. }] if *locator == loc("deck.pptx#p1")
    ));
    let moves = mapping(&outcome);
    assert!(moves.contains(&("deck.pptx#p2".into(), "deck.pptx#p1".into())));
    assert!(moves.contains(&("deck.pptx#p3/b1".into(), "deck.pptx#p2/b1".into())));
}

#[test]
fn delete_refuses_a_slide_that_another_part_links_to() {
    let input = deck(TRANSITIONAL);
    let delete = PptxEdit::DeleteSlide {
        slide: Part::Page { page: page(3) },
    };
    let error = edit_pptx(&input, &delete, &options()).unwrap_err();
    assert_eq!(error.code(), "E_UNSUPPORTED_EDIT");
    assert!(error.message().contains("ppt/slides/slide2.xml"));
    let missing = PptxEdit::DeleteSlide {
        slide: Part::Page { page: page(4) },
    };
    assert_eq!(code(&input, &missing), "E_NOT_FOUND");
}

#[test]
fn move_reorders_the_list_and_the_sections() {
    let input = deck(STRICT);
    let outcome = edit(
        &input,
        &PptxEdit::MoveSlide {
            slide: Part::Page { page: page(3) },
            to: page(1),
        },
    );
    let output = outcome.bytes();
    assert_eq!(slide_ids(output), [258, 256, 257]);
    let presentation = part(output, "ppt/presentation.xml");
    assert!(presentation.contains(
        "<p:sldIdLst>\n  <p:sldId id=\"258\" r:id=\"rId4\"/>\n  <p:sldId id=\"256\" r:id=\"rId2\"/>\n  <p:sldId id=\"257\" r:id=\"rId3\"/>\n</p:sldIdLst>"
    ));
    assert!(presentation.contains(r#"<p14:sldId id="258"/><p14:sldId id="256"/>"#));
    assert!(presentation.contains(r#"<p14:sldIdLst><p14:sldId id="257"/></p14:sldIdLst>"#));
    assert_eq!(changed_entries(&input, output), ["ppt/presentation.xml"]);
    assert!(outcome.receipt().changes.is_empty());
    let moves = mapping(&outcome);
    assert!(moves.contains(&("deck.pptx#p3".into(), "deck.pptx#p1".into())));
    assert!(moves.contains(&("deck.pptx#p1/b5".into(), "deck.pptx#p2/b5".into())));
    assert!(moves.contains(&("deck.pptx#p2".into(), "deck.pptx#p3".into())));
    let too_far = PptxEdit::MoveSlide {
        slide: Part::Page { page: page(1) },
        to: page(4),
    };
    assert_eq!(code(&input, &too_far), "E_INVALID_VALUE");
}

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn fill_replaces_split_placeholders_and_leaves_other_slides_alone() {
    for names in [TRANSITIONAL, STRICT] {
        let input = deck(names);
        let filled = values(&[("name", "Ada & <Bob>"), ("amount", "{{name}}")]);
        let outcome = fill_pptx(&input, &filled, FillMode::Strict, &options()).unwrap();
        let output = outcome.bytes();
        let texts = paras(output, SLIDE1);
        assert_eq!(texts[1], "Hello Ada & <Bob>!");
        assert_eq!(texts[3], "Total: {{name}}");
        assert_eq!(paras(output, NOTES1), ["Speaker notes for Ada & <Bob>"]);
        assert!(part(output, SLIDE1).contains(
            r#"<a:r><a:rPr lang="en-US" sz="2400"/><a:t>Hello Ada &amp; &lt;Bob&gt;</a:t></a:r>"#
        ));
        assert_eq!(changed_entries(&input, output), [NOTES1, SLIDE1]);
        let report = outcome.fill_report().unwrap();
        assert_eq!(report.filled().get("name"), Some(&2));
        assert_eq!(report.filled().get("amount"), Some(&1));
        assert!(report.missing().is_empty());
        assert_eq!(outcome.receipt().changes.len(), 3);
    }
}

#[test]
fn fill_reports_missing_and_unused_keys() {
    let input = deck(TRANSITIONAL);
    let partial = values(&[("name", "Ada"), ("extra", "x")]);
    let error = fill_pptx(&input, &partial, FillMode::Strict, &options()).unwrap_err();
    assert_eq!(error.code(), "E_UNFILLED_PLACEHOLDER");
    assert!(error.message().contains("amount"));

    let outcome = fill_pptx(&input, &partial, FillMode::BestEffort, &options()).unwrap();
    let report = outcome.fill_report().unwrap();
    assert!(report.missing().contains("amount"));
    assert!(report.unused().contains("extra"));
    assert_eq!(paras(outcome.bytes(), SLIDE1)[3], "Total: {{ amount }}");

    let nothing = fill_pptx(&input, &values(&[]), FillMode::BestEffort, &options()).unwrap();
    assert!(changed_entries(&input, nothing.bytes()).is_empty());
}

#[test]
fn limits_refuse_large_inputs_outputs_and_archive_bombs() {
    let input = deck(TRANSITIONAL);
    let small = |change: fn(&mut Limits)| {
        let mut limits = Limits::default();
        change(&mut limits);
        options().with_limits(limits)
    };
    let edit = set(block(1, 1), "x");
    let input_limit = small(|limits| limits.max_input_size = 64);
    assert_eq!(
        edit_pptx(&input, &edit, &input_limit).unwrap_err().code(),
        "E_LIMIT"
    );
    let output_limit = small(|limits| limits.max_output_size = 64);
    assert_eq!(
        edit_pptx(&input, &edit, &output_limit).unwrap_err().code(),
        "E_LIMIT"
    );
    let padded =
        part(&input, SLIDE1).replacen("<p:cSld>", &format!("<p:cSld>{}", " ".repeat(8 << 20)), 1);
    let bomb = patched(&input, &[(SLIDE1, Some(&padded))]);
    assert!(bomb.len() < 1 << 20);
    let bomb_limit = small(|limits| limits.max_resource_size = 1 << 20);
    assert_eq!(
        edit_pptx(&bomb, &edit, &bomb_limit).unwrap_err().code(),
        "E_LIMIT"
    );
}

#[test]
fn a_file_that_is_not_a_presentation_is_a_parse_error() {
    assert_eq!(code(b"not a zip", &set(block(1, 1), "x")), "E_PARSE");
    let broken = patched(
        &deck(TRANSITIONAL),
        &[(SLIDE1, Some("<p:sld><unclosed></p:sld>"))],
    );
    assert_eq!(code(&broken, &set(block(1, 1), "x")), "E_PARSE");
    let no_presentation = patched(&deck(TRANSITIONAL), &[("ppt/presentation.xml", None)]);
    assert_eq!(code(&no_presentation, &set(block(1, 1), "x")), "E_PARSE");
}

#[test]
fn a_deck_from_the_writer_takes_edits_and_fills() {
    let doc = Pandoc {
        blocks: vec![
            Block::header(
                2,
                Attr::default(),
                vec![Inline::Str("Plan for {{team}}".into())],
            ),
            Block::Para(vec![Inline::Str("Budget {{amount}}".into())]),
            Block::header(2, Attr::default(), vec![Inline::Str("Second".into())]),
        ],
        ..Pandoc::default()
    };
    let mut context = Context::pure();
    let input = crate::pptx::PptxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    let filled = values(&[("team", "Ops"), ("amount", "€5")]);
    let outcome = fill_pptx(&input, &filled, FillMode::Strict, &options()).unwrap();
    let slide = paras(outcome.bytes(), SLIDE1);
    assert!(slide.contains(&"Plan for Ops".to_owned()), "{slide:?}");
    assert!(slide.contains(&"Budget €5".to_owned()), "{slide:?}");
    let moved = edit(
        outcome.bytes(),
        &PptxEdit::MoveSlide {
            slide: Part::Page { page: page(2) },
            to: page(1),
        },
    );
    let deleted = edit(
        moved.bytes(),
        &PptxEdit::DeleteSlide {
            slide: Part::Page { page: page(1) },
        },
    );
    assert_eq!(slide_ids(deleted.bytes()).len(), 1);
    assert_eq!(
        paras(deleted.bytes(), SLIDE1),
        paras(outcome.bytes(), SLIDE1)
    );
}

#[test]
fn media_and_theme_entries_keep_their_raw_bytes() {
    let input = deck(TRANSITIONAL);
    let outcome = edit(&input, &set(block(1, 2), "Changed"));
    let mut archive = Archive::open(outcome.bytes(), ArchiveLimits::default()).unwrap();
    assert_eq!(archive.read("ppt/media/image1.png").unwrap().unwrap(), PNG);
    assert!(!changed_entries(&input, outcome.bytes()).contains(&"ppt/theme/theme1.xml".to_owned()));
}
