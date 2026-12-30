//! `--like`: the look of the text of a reference file goes to a document, and
//! its text does not.

use weavon_scene_docx::units::*;
use weavon_scene_docx::*;

use crate::common::*;
use crate::reference::*;

#[test]
fn the_profile_has_the_page_the_headings_and_the_body() {
    let profile = styled().profile();
    assert_eq!(profile.losses, []);
    let section = &profile.section;
    assert_eq!(section.page, PageSize::A4);
    let margins = section.margins;
    assert_eq!((margins.top.get(), margins.right.get()), (1700, 1000));
    assert_eq!((margins.bottom.get(), margins.left.get()), (1701, 1002));
    assert_eq!((margins.header.get(), margins.footer.get()), (700, 701));

    let (para, run) = profile.styles.look(Role::Heading(HeadingLevel::new(1)));
    assert_eq!(
        run.font.as_deref(),
        Some("Georgia"),
        "a font of the theme has its name"
    );
    assert_eq!(run.size, Some(HalfPoints::new(36)));
    assert_eq!(run.color, Some(Color::Rgb(Rgb(0x8A, 0x15, 0x38))));
    assert_eq!(para.space_before, Some(Space::Twips(Twips::new(480))));

    let (para, run) = profile.styles.look(Role::Body);
    assert_eq!(run.font.as_deref(), Some("Verdana"));
    assert_eq!(run.size, Some(HalfPoints::new(22)));
    assert_eq!(para.line, Some(LineSpacing::Multiple(Twips::new(320))));
    assert_eq!(para.align, Some(Align::Justify));
}

#[test]
fn the_document_has_the_look_and_keeps_its_text() {
    let mut scene = scene(vec![
        heading(1, "My heading"),
        paragraph(vec![
            Inline::text("My "),
            Inline::formatted(
                "bold",
                RunProps {
                    bold: Some(true),
                    color: Some(Color::Rgb(Rgb(0, 0, 0xFF))),
                    ..RunProps::default().with_font("Papyrus")
                },
            ),
            Inline::text(" text"),
        ]),
    ]);
    styled().profile().apply(&mut scene);
    let document = document(&scene);
    assert_eq!(document.words(), "My headingMy bold text");
    let styles: Vec<&str> = document
        .all("w:pStyle")
        .iter()
        .map(|style| style.val())
        .collect();
    assert_eq!(styles, ["Titre1", "Corps"]);
    // Bold says something about the word. The font and the colour are the old look.
    let formats = document.all("w:rPr");
    assert_eq!(formats.len(), 1);
    assert_eq!(formats[0].names(), ["w:b", "w:bCs"]);
    assert_eq!(document.all("w:pgSz")[0].attribute("w:w"), "11906");
    assert_eq!(document.all("w:pgMar")[0].attribute("w:left"), "1002");
    assert!(
        !all_text(&scene).contains("Aptos"),
        "no font of the old look is left"
    );
}

#[test]
fn the_text_of_the_reference_does_not_reach_the_document() {
    let scene = applied(&styled().profile(), sample());
    assert!(!all_text(&scene).contains("SECRET"));
    assert!(!format!("{:?}", styled().profile()).contains("SECRET"));
}

#[test]
fn headers_and_footers_come_from_the_reference() {
    let scene = applied(&styled().profile(), sample());
    let package = package(&scene);
    let header = parsed(&package, "word/header1.xml");
    assert_eq!(header.words(), "Brand Ltd");
    assert_eq!(header.all("w:jc")[0].val(), "right");
    let footer = parsed(&package, "word/footer1.xml");
    assert_eq!(footer.words(), "Page 7 of 9");
    let fields: Vec<&str> = footer
        .all("w:instrText")
        .iter()
        .map(|field| field.text.trim())
        .collect();
    assert_eq!(fields, [r"PAGE \* MERGEFORMAT", "NUMPAGES"]);
    // The headers of the sample are gone, and its page numbers stay.
    assert!(!all_text(&scene).contains("First header"));
    assert_eq!(scene.sections[0].props.page_numbers.start, Some(3));
}

#[test]
fn a_document_keeps_its_headers_when_the_reference_has_none() {
    let mut reference = styled();
    reference.headers.clear();
    reference.body = reference
        .body
        .replace("headerReference", "x")
        .replace("footerReference", "x");
    let scene = applied(&reference.profile(), sample());
    assert!(all_text(&scene).contains("First header"));
    assert!(scene.settings.even_and_odd_headers || scene.sections[0].props.headers.even.is_some());
}

#[test]
fn a_second_call_changes_nothing() {
    for reference in [styled(), by_hand(), with_lists(), with_table()] {
        let profile = reference.profile();
        let once = applied(&profile, sample());
        assert_eq!(applied(&profile, once.clone()), once);
    }
}

