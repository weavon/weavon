//! Text, formats, links, notes and pictures, also from a hostile source.

use crate::common::*;
use weavon_scene_docx::units::{Color, Emu, Rgb};
use weavon_scene_docx::*;

const HOSTILE: &str =
    "</w:t></w:r><w:r>&amp; <!-- \" ' ]]> <![CDATA[ &#0; {{\u{FFFD}}} \u{1F600} \u{202E}";

#[test]
fn text_from_the_document_stays_text() {
    let mut scene = sample();
    scene.sections[0].blocks.push(body(HOSTILE));
    scene.comments[0].author = HOSTILE.to_owned();
    scene.sections[0].blocks.push(paragraph(vec![Inline::Link {
        target: LinkTarget::Url(format!("https://example.org/{HOSTILE}")),
        content: vec![Inline::text("link")],
    }]));
    scene.sections[0]
        .blocks
        .push(paragraph(vec![Inline::Field(Field {
            instruction: format!("QUOTE \"{HOSTILE}\""),
            result: vec![],
        })]));
    let mut style = Style::new("a\"b<c", HOSTILE, StyleKind::PARAGRAPH);
    style.run.font = Some(HOSTILE.to_owned());
    scene.styles.styles.push(style);
    let package = package(&scene);
    for (name, bytes) in package.files() {
        if name.ends_with(".xml") || name.ends_with(".rels") {
            Xml::parse(&bytes);
        }
    }
    assert!(
        parsed(&package, "word/document.xml")
            .words()
            .contains(HOSTILE)
    );
    let raw = std::str::from_utf8(package.part("word/comments.xml").unwrap()).unwrap();
    assert!(raw.contains("&quot; &apos; ]]&gt;"));
    let comments = parsed(&package, "word/comments.xml");
    assert_eq!(comments.all("w:comment")[0].attribute("w:author"), HOSTILE);
    let styles = parsed(&package, "word/styles.xml");
    assert_eq!(styles.all("w:name").last().unwrap().val(), HOSTILE);
}

#[test]
fn characters_that_xml_does_not_permit_are_not_in_the_file() {
    let controls: String = (0..0x20_u32).filter_map(char::from_u32).collect();
    let bad = format!("a{controls}b\u{7F}\u{85}c\u{FFFE}\u{FFFF}d");
    let mut scene = sample();
    scene.sections[0].blocks.push(body(&bad));
    scene.comments[0].author = bad.clone();
    scene.comments[0].initials = Some(bad.clone());
    scene.sections[1]
        .blocks
        .push(paragraph(vec![Inline::Bookmark {
            name: bad.clone(),
            content: vec![],
        }]));
    // The parser of the tests refuses each character that XML 1.0 forbids.
    let package = package(&scene);
    for (name, bytes) in package.files() {
        if name.ends_with(".xml") {
            Xml::parse(&bytes);
        }
    }
    let words = parsed(&package, "word/document.xml").words();
    assert!(
        words.contains("ab\u{7F}\u{85}cd"),
        "the other characters stay"
    );
}

#[test]
fn a_tab_and_a_line_feed_become_the_elements_of_word() {
    let document = document(&scene(vec![body("a\tb\nc\r\nd  e ")]));
    let run = document.all("w:r")[0];
    assert_eq!(
        run.names(),
        ["w:t", "w:tab", "w:t", "w:br", "w:t", "w:br", "w:t"]
    );
    assert_eq!(run.words(), "abcd  e ");
    assert!(
        run.all("w:t")
            .iter()
            .all(|text| text.attribute("xml:space") == "preserve")
    );
}

