//! `--like`: lists, tables, pictures, headers and files that are not usual.

use weavon_scene_docx::units::*;
use weavon_scene_docx::*;

use crate::common::*;
use crate::reference::*;

#[test]
fn lists_take_the_marks_and_indents_of_the_reference() {
    let mut document = scene(vec![]);
    let bullets = document.add_list(ListDef::bullets());
    let numbers = document.add_list(ListDef::numbered(NumberFormat::Decimal, "", "."));
    let letters = document.add_list(ListDef::numbered(NumberFormat::UpperLetter, "(", ")"));
    let continued = Block::Paragraph(Paragraph {
        props: ParaProps {
            indent_start: Some(SignedTwips::new(720)),
            ..ParaProps::default()
        },
        ..Paragraph::text(Role::ListItem, "more of one")
    });
    document.sections[0].blocks = vec![
        item(bullets, 0, "one"),
        continued,
        item(numbers, 0, "two"),
        item(letters, 0, "three"),
    ];
    let scene = applied(&with_lists().profile(), document);
    let marks = |list: usize| {
        let level = &scene.list_defs[scene.lists[list].def as usize].levels[0];
        (
            level.text.as_str(),
            level.format,
            level.para.indent_start.unwrap().get(),
        )
    };
    assert_eq!(marks(0), ("\u{2013}", NumberFormat::Bullet, 300));
    assert_eq!(marks(1), ("%1)", NumberFormat::LowerLetter, 300));
    assert_eq!(
        marks(2),
        ("(%1)", NumberFormat::UpperLetter, 300),
        "a person can refer to (A)"
    );
    let Block::Paragraph(continued) = &scene.sections[0].blocks[1] else {
        panic!("the second block is a paragraph");
    };
    assert_eq!(continued.props.indent_start, Some(SignedTwips::new(300)));
}

#[test]
fn headings_take_the_numbers_of_the_reference() {
    let scene = applied(&with_lists().profile(), sample());
    let list = |level| {
        let style = scene
            .styles
            .role(Role::Heading(HeadingLevel::new(level)))
            .unwrap();
        let StyleKind::Paragraph { list } = style.kind else {
            panic!("a heading has a paragraph style");
        };
        list.unwrap()
    };
    assert_eq!(list(1).level, ListLevel::new(0));
    assert_eq!(
        (list(2).list, list(2).level),
        (list(1).list, ListLevel::new(1)),
        "the level names the style"
    );
    assert_eq!(
        (list(3).list, list(3).level),
        (list(1).list, ListLevel::new(2)),
        "a new heading gets its level"
    );
    let numbering = part(&scene, "word/numbering.xml");
    let linked: Vec<&str> = numbering
        .all("w:pStyle")
        .iter()
        .map(|style| style.val())
        .collect();
    assert_eq!(linked, ["Titre1", "Titre2", "Heading3"]);
}

#[test]
fn tables_take_the_borders_and_the_header_row_of_the_reference() {
    let scene = applied(&with_table().profile(), sample());
    let id = scene.styles.table.clone().unwrap();
    let StyleKind::Table(table) = &scene.styles.get(&id).unwrap().kind else {
        panic!("the style of tables is a table style");
    };
    let fill = |part| table.parts[&part].cell.shading.unwrap().to_string();
    assert_eq!(fill(TablePart::FirstRow), "8A1538");
    assert_eq!(fill(TablePart::OddRows), "FFFFFF");
    assert_eq!(fill(TablePart::EvenRows), "F2F2F2");
    assert!(matches!(table.table.borders.top, Some(Border::Line { .. })));

    let document = document(&scene);
    let table = document.all("w:tbl")[0];
    assert_eq!(table.at("w:tblPr/w:tblStyle").val(), id.as_str());
    let rows = table.all("w:tr");
    let run_of = |row: &Xml| {
        let id = StyleId::new(row.all("w:pStyle")[0].val());
        scene.styles.resolve(scene.styles.get(&id)).1
    };
    let white = Some(Color::Rgb(Rgb(0xFF, 0xFF, 0xFF)));
    assert_eq!(
        (run_of(rows[0]).color, run_of(rows[0]).bold),
        (white, Some(true))
    );
    assert_eq!(run_of(rows[1]).size, Some(HalfPoints::new(18)));
    assert_ne!(run_of(rows[1]).color, white);
    assert!(
        !document.has("w:tcBorders"),
        "the direct formats of the old look are gone"
    );
}

