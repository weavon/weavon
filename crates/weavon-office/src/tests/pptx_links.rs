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
    let doc = read("pptx", &reused_id, &mut native()).unwrap();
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
    let doc = read("pptx", &only_in_notes, &mut native()).unwrap();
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
    let doc = read("pptx", &only_in_slide, &mut native()).unwrap();
    assert_eq!(doc.blocks[2], notes(words("Sources")));
}

#[test]
fn speaker_notes_without_links_read_alike_in_both_modes() {
    let deck = deck_with_notes((&run("Handout"), ""), (&run("Sources"), ""));
    for mut context in [Context::pure(), native()] {
        let doc = read("pptx", &deck, &mut context).unwrap();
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
    let doc = read("pptx", &deck, &mut Context::pure()).unwrap();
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