#[test]
fn each_direct_format_is_in_the_file() {
    let document = document(&sample());
    let paragraphs = document.all("w:p");
    let paragraph = paragraphs
        .iter()
        .find(|paragraph| paragraph.has("w:pBdr"))
        .unwrap();
    let props = paragraph.at("w:pPr");
    for (path, attribute, value) in [
        ("w:pageBreakBefore", "w:val", "0"),
        ("w:widowControl", "w:val", "0"),
        ("w:pBdr/w:left", "w:sz", "24"),
        ("w:shd", "w:fill", "EEEEEE"),
        ("w:tabs/w:tab", "w:leader", "dot"),
        ("w:spacing", "w:beforeLines", "50"),
        ("w:spacing", "w:line", "300"),
        ("w:spacing", "w:lineRule", "exact"),
        ("w:ind", "w:hanging", "180"),
        ("w:jc", "w:val", "both"),
        ("w:outlineLvl", "w:val", "9"),
    ] {
        assert_eq!(props.at(path).attribute(attribute), value, "{path}");
    }
    assert!(props.child("w:keepNext").is_some() && props.child("w:keepLines").is_some());
    let props = paragraph.at("w:r/w:rPr");
    for (path, attribute, value) in [
        ("w:rFonts", "w:hAnsi", "Arial"),
        ("w:color", "w:val", "C00000"),
        ("w:spacing", "w:val", "-10"),
        ("w:sz", "w:val", "21"),
        ("w:highlight", "w:val", "yellow"),
        ("w:u", "w:val", "single"),
        ("w:vertAlign", "w:val", "subscript"),
        ("w:lang", "w:val", "de-DE"),
    ] {
        assert_eq!(props.at(path).attribute(attribute), value, "{path}");
    }
    assert!(props.child("w:dstrike").is_some());
}

#[test]
fn a_link_goes_to_its_address_or_its_bookmark() {
    let package = package(&sample());
    let document = parsed(&package, "word/document.xml");
    let links = document.all("w:hyperlink");
    let id = links[0].attribute("r:id");
    let relationships = parsed(&package, "word/_rels/document.xml.rels");
    let target = relationships
        .children
        .iter()
        .find(|node| node.attribute("Id") == id)
        .unwrap();
    assert_eq!(target.attribute("Target"), "https://example.org/?a=1&b=2");
    assert_eq!(target.attribute("TargetMode"), "External");
    let bookmark = document.all("w:bookmarkStart")[0];
    assert_eq!(links[1].attribute("w:anchor"), bookmark.attribute("w:name"));
    assert_eq!(links[0].at("w:r/w:rPr/w:rStyle").val(), "Hyperlink");
}

#[test]
fn bookmark_names_that_word_refuses_change_with_their_links() {
    let name = "1 a name with spaces, that is much longer than the forty characters of Word";
    let document = document(&scene(vec![paragraph(vec![
        Inline::Bookmark {
            name: name.to_owned(),
            content: vec![Inline::text("a")],
        },
        Inline::Link {
            target: LinkTarget::Bookmark(name.to_owned()),
            content: vec![Inline::text("b")],
        },
    ])]));
    let new = document.all("w:bookmarkStart")[0].attribute("w:name");
    assert!(new.len() <= 40 && new.starts_with(|c: char| c.is_alphabetic() || c == '_'));
    assert!(!new.contains(' '));
    assert_eq!(document.all("w:hyperlink")[0].attribute("w:anchor"), new);
}

#[test]
fn notes_have_the_numbers_of_their_marks() {
    let package = package(&sample());
    let document = parsed(&package, "word/document.xml");
    for (mark, file, element, words) in [
        (
            "w:footnoteReference",
            "word/footnotes.xml",
            "w:footnote",
            "A footnote.It goes on.",
        ),
        (
            "w:endnoteReference",
            "word/endnotes.xml",
            "w:endnote",
            "An endnote.",
        ),
    ] {
        let id = document.all(mark)[0].attribute("w:id");
        let notes = parsed(&package, file);
        let ids: Vec<&str> = notes
            .all(element)
            .iter()
            .map(|note| note.attribute("w:id"))
            .collect();
        assert_eq!(
            ids,
            ["-1", "0", "1"],
            "the two lines above the notes come first"
        );
        let note = notes
            .all(element)
            .into_iter()
            .find(|note| note.attribute("w:id") == id)
            .unwrap();
        assert_eq!(note.words().trim(), words);
    }
}

#[test]
fn the_mark_of_a_note_is_raised_with_no_style_for_it() {
    let mut scene = sample();
    scene
        .styles
        .styles
        .retain(|style| !style.name.contains("reference"));
    let document = document(&scene);
    let runs = document.all("w:r");
    let mark = runs
        .iter()
        .find(|run| run.child("w:footnoteReference").is_some())
        .unwrap();
    assert_eq!(mark.at("w:rPr/w:vertAlign").val(), "superscript");
}