#[test]
fn pictures_and_columns_fit_the_new_page() {
    let mut reference = styled();
    reference.body = reference
        .body
        .replace(r#"w:right="1000""#, r#"w:right="5000""#);
    let mut table = table(vec![row(vec![cell("a"), cell("b")])], 0);
    table.grid = Grid::Widths(vec![Twips::new(4680); 2]);
    let mut target = sample();
    target.sections.truncate(1);
    let picture = Picture {
        media: MediaIx(0),
        width: Emu::new(5_943_600),
        height: Emu::new(2_971_800),
        description: String::new(),
        placement: Placement::Inline,
    };
    target.sections[0].blocks = vec![
        Block::Table(table),
        paragraph(vec![Inline::Picture(picture)]),
    ];
    let scene = applied(&reference.profile(), target);
    let width = scene.sections[0].props.text_width();
    assert_eq!(width, Twips::new(11_906 - 5000 - 1002));
    let document = document(&scene);
    assert_eq!(document.all("w:tblW")[0].attribute("w:w"), "5904");
    let extent = document.all("wp:extent")[0];
    let side = |name| extent.attribute(name).parse::<u32>().unwrap();
    assert_eq!(side("cx"), 5904 * 635);
    assert_eq!(side("cy"), 5904 * 635 / 2);
}

#[test]
fn a_header_keeps_its_picture_and_loses_what_belongs_to_the_reference() {
    let picture = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="900" cy="800"/><wp:docPr id="1" name="x" descr="Logo"/><a:graphic><a:graphicData uri="u"><pic:pic><pic:blipFill><a:blip r:embed="rId1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let field = |name: &str| {
        format!(
            r#"<w:p><w:fldSimple w:instr=" {name} "><w:r><w:t>SECRET</w:t></w:r></w:fldSimple></w:p>"#
        )
    };
    let bound = r#"<w:sdt><w:sdtPr><w:dataBinding w:xpath="/ns1:coreProperties[1]/ns0:title[1]"/></w:sdtPr><w:sdtContent><w:r><w:t>SECRET</w:t></w:r></w:sdtContent></w:sdt>"#;
    let shape = r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing/></mc:Choice></mc:AlternateContent></w:r></w:p>"#;
    let mut reference = styled();
    reference.headers[0].1 = [
        picture,
        &field("INCLUDETEXT x"),
        &field("STYLEREF &quot;heading 1&quot;"),
        &format!("<w:p>{bound}</w:p>"),
        shape,
    ]
    .concat();
    let profile = reference.profile();
    assert_eq!(
        profile.losses,
        [
            LikeLoss::HeaderFieldDropped {
                field: "INCLUDETEXT".to_owned()
            },
            LikeLoss::HeaderShapeDropped,
        ]
    );
    let scene = applied(&profile, sample());
    assert_eq!(
        scene.media.len(),
        2,
        "the picture of the sample and the logo"
    );
    assert!(!all_text(&scene).contains("SECRET"));
    let header = part(&scene, "word/header1.xml");
    assert_eq!(header.all("wp:docPr")[0].attribute("descr"), "Logo");
    let fields: Vec<&str> = header
        .all("w:instrText")
        .iter()
        .map(|field| field.text.trim())
        .collect();
    assert_eq!(fields, ["STYLEREF \"heading 1\"", "TITLE"]);
}

#[test]
fn a_header_that_word_does_not_show_is_not_in_the_profile() {
    let mut reference = styled();
    reference.body = reference.body.replace(
        r#"<w:footerReference w:type="default" r:id="rId9"/>"#,
        r#"<w:headerReference w:type="first" r:id="rId9"/><w:headerReference w:type="even" r:id="rId9"/><w:footerReference w:type="default" r:id="rId404"/>"#,
    );
    let profile = reference.profile();
    let headers = &profile.section.headers;
    assert!(headers.default.is_some() && headers.first.is_none() && headers.even.is_none());
    assert_eq!(
        profile.losses,
        [LikeLoss::HeaderPartMissing {
            relationship: "rId404".to_owned()
        }]
    );

    reference.body = reference.body.replace("<w:pgSz", "<w:titlePg/><w:pgSz");
    reference.settings = Some("<w:evenAndOddHeaders/>".to_owned());
    let headers = reference.profile().section.headers;
    assert!(headers.first.is_some() && headers.even.is_some());
}

#[test]
fn a_strict_file_has_its_own_names_and_units() {
    let strict = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let styles = format!(
        r#"<x:styles xmlns:x="{strict}"><x:style x:type="paragraph" x:default="true" x:styleId="N"><x:name x:val="Normal"/><x:rPr><x:sz x:val="13pt"/></x:rPr></x:style></x:styles>"#
    );
    let document = format!(
        r#"<x:document xmlns:x="{strict}"><x:body><x:sectPr><x:pgSz x:w="210mm" x:h="297mm"/><x:pgMar x:left="2.54cm"/></x:sectPr></x:body></x:document>"#
    );
    let profile = StyleProfile::read(&LikeSource {
        styles: &styles,
        document: &document,
        ..LikeSource::default()
    })
    .unwrap();
    assert_eq!(profile.section.page, PageSize::A4);
    assert_eq!(profile.section.margins.left.get(), 1440);
    assert_eq!(
        profile.styles.look(Role::Body).1.size,
        Some(HalfPoints::new(26))
    );
}

