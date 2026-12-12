use super::*;

/// A paragraph with a note marker in the middle.
fn noted(prefix: &str, note: &str, suffix: &str) -> Block {
    Block::Para(vec![
        Inline::Str(prefix.into()),
        Inline::Space,
        Inline::Note(vec![para(note)]),
        Inline::Space,
        Inline::Str(suffix.into()),
    ])
}

/// The index of the page whose content stream contains `needle`.
fn page_of(pages: &[String], needle: &str) -> Option<usize> {
    pages.iter().position(|page| page.contains(needle))
}

#[test]
fn a_footnote_body_is_at_the_bottom_of_the_marker_page() {
    let pdf = render(&doc(
        &[],
        vec![
            noted("Marker", "Footnote body words.", "after"),
            para("Second paragraph."),
        ],
    ));
    let pages = content_streams(&pdf);
    let first = pages.first().expect("a page");
    assert!(first.contains("(Marker ) Tj"), "{first}");
    assert!(first.contains("(Footnote body words.) Tj"), "{first}");
    assert!(
        !pages
            .iter()
            .skip(1)
            .any(|page| page.contains("(Footnote body words.) Tj")),
        "the note body is only on the marker page"
    );
    // The note is drawn below the body text.
    let marker_y = text_xy(first, "(Marker ) Tj").expect("marker").1;
    let note_y = text_xy(first, "(Footnote body words.) Tj")
        .expect("note body")
        .1;
    assert!(note_y < marker_y, "note {note_y} below marker {marker_y}");
    // The footnote area keeps the tagged PDF valid.
    let report = weavon_pdf::check_pdf_compliance(&pdf, weavon_pdf::ComplianceStandard::All);
    assert!(report.passed, "{report:?}");
    // The Notes heading at the end is gone.
    assert!(!text(&pdf).contains("(Notes) Tj"));
}

#[test]
fn footnotes_stack_and_shrink_the_body_area() {
    let pdf = render(&doc(
        &[],
        vec![
            noted("One", "First note body.", "x"),
            noted("Two", "Second note body.", "y"),
            para("Filler paragraph."),
        ],
    ));
    let pages = content_streams(&pdf);
    let first = pages.first().expect("a page");
    let one = text_xy(first, "(First note body.) Tj")
        .expect("first note")
        .1;
    let two = text_xy(first, "(Second note body.) Tj")
        .expect("second note")
        .1;
    assert!(two < one, "second note {two} below first {one}");
    for body in ["(One ) Tj", "(Two ) Tj", "(Filler paragraph.) Tj"] {
        let y = text_xy(first, body)
            .unwrap_or_else(|| panic!("{body} on page 1"))
            .1;
        assert!(y > one, "{body} at {y} stays above the footnote area {one}");
    }
}

#[test]
fn a_marker_on_a_later_page_takes_its_footnote_with_it() {
    // One long paragraph: the marker is at the end, on a later page than the
    // start of the paragraph.
    let mut words = Vec::new();
    for index in 0..900 {
        words.push(Inline::Str(format!("word{index}").into()));
        words.push(Inline::Space);
    }
    words.push(Inline::Note(vec![para("Final footnote body.")]));
    let pdf = write_embedded_pdf(
        &doc(&[], vec![Block::Para(words)]),
        &EmbeddedPdfOptions {
            page_numbers: false,
            ..EmbeddedPdfOptions::default()
        },
        &mut Context::pure(),
    )
    .unwrap();
    let pages = content_streams(&pdf);
    assert!(pages.len() >= 2, "the paragraph spans pages");
    let marker = page_of(&pages, "(1) Tj").expect("marker");
    let note = page_of(&pages, "(Final footnote body.) Tj").expect("note body");
    assert_eq!(marker, note, "marker on page {marker}, note on page {note}");
}

#[test]
fn footnotes_overflow_to_the_next_page() {
    let filler = "The quick brown fox jumps over the lazy dog and keeps running. ".repeat(20);
    let note = |name: &str| Inline::Note(vec![para(name), para(&filler)]);
    let mut blocks = vec![
        Block::Para(vec![
            Inline::Str("Markers".into()),
            note("Alpha note."),
            note("Beta note."),
            note("Gamma note."),
            note("Delta note."),
            note("Epsilon note."),
            note("Zeta note."),
        ]),
        para("Body after the markers."),
    ];
    for index in 0..40 {
        blocks.push(para(&format!("Filler paragraph {index}.")));
    }
    let pdf = render(&doc(&[], blocks));
    let pages = content_streams(&pdf);
    assert!(pages.len() >= 2, "the notes need a second page");
    assert_eq!(page_of(&pages, "(Alpha note.) Tj"), Some(0));
    assert!(
        [
            "(Beta note.) Tj",
            "(Gamma note.) Tj",
            "(Delta note.) Tj",
            "(Epsilon note.) Tj",
            "(Zeta note.) Tj"
        ]
        .iter()
        .any(|name| page_of(&pages, name).is_some_and(|page| page > 0)),
        "a note that does not fit continues on a later page: {:?}",
        pages
            .iter()
            .map(|page| {
                ["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta"]
                    .iter()
                    .filter(|name| page.contains(&format!("({name} note.) Tj")))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    );
    for name in ["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta"] {
        let count = pages
            .iter()
            .filter(|page| page.contains(&format!("({name} note.) Tj")))
            .count();
        assert_eq!(count, 1, "{name} note is drawn exactly once");
    }
}

#[test]
fn a_footnote_on_a_two_column_page_draws_once_at_the_page_bottom() {
    let mut meta = Meta::default();
    meta.0
        .insert("columns".into(), MetaValue::MetaString("2".into()));
    let pdf = render(&Pandoc {
        meta,
        blocks: vec![
            noted("Marker", "Column footnote body.", "after"),
            para(
                "Column text that is long enough to wrap around the narrow column measure a few times over, so that the second column also gets content and the page ends normally.",
            ),
        ],
    });
    let pages = content_streams(&pdf);
    let count = pages
        .iter()
        .filter(|page| page.contains("(Column footnote body.) Tj"))
        .count();
    assert_eq!(count, 1, "the note body is drawn exactly once");
}

#[test]
fn notes_endnotes_option_keeps_the_notes_section() {
    let pdf = render(&doc(
        &[("notes", meta_text("endnotes"))],
        vec![noted("Marker", "Endnote body words.", "after")],
    ));
    let pages = content_streams(&pdf);
    let last = pages.last().expect("a page");
    assert!(last.contains("(Notes) Tj"), "{last}");
    assert!(last.contains("(Endnote body words.) Tj"), "{last}");
}
