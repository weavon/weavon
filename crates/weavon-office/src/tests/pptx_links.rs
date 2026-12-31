use super::*;

const SLIDE_URL: &str = "https://example.org/handout";
const NOTE_URL: &str = "https://example.org/references";

fn hyperlink(id: &str, url: &str) -> String {
    format!(
        r#"<Relationship Id="{id}" Type="{R}/hyperlink" Target="{url}" TargetMode="External"/>"#
    )
}

fn run(text: &str) -> String {
    format!("<a:r><a:t>{text}</a:t></a:r>")
}

fn linked_run(text: &str, id: &str) -> String {
    format!(r#"<a:r><a:rPr><a:hlinkClick r:id="{id}"/></a:rPr><a:t>{text}</a:t></a:r>"#)
}

fn shape(runs: &str) -> String {
    format!("<p:sp><p:txBody><a:p>{runs}</a:p></p:txBody></p:sp>")
}

fn part(root: &str, tree: &str) -> String {
    format!(
        r#"<p:{root} xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"><p:cSld><p:spTree>{tree}</p:spTree></p:cSld></p:{root}>"#
    )
}

/// Returns a deck of one slide with speaker notes. `slide` and `notes` have
/// the runs and the hyperlink relationships of each part.
fn deck_with_notes(slide: (&str, &str), notes: (&str, &str)) -> Vec<u8> {
    let rels =
        |entries: &str| format!(r#"<Relationships xmlns="{RELS}">{entries}</Relationships>"#);
    let relation = |kind: &str, target: &str| {
        format!(r#"<Relationship Id="{kind}" Type="{R}/{kind}" Target="{target}"/>"#)
    };
    let notes_shape = format!(
        r#"<p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:txBody><a:p>{}</a:p></p:txBody></p:sp>"#,
        notes.0
    );
    let slide_rels = slide.1.to_owned() + &relation("notesSlide", "../notesSlides/notesSlide1.xml");
    zipped(&[
        (
            "ppt/presentation.xml",
            &format!(
                r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId r:id="slide"/></p:sldIdLst></p:presentation>"#
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            &rels(&relation("slide", "slides/slide1.xml")),
        ),
        ("ppt/slides/slide1.xml", &part("sld", &shape(slide.0))),
        ("ppt/slides/_rels/slide1.xml.rels", &rels(&slide_rels)),
        (
            "ppt/notesSlides/notesSlide1.xml",
            &part("notes", &notes_shape),
        ),
        ("ppt/notesSlides/_rels/notesSlide1.xml.rels", &rels(notes.1)),
    ])
}

fn link(text: &str, url: &str) -> Inline {
    Inline::link(Attr::default(), words(text), Target::new(url, ""))
}

fn notes(inlines: Vec<Inline>) -> Block {
    Block::div(
        Attr::new("", vec!["notes".into()], vec![]),
        vec![Block::Para(inlines)],
    )
}

#[test]
fn a_speaker_note_link_resolves_in_the_notes_part() {
    let reused_id = deck_with_notes(
        (
            &linked_run("Handout", "rId3"),
            &hyperlink("rId3", SLIDE_URL),
        ),
        (&linked_run("Sources", "rId3"), &hyperlink("rId3", NOTE_URL)),
    );
    let doc = read_with_notes(&reused_id, &mut native()).unwrap();
    assert_eq!(
        doc.blocks[1..],
        [
            Block::Para(vec![link("Handout", SLIDE_URL)]),
            notes(vec![link("Sources", NOTE_URL)]),
        ]
    );

    let only_in_notes = deck_with_notes(
        (&run("Handout"), ""),
        (&linked_run("Sources", "rId3"), &hyperlink("rId3", NOTE_URL)),
    );
    let doc = read_with_notes(&only_in_notes, &mut native()).unwrap();
    assert_eq!(
        doc.blocks[1..],
        [para("Handout"), notes(vec![link("Sources", NOTE_URL)])]
    );

    let only_in_slide = deck_with_notes(
        (
            &linked_run("Handout", "rId3"),
            &hyperlink("rId3", SLIDE_URL),
        ),
        (&linked_run("Sources", "rId3"), ""),
    );
    let doc = read_with_notes(&only_in_slide, &mut native()).unwrap();
    assert_eq!(doc.blocks[2], notes(words("Sources")));
}

#[test]
fn speaker_notes_without_links_read_alike_in_both_modes() {
    let deck = deck_with_notes((&run("Handout"), ""), (&run("Sources"), ""));
    for mut context in [Context::pure(), native()] {
        let doc = read_with_notes(&deck, &mut context).unwrap();
        assert_eq!(doc.blocks[1..], [para("Handout"), notes(words("Sources"))]);
    }
}

#[test]
fn compat_mode_keeps_the_relationship_id_of_a_speaker_note_link() {
    let with_action = r#"<a:r><a:rPr><a:hlinkClick r:id="rId3" action="ppaction://hlinkfile"/></a:rPr><a:t>file</a:t></a:r>"#;
    let runs = run("See") + &linked_run(" our sources ", "rId3") + &run("or a ") + with_action;
    let deck = deck_with_notes(
        (
            &linked_run("Handout", "rId3"),
            &hyperlink("rId3", SLIDE_URL),
        ),
        (&runs, &hyperlink("rId3", NOTE_URL)),
    );
    let doc = read_with_notes(&deck, &mut Context::pure()).unwrap();
    let unresolved = Inline::link(
        Attr::new(
            "",
            vec![],
            vec![("pptx-relationship".into(), "rId3".into())],
        ),
        vec![
            Inline::Space,
            Inline::Str("our".into()),
            Inline::Space,
            Inline::Str("sources".into()),
            Inline::Space,
        ],
        Target::new("", ""),
    );
    let mut expected = vec![Inline::Str("See".into()), unresolved];
    expected.extend(words("or a file"));
    assert_eq!(
        doc.blocks[1..],
        [
            Block::Para(vec![link("Handout", SLIDE_URL)]),
            notes(expected),
        ]
    );
}

fn linked_shape(id: &str, action: &str, placeholder: &str, paragraphs: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Box"><a:hlinkClick r:id="{id}" action="{action}"/></p:cNvPr><p:nvPr>{placeholder}</p:nvPr></p:nvSpPr><p:txBody>{paragraphs}</p:txBody></p:sp>"#
    )
}

/// Returns a deck of one slide whose shapes can link to `SLIDE_URL` (`web`),
/// to `NOTE_URL` (`other`), to an email address and to the slide itself.
fn deck_with_shapes(shapes: &str) -> Vec<u8> {
    let rels = [
        hyperlink("web", SLIDE_URL),
        hyperlink("other", NOTE_URL),
        hyperlink("mail", "mailto:office@example.org"),
        format!(r#"<Relationship Id="self" Type="{R}/slide" Target="slide1.xml"/>"#),
    ];
    let deck = deck_with_notes(("", &rels.concat()), (&run("Note"), ""));
    with_part(&deck, "ppt/slides/slide1.xml", &part("sld", shapes))
}

fn with_part(deck: &[u8], path: &str, xml: &str) -> Vec<u8> {
    let mut parts = pptx_parts(deck);
    parts.insert(path.into(), xml.into());
    let mut zip = ArchiveWriter::new();
    for (path, bytes) in &parts {
        zip.write_deflated(path, bytes).unwrap();
    }
    zip.finish().unwrap()
}

/// Returns the title and the blocks of the slide, without the speaker notes.
fn slide_blocks(deck: &[u8], context: &mut Context) -> Vec<Block> {
    let mut doc = read_with_notes(deck, context).unwrap();
    assert_eq!(doc.blocks.pop(), Some(notes(words("Note"))));
    doc.blocks
}

const JUMP: &str = "ppaction://hlinksldjump";

#[test]
fn a_text_shape_link_covers_the_text_without_its_own_link() {
    let own_link = run("Read the ") + &linked_run("appendix", "other") + &run(" today");
    let shapes = [
        linked_shape("web", "", "", &format!("<a:p>{own_link}</a:p>")),
        linked_shape("self", JUMP, "", &format!("<a:p>{}</a:p>", run("Back"))),
        linked_shape("mail", "", "", &format!("<a:p>{}</a:p>", run("Mail"))),
        linked_shape(
            "web",
            "",
            "",
            &format!(
                r#"<a:p><a:pPr><a:buChar char="-"/></a:pPr>{}<a:br/>{}</a:p>"#,
                run("one"),
                run("two")
            ),
        ),
    ];
    let deck = deck_with_shapes(&shapes.concat());
    let two_lines = |url: Option<&str>| {
        let lines = vec![
            Inline::Str("one".into()),
            Inline::LineBreak,
            Inline::Str("two".into()),
        ];
        let lines = match url {
            Some(url) => vec![Inline::link(Attr::default(), lines, Target::new(url, ""))],
            None => lines,
        };
        Block::BulletList(vec![vec![Block::Plain(lines)]])
    };
    assert_eq!(
        slide_blocks(&deck, &mut native())[1..],
        [
            Block::Para(vec![
                link("Read the", SLIDE_URL),
                Inline::Space,
                link("appendix", NOTE_URL),
                Inline::Space,
                link("today", SLIDE_URL),
            ]),
            Block::Para(vec![link("Back", "#slide-1")]),
            Block::Para(vec![link("Mail", "mailto:office@example.org")]),
            two_lines(Some(SLIDE_URL)),
        ]
    );
    let mut text = words("Read the");
    text.extend([Inline::Space, link("appendix", NOTE_URL), Inline::Space]);
    text.push(Inline::Str("today".into()));
    assert_eq!(
        slide_blocks(&deck, &mut Context::pure())[1..],
        [
            Block::Para(text),
            para("Back"),
            para("Mail"),
            two_lines(None),
        ]
    );
}

#[test]
fn a_linked_title_shape_links_the_heading() {
    let title = r#"<p:ph type="title"/>"#;
    let text = format!("<a:p>{}</a:p>", run("Annual report"));
    let deck = deck_with_shapes(&linked_shape("web", "", title, &text));
    let heading = |inlines| Block::header(2, Attr::new("slide-1", vec![], vec![]), inlines);
    assert_eq!(
        slide_blocks(&deck, &mut native()),
        [heading(vec![link("Annual report", SLIDE_URL)])]
    );
    assert_eq!(
        slide_blocks(&deck, &mut Context::pure()),
        [heading(words("Annual report"))]
    );

    let empty = deck_with_shapes(&linked_shape("web", "", title, "<a:p/>"));
    assert_eq!(
        slide_blocks(&empty, &mut native()),
        [untitled_slide_heading()]
    );
}

#[test]
fn a_shape_link_without_text_or_target_adds_no_link() {
    let gap = linked_run("one", "other") + &run(" ") + &linked_run("two", "mail");
    let shapes = [
        linked_shape("web", "", "", "<a:p/>"),
        linked_shape("web", "", "", &format!("<a:p>{}</a:p>", run(" "))),
        linked_shape("web", "", "", "<a:p><a:br/></a:p>"),
        linked_shape("web", "", "", &format!("<a:p>{gap}</a:p>")),
        linked_shape("gone", "", "", &format!("<a:p>{}</a:p>", run("Gone"))),
        linked_shape(
            "",
            "ppaction://hlinkshowjump?jump=nextslide",
            "",
            &format!("<a:p>{}</a:p>", run("Next")),
        ),
    ];
    let deck = deck_with_shapes(&shapes.concat());
    assert_eq!(
        slide_blocks(&deck, &mut native())[1..],
        [
            Block::Para(vec![Inline::LineBreak]),
            Block::Para(vec![
                link("one", NOTE_URL),
                Inline::Space,
                link("two", "mailto:office@example.org"),
            ]),
            para("Gone"),
            para("Next"),
        ]
    );
}

#[test]
fn a_linked_notes_shape_resolves_in_the_notes_part() {
    let deck = deck_with_notes(
        ("", &hyperlink("web", SLIDE_URL)),
        ("", &hyperlink("web", NOTE_URL)),
    );
    let text = format!("<a:p>{}</a:p>", run("Sources"));
    let shape = linked_shape("web", "", r#"<p:ph type="body"/>"#, &text);
    let deck = with_part(
        &deck,
        "ppt/notesSlides/notesSlide1.xml",
        &part("notes", &shape),
    );
    for (mut context, inlines) in [
        (native(), vec![link("Sources", NOTE_URL)]),
        (Context::pure(), words("Sources")),
    ] {
        let doc = read_with_notes(&deck, &mut context).unwrap();
        assert_eq!(doc.blocks.last(), Some(&notes(inlines)));
    }
}