#[test]
fn a_hostile_reference_is_an_error_or_harmless() {
    let read = |styles: &str, document: &str| {
        StyleProfile::read(&LikeSource {
            styles,
            document,
            ..LikeSource::default()
        })
    };
    let (styles, document) = (
        format!("<w:styles {NAMES}/>"),
        format!("<w:document {NAMES}/>"),
    );
    assert!(read(&styles, &document).is_ok());
    let bomb = r#"<!DOCTYPE x [<!ENTITY a "aaaa">]>"#;
    let deep = format!("<w:document {NAMES}>{}", "<w:body>".repeat(100_000));
    let bad = [
        String::new(),
        "text".to_owned(),
        styles.clone(),
        format!("{bomb}{document}"),
        document.replace("/>", ">&a;</w:document>"),
        document.replace("/>", ">"),
        document.replace("/>", "><w:p></w:document>"),
        document.replace("/>", "><q:p/></w:document>"),
        document.replace("/>", " a=\"1\" a=\"2\"/>"),
        format!("{document}{document}"),
        deep,
    ];
    for document in &bad {
        let error = read(&styles, document).expect_err(&document[..document.len().min(80)]);
        assert_eq!(error.part(), "word/document.xml");
        assert!(error.to_string().starts_with("word/document.xml: "));
    }
    assert_eq!(
        read("<x/>", &document).unwrap_err().part(),
        "word/styles.xml"
    );

    // Styles in a cycle, and numbers out of range.
    let mut reference = styled();
    reference.styles += &style("A", "a", "").replace("Normal", "B");
    reference.styles += &style("B", "b", "").replace("Normal", "A");
    reference.body = p(
        r#"<w:pStyle w:val="A"/><w:spacing w:after="99999999999" w:before="-5"/><w:ind w:left="NaN"/>"#,
        r#"<w:sz w:val="1e9"/><w:color w:val="zzz"/>"#,
        &"long text ".repeat(20),
    ) + &reference.body.replace("16838", "0");
    let scene = applied(&reference.profile(), sample());
    package(&scene);
}

#[test]
fn reference_relationship_ids_are_unique_within_each_part() {
    let styles = format!("<w:styles {NAMES}/>");
    let document = format!(
        r#"<w:document {NAMES}><w:body><w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr></w:body></w:document>"#
    );
    let header = format!("<w:hdr {NAMES}/>");
    let story = StoryPart {
        relationship: "h",
        xml: &header,
        images: vec![("h", PNG)],
    };
    let mut source = LikeSource {
        styles: &styles,
        document: &document,
        headers: vec![story.clone()],
        ..LikeSource::default()
    };
    assert!(StyleProfile::read(&source).is_ok());
    source.headers.push(story);
    assert!(StyleProfile::read(&source).is_err());
    source.headers.pop();
    source.headers[0].images.push(("h", PNG));
    assert!(StyleProfile::read(&source).is_err());
    source.headers[0].images.clear();
    source.headers[0].xml = &document;
    assert!(StyleProfile::read(&source).is_err());
}

#[test]
fn an_inactive_header_does_not_supply_media_or_losses() {
    let mut reference = styled();
    reference.body = reference.body.replace(
        "headerReference w:type=\"default\"",
        "headerReference w:type=\"first\"",
    );
    reference.headers[0].1 = r#"<w:p><w:r><w:drawing><pic:pic><a:blip r:embed="rId1"/></pic:pic></w:drawing><w:drawing/></w:r></w:p>"#.into();
    let profile = reference.profile();
    assert!(profile.media.is_empty());
    assert!(profile.losses.is_empty());
}

#[test]
fn a_header_table_preserves_the_grid_and_unmatched_continuations() {
    let mut reference = styled();
    reference.headers[0].1 = r#"<w:tbl>
        <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>"#.into();
    let doc = applied(&reference.profile(), sample());
    let header = part(&doc, "word/header1.xml");
    assert_eq!(header.words(), "ABC");
    assert!(!header.has("w:vMerge"));
    assert_eq!(header.all("w:gridSpan")[0].val(), "2");
}

#[test]
fn invalid_and_overflowing_lengths_cannot_set_the_page_size() {
    for bad in ["NaN", "inf", "-inf", &"9".repeat(400)] {
        let mut reference = styled();
        reference.body = reference.body.replace("11906", bad);
        assert_eq!(
            reference.profile().section.page.width(),
            PageSize::LETTER.width(),
            "{bad}"
        );
    }
}