#[test]
fn a_picture_has_its_size_its_text_and_its_file() {
    let package = package(&sample());
    let document = parsed(&package, "word/document.xml");
    let inline = document.all("wp:inline")[0];
    assert_eq!(inline.at("wp:extent").attribute("cx"), "914400");
    assert_eq!(
        inline.at("wp:docPr").attribute("descr"),
        "A \"small\" picture"
    );
    assert_eq!(document.all("wp:anchor").len(), 1);
    let ids: Vec<&str> = document
        .all("wp:docPr")
        .iter()
        .map(|node| node.attribute("id"))
        .collect();
    assert_ne!(ids[0], ids[1]);
    assert_eq!(package.part("word/media/image1.png"), Some(PNG));
}

#[test]
fn indexes_that_go_nowhere_lose_only_themselves() {
    let list = ListRef {
        list: ListIx(9),
        level: units::ListLevel::MAX,
    };
    let document = document(&scene(vec![Block::Paragraph(Paragraph {
        list: Some(list),
        style: Some(StyleId::new("Missing")),
        content: vec![
            Inline::text("before "),
            Inline::Note(7),
            Inline::Picture(Picture {
                media: MediaIx(7),
                width: Emu::new(1),
                height: Emu::new(1),
                description: String::new(),
                placement: Placement::Inline,
            }),
            Inline::Commented {
                comment: 7,
                content: vec![Inline::text("after")],
            },
        ],
        ..Paragraph::default()
    })]));
    assert_eq!(document.words(), "before after");
    for name in [
        "w:footnoteReference",
        "w:drawing",
        "w:commentReference",
        "w:numPr",
        "w:pStyle",
    ] {
        assert!(!document.has(name), "{name}");
    }
}

#[test]
fn an_equation_is_copied_only_when_it_is_an_equation() {
    let good = "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>";
    let math = Omml::new(good).unwrap();
    let document = document(&scene(vec![paragraph(vec![Inline::Math(math)])]));
    assert_eq!(document.all("m:oMath").len(), 1);
    for bad in [
        "",
        "x",
        "<m:oMath>",
        "<w:p/>",
        "<m:oMath/><w:p/>",
        "<m:oMath><m:r>&nbsp;</m:r></m:oMath>",
        "<!DOCTYPE a><m:oMath/>",
        "<m:oMath r:id=\"rId1\"/>",
        "</m:oMath><m:oMath>",
    ] {
        assert!(Omml::new(bad).is_err(), "{bad}");
    }
}

#[test]
fn links_and_tables_can_be_deep_but_not_without_an_end() {
    let nest = |depth: usize| {
        let mut content = vec![Inline::text("x")];
        for at in 0..depth {
            content = vec![Inline::Bookmark {
                name: format!("b{at}"),
                content,
            }];
        }
        let scene = scene(vec![paragraph(content)]);
        let Route::Scene(job) = route(WriteMode::NativeScene, Some(&scene), false) else {
            panic!("the native mode writes a scene");
        };
        job.write(&EmitOptions::default())
            .map(|package| package.files().len())
    };
    assert!(nest(60).is_ok());
    assert!(matches!(nest(200), Err(EmitError::NestedTooDeep { .. })));
}

#[test]
fn numbers_out_of_range_go_to_the_nearest_value_of_word() {
    assert_eq!(units::HalfPoints::new(0).get(), 2);
    assert_eq!(units::HalfPoints::new(u16::MAX).get(), 3276);
    assert_eq!(units::Twips::new(u32::MAX).get(), 31_680);
    assert_eq!(units::SignedTwips::new(i32::MIN).get(), -31_680);
    assert_eq!(units::HeadingLevel::new(0).get(), 1);
    assert_eq!(units::ListLevel::new(200).get(), 8);
    assert_eq!(PageSize::new(0, u32::MAX), PageSize::new(144, 31_680));
    assert_eq!(
        Color::parse("1f3864"),
        Some(Color::Rgb(Rgb(0x1F, 0x38, 0x64)))
    );
    assert_eq!(Color::parse("+f3864"), None);
    assert_eq!(units::ParaId::new(0), None);
    assert_eq!(units::ParaId::new(0x8000_0000), None);
}