#[test]
fn a_written_document_is_a_reference_for_the_next_one() {
    let first = applied(&styled().profile(), sample());
    let package = package(&first);
    let get = |name: &str| {
        std::str::from_utf8(package.part(name).unwrap())
            .unwrap()
            .to_owned()
    };
    let relationships = parsed(&package, "word/_rels/document.xml.rels");
    let headers: Vec<(String, String)> = relationships
        .children
        .iter()
        .filter(|node| {
            node.attribute("Target").starts_with(['h', 'f'])
                && node.attribute("Target").ends_with("1.xml")
        })
        .map(|node| {
            (
                node.attribute("Id").to_owned(),
                get(&format!("word/{}", node.attribute("Target"))),
            )
        })
        .collect();
    let (styles, document, numbering, settings) = (
        get("word/styles.xml"),
        get("word/document.xml"),
        get("word/numbering.xml"),
        get("word/settings.xml"),
    );
    let read = StyleProfile::read(&LikeSource {
        styles: &styles,
        document: &document,
        theme: Some(THEME),
        numbering: Some(&numbering),
        settings: Some(&settings),
        headers: headers
            .iter()
            .map(|(id, xml)| StoryPart {
                relationship: id,
                xml,
                images: Vec::new(),
            })
            .collect(),
    })
    .unwrap();
    assert_eq!(read.losses, []);
    let second = applied(&read, sample());
    for role in [
        Role::Body,
        Role::Title,
        Role::Heading(HeadingLevel::new(1)),
        Role::Caption,
        Role::Code,
    ] {
        assert_eq!(
            second.styles.look(role),
            first.styles.look(role),
            "{role:?}"
        );
    }
    assert_eq!(
        second.sections[0].props.margins,
        first.sections[0].props.margins
    );
    assert_eq!(
        second.sections[0].props.headers,
        first.sections[0].props.headers
    );
    assert_eq!(
        second.sections[0].props.footers,
        first.sections[0].props.footers
    );
}

#[test]
fn formats_by_hand_become_styles() {
    let profile = by_hand().profile();
    let (para, run) = profile.styles.look(Role::Body);
    assert_eq!(
        (run.font.as_deref(), run.size),
        (Some("Garamond"), Some(HalfPoints::new(24)))
    );
    assert_eq!((para.align, run.italic), (Some(Align::Justify), None));
    let normal = profile.styles.default_style(&StyleKind::PARAGRAPH).unwrap();
    assert!(
        normal.run.is_empty(),
        "the styles based on Normal stay as they are"
    );

    let look = |role| {
        let (para, run) = profile.styles.look(role);
        (run.font, run.size.unwrap().get(), run.bold, para.outline)
    };
    let futura = || Some("Futura".to_owned());
    let outline = |level| Some(Outline::Heading(HeadingLevel::new(level)));
    let first = Role::Heading(HeadingLevel::new(1));
    let second = Role::Heading(HeadingLevel::new(2));
    assert_eq!(look(first), (futura(), 32, Some(true), outline(1)));
    assert_eq!(look(second), (futura(), 24, Some(true), outline(2)));
    let (para, run) = profile.styles.look(Role::Title);
    assert_eq!(
        (para.align, run.size),
        (Some(Align::Center), Some(HalfPoints::new(56)))
    );
    // The document has no direct formats of its own for them.
    let scene = applied(
        &profile,
        scene(vec![heading(1, "a"), heading(2, "b"), body("c")]),
    );
    assert!(!document(&scene).has("w:rPr"));
}

#[test]
fn a_direct_format_of_few_words_does_not_count() {
    let mut reference = styled();
    let red = r#"<w:color w:val="FF0000"/>"#;
    reference.body = p(r#"<w:pStyle w:val="Corps"/>"#, red, "short") + &reference.body;
    let (_, run) = reference.profile().styles.look(Role::Body);
    assert_eq!(run.color, None);
}

#[test]
fn a_role_that_the_reference_lacks_takes_its_fonts_and_sizes() {
    let mut profile = styled().profile();
    profile.section.headers = HeaderSet::default();
    let scene = applied(
        &profile,
        scene(vec![
            heading(4, "deep"),
            text(Role::Subtitle, "sub"),
            text(Role::Code, "code"),
        ]),
    );
    let level = |level| scene.styles.look(Role::Heading(HeadingLevel::new(level)));
    assert_eq!(
        level(4).1,
        level(2).1,
        "the nearest heading of the reference gives the look"
    );
    assert_eq!(
        level(4).0.outline,
        Some(Outline::Heading(HeadingLevel::new(4)))
    );
    let (_, subtitle) = scene.styles.look(Role::Subtitle);
    assert_eq!(
        (subtitle.font.as_deref(), subtitle.color),
        (Some("Verdana"), None)
    );
    // 14 points beside text of 12 points is 13 points beside text of 11.
    assert_eq!(subtitle.size, Some(HalfPoints::new(26)));
    let (_, code) = scene.styles.look(Role::Code);
    assert_eq!(code.font.as_deref(), Some("Courier New"));
}

#[test]
fn code_keeps_its_font_when_the_text_of_the_reference_has_the_same_font() {
    let courier = r#"<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>"#;
    let mut reference = styled();
    reference.body = p(
        r#"<w:pStyle w:val="Corps"/>"#,
        courier,
        &"typed text ".repeat(9),
    );
    let profile = reference.profile();
    let (_, body) = profile.styles.look(Role::Body);
    assert_eq!(body.font.as_deref(), Some("Courier New"));

    let once = applied(&profile, sample());
    let twice = applied(&profile, once.clone());
    let (_, code) = twice.styles.look(Role::Code);
    assert_eq!(code.font.as_deref(), Some("Courier New"));
    assert_eq!(twice, once);
}

#[test]
fn a_theme_gives_the_font_of_the_script_of_the_document() {
    let theme = THEME.replace(
        r#"<a:cs typeface=""/></a:minorFont>"#,
        r#"<a:cs typeface=""/><a:font script="Jpan" typeface="Yu Mincho"/><a:font script="Hans" typeface="DengXian"/><a:font script="Hant" typeface="PMingLiU"/><a:font script="Arab" typeface="Arial"/></a:minorFont>"#,
    );
    let run = r#"<w:rFonts w:asciiTheme="minorEastAsia" w:hAnsiTheme="minorEastAsia"/>"#;
    for (languages, east_asian, complex, text) in [
        (
            r#"w:eastAsia="ja-JP""#,
            Some("Yu Mincho"),
            None,
            "Yu Mincho",
        ),
        (r#"w:eastAsia="zh-CN""#, Some("DengXian"), None, "DengXian"),
        (r#"w:eastAsia="zh-TW""#, Some("PMingLiU"), None, "PMingLiU"),
        (
            r#"w:val="en-US" w:bidi="ar-SA""#,
            None,
            Some("Arial"),
            "Verdana",
        ),
        (r#"w:eastAsia="ko-KR""#, None, None, "Verdana"),
    ] {
        let reference = Reference {
            body: p("", run, "text"),
            settings: Some(format!("<w:themeFontLang {languages}/>")),
            theme: Some(theme.clone()),
            ..Reference::default()
        };
        let (_, look) = reference.profile().styles.look(Role::Body);
        let fonts = [&look.font, &look.font_east_asia, &look.font_complex];
        let fonts = fonts.map(Option::as_deref);
        assert_eq!(fonts, [Some(text), east_asian, complex], "{languages}");
    }
}

#[test]
fn the_centred_title_of_a_list_is_not_the_look_of_the_body() {
    let centred = r#"<w:jc w:val="center"/>"#;
    let title = p(centred, "", "Minutes of the meeting in the great hall,");
    let mut reference = with_lists();
    let item = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#;
    let align = |reference: &Reference| reference.profile().styles.look(Role::Body).0.align;

    reference.body = title.clone() + &p("", "", "It begins.");
    assert_eq!(align(&reference), Some(Align::Center));
    reference.body += &p(item, "", &"what was said ".repeat(9));
    assert_ne!(align(&reference), Some(Align::Center));
}

#[test]
fn a_landscape_section_stays_landscape() {
    let scene = applied(&styled().profile(), sample());
    assert_eq!(scene.sections[0].props.page, PageSize::A4);
    let last = &scene.sections[1].props;
    assert_eq!(last.page, PageSize::A4.turned());
    assert_eq!(
        (last.margins.top.get(), last.margins.right.get()),
        (1002, 1700)
    );
}

#[test]
fn languages_and_direction_are_facts_about_the_text() {
    let mut scene = scene(vec![body("english")]);
    let arabic = Paragraph {
        props: ParaProps {
            right_to_left: Some(true),
            ..ParaProps::default()
        },
        content: vec![Inline::formatted(
            "\u{645}\u{631}\u{62D}\u{628}\u{627}",
            RunProps {
                right_to_left: Some(true),
                language_complex: Some("ar-SA".to_owned()),
                ..RunProps::default()
            },
        )],
        ..Paragraph::default()
    };
    scene.sections[0].blocks.push(Block::Paragraph(arabic));
    let mut reference = styled();
    reference.styles = reference
        .styles
        .replace("<w:jc w:val=\"both\"/>", "<w:bidi/><w:jc w:val=\"both\"/>");
    reference.profile().apply(&mut scene);
    let document = document(&scene);
    assert_eq!(
        document.all("w:bidi").len(),
        1,
        "only the Arabic paragraph is right to left"
    );
    assert_eq!(document.all("w:lang")[0].attribute("w:bidi"), "ar-SA");
    assert_eq!(scene.styles.defaults.run.language.as_deref(), Some("en-US"));
    assert!(!all_text(&scene).contains("w:bidi/></w:pPr></w:style"));
}

#[test]
fn the_page_comes_from_the_section_with_the_most_text() {
    let mut reference = styled();
    let cover = r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rId8"/><w:pgSz w:w="5000" w:h="5000"/></w:sectPr></w:pPr><w:r><w:t>Cover</w:t></w:r></w:p>"#;
    reference.body = cover.to_owned()
        + &reference
            .body
            .replace(r#"<w:headerReference w:type="default" r:id="rId8"/>"#, "");
    let profile = reference.profile();
    assert_eq!(profile.section.page, PageSize::A4);
    assert!(
        profile.section.headers.default.is_some(),
        "the header goes on from the cover"
    );
}