#[test]
fn missing_or_mismatched_media_keeps_the_description_only() {
    let mut input = scene(vec![]);
    for bytes in [vec![], b"GIF89a".to_vec()] {
        let media = input.add_media(Media {
            format: ImageFormat::Png,
            bytes,
        });
        input.sections[0]
            .blocks
            .push(paragraph(vec![Inline::Picture(Picture {
                media,
                width: Emu::MIN,
                height: Emu::MAX,
                description: "logo".into(),
                placement: Placement::Inline,
            })]));
    }
    input.add_media(Media {
        format: ImageFormat::Png,
        bytes: PNG.to_vec(),
    });
    let doc = package(&input);
    assert_eq!(parsed(&doc, "word/document.xml").words(), "logologo");
    assert!(
        !doc.parts()
            .iter()
            .any(|p| p.name.starts_with("word/media/"))
    );
    assert!(
        !parsed(&doc, "word/_rels/document.xml.rels")
            .children
            .iter()
            .any(|r| r.attribute("Type").ends_with("/image"))
    );
}

#[test]
fn embedded_xml_rejects_malformed_markup() {
    for xml in [
        "<m:oMath></m:oMath\u{b}>",
        "<m:oMath :x='1'/>",
        "<m:oMath xmlns:z=''/>",
        "<m:oMath xmlns:xml='urn:bogus'/>",
        "<m:oMath xmlns:z='urn:x' xmlns:y='urn:x' z:a='1' y:a='2'/>",
        "<?xml?><m:oMath/>",
        "<m:oMath><?1?></m:oMath>",
        "<m:oMath>&#0;</m:oMath>",
    ] {
        assert!(Omml::new(xml).is_err(), "{xml:?}");
    }
    for decl in [
        "<?xml ?>",
        "<?xml version='1.0' encoding='UTF-16'?>",
        "<?XML?>",
    ] {
        let xml = format!(
            r#"{decl}<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#
        );
        assert!(ThemePart::new(xml).is_err(), "{decl}");
    }
}

#[test]
fn bookmark_links_are_unambiguous_and_missing_targets_keep_the_text() {
    let bookmark = |name: &str| Inline::Bookmark {
        name: name.into(),
        content: vec![Inline::text("x")],
    };
    let link = |name: &str| Inline::Link {
        target: LinkTarget::Bookmark(name.into()),
        content: vec![Inline::text("y")],
    };
    let doc = document(&scene(vec![paragraph(vec![
        link("A"),
        link("a"),
        bookmark("a"),
        bookmark("A"),
        bookmark("A"),
        link("missing"),
    ])]));
    let anchors = doc.all("w:hyperlink");
    assert_eq!(doc.words(), "yyxxxy");
    assert_eq!(anchors.len(), 2);
    let starts = doc.all("w:bookmarkStart");
    assert_eq!(starts.len(), 2);
    assert!(
        !starts[0]
            .attribute("w:name")
            .eq_ignore_ascii_case(starts[1].attribute("w:name"))
    );
    assert_eq!(
        starts[0].attribute("w:name"),
        anchors[1].attribute("w:anchor")
    );
    assert_eq!(
        starts[1].attribute("w:name"),
        anchors[0].attribute("w:anchor")
    );
}

#[test]
fn comment_dates_reject_nonexistent_days_and_invalid_time_zones() {
    let mut doc = sample();
    for invalid in [
        "2025-02-29T01:02:03Z",
        "2024-04-31T01:02:03Z",
        "2024-02-29T01:02:03+14:01",
        "2024-02-29T01:02:03-00:60",
    ] {
        doc.comments[0].date = Some(invalid.into());
        assert!(
            !part(&doc, "word/comments.xml").all("w:comment")[0]
                .attributes
                .contains_key("w:date"),
            "{invalid}"
        );
    }
    doc.comments[0].date = Some("2024-02-29T11:12:13.5+14:00".into());
    assert_eq!(
        part(&doc, "word/comments.xml").all("w:comment")[0].attribute("w:date"),
        "2024-02-29T11:12:13.5+14:00"
    );
}

#[test]
fn each_note_mark_has_its_own_note_and_local_image_relationship() {
    let mut doc = scene(vec![paragraph(vec![Inline::Note(0), Inline::Note(0)])]);
    let media = doc.add_media(Media {
        format: ImageFormat::Png,
        bytes: PNG.to_vec(),
    });
    let picture = Inline::Picture(Picture {
        media,
        width: Emu::MIN,
        height: Emu::new(u32::MAX),
        description: "icon".into(),
        placement: Placement::Inline,
    });
    doc.notes.push(Note {
        kind: NoteKind::Footnote,
        blocks: vec![paragraph(vec![picture.clone(), Inline::Note(0)])],
    });
    doc.sections[0].props.footers.default = Some(vec![paragraph(vec![picture, Inline::Note(0)])]);
    let doc = package(&doc);
    let notes = parsed(&doc, "word/footnotes.xml");
    assert_eq!(
        notes
            .all("w:footnote")
            .iter()
            .map(|n| n.attribute("w:id"))
            .collect::<Vec<_>>(),
        ["-1", "0", "1", "2"]
    );
    for story in ["footer1", "footnotes"] {
        let xml = parsed(&doc, &format!("word/{story}.xml"));
        assert!(!xml.has("w:footnoteReference"));
        let rels = parsed(&doc, &format!("word/_rels/{story}.xml.rels"));
        assert_eq!(rels.children.len(), 1);
        let count = if story == "footer1" { 1 } else { 2 };
        for element in ["a:blip", "wp:extent", "a:ext"] {
            assert_eq!(xml.all(element).len(), count);
        }
        for blip in xml.all("a:blip") {
            assert_eq!(blip.attribute("r:embed"), rels.children[0].attribute("Id"));
        }
        for extent in xml.all("wp:extent").into_iter().chain(xml.all("a:ext")) {
            assert_eq!(extent.attribute("cx"), "1");
            assert_eq!(extent.attribute("cy"), "20116800");
        }
    }
}

#[test]
fn a_link_to_an_unused_note_has_no_anchor() {
    let mut doc = scene(vec![paragraph(vec![Inline::Link {
        target: LinkTarget::Bookmark("unused".into()),
        content: vec![Inline::text("visible")],
    }])]);
    doc.notes.push(Note {
        kind: NoteKind::Footnote,
        blocks: vec![paragraph(vec![Inline::Bookmark {
            name: "unused".into(),
            content: vec![],
        }])],
    });
    let xml = document(&doc);
    assert_eq!(xml.words(), "visible");
    assert!(!xml.has("w:hyperlink"));
}

#[test]
fn only_xml_whitespace_produces_breaks_and_tabs() {
    let text: String = (0..32).filter_map(char::from_u32).collect();
    let xml = document(&scene(vec![body(&text)]));
    assert_eq!(xml.all("w:br").len(), 2);
    assert_eq!(xml.all("w:tab").len(), 1);
}

#[test]
fn embedded_xml_rejects_all_forbidden_controls_even_in_tags() {
    for value in (0..32)
        .filter(|n| !matches!(n, 9 | 10 | 13))
        .chain([0xfffe, 0xffff])
    {
        let c = char::from_u32(value).unwrap();
        for xml in [
            format!("<m:oMath>{c}</m:oMath>"),
            format!("<m:oMath></m:oMath{c}>"),
            format!("<m:oMath a='&#{value};'/>"),
        ] {
            assert!(Omml::new(&xml).is_err(), "{xml:?}");
        }
    }
}

#[test]
fn a_forward_link_can_target_a_bookmark_in_a_note() {
    let mut doc = scene(vec![paragraph(vec![
        Inline::Link {
            target: LinkTarget::Bookmark("in-note".into()),
            content: vec![Inline::text("note")],
        },
        Inline::Note(0),
    ])]);
    doc.notes.push(Note {
        kind: NoteKind::Footnote,
        blocks: vec![paragraph(vec![Inline::Bookmark {
            name: "in-note".into(),
            content: vec![Inline::text("target")],
        }])],
    });
    let doc = package(&doc);
    let text = parsed(&doc, "word/document.xml");
    let footnotes = parsed(&doc, "word/footnotes.xml");
    assert_eq!(
        text.all("w:hyperlink")[0].attribute("w:anchor"),
        footnotes.all("w:bookmarkStart")[0].attribute("w:name")
    );
}

#[test]
fn raw_xml_names_follow_xml_name_rules() {
    assert!(Omml::new("<m:oMath m:x²='1'/>").is_err());
    assert!(Omml::new("<m:oMath m:e\u{301}='1'/>").is_ok());
}
