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

#[test]
fn a_marker_at_the_page_bottom_moves_with_its_note() {
    for fillers in 0..40 {
        let mut blocks: Vec<Block> = (0..fillers)
            .map(|index| para(&format!("Filler paragraph number {index}.")))
            .collect();
        blocks.push(noted("Marker", "One line note.", "after"));
        let pdf = render(&doc(&[], blocks));
        let pages = content_streams(&pdf);
        let marker = page_of(&pages, "(Marker ) Tj").expect("marker");
        let note = page_of(&pages, "(One line note.) Tj").expect("note body");
        assert_eq!(
            marker, note,
            "{fillers} filler paragraphs split marker and note"
        );
    }
}

#[test]
fn the_bare_endnotes_flag_keeps_the_notes_section() {
    let mut meta = Meta::default();
    meta.0.insert("endnotes".into(), MetaValue::MetaBool(true));
    let pdf = render(&Pandoc {
        meta,
        blocks: vec![noted("Marker", "Endnote body words.", "after")],
    });
    let pages = content_streams(&pdf);
    let last = pages.last().expect("a page");
    assert!(last.contains("(Notes) Tj"), "{last}");
    assert!(last.contains("(Endnote body words.) Tj"), "{last}");
}

#[test]
fn a_note_in_a_list_item_is_drawn_once() {
    let item = Block::BulletList(vec![vec![Block::Para(vec![
        Inline::Str("Item".into()),
        Inline::Space,
        Inline::Note(vec![para("List note body.")]),
        Inline::Space,
        Inline::Str("end".into()),
    ])]]);
    let pdf = render(&doc(&[], vec![item, para("After the list.")]));
    let pages = content_streams(&pdf);
    let count = pages
        .iter()
        .filter(|page| page.contains("(List note body.) Tj"))
        .count();
    assert_eq!(count, 1, "the list note is drawn exactly once");
}

#[test]
fn a_note_inside_a_note_is_drawn_once() {
    let inner = Block::Para(vec![
        Inline::Str("Inner".into()),
        Inline::Space,
        Inline::Note(vec![para("Inner note body.")]),
    ]);
    let outer = Block::Para(vec![
        Inline::Str("Outer".into()),
        Inline::Space,
        Inline::Note(vec![para("Outer note body."), inner]),
    ]);
    let pdf = render(&doc(&[], vec![outer, para("After the outer note.")]));
    let pages = content_streams(&pdf);
    for needle in ["(Outer note body.) Tj", "(Inner note body.) Tj"] {
        let count = pages.iter().filter(|page| page.contains(needle)).count();
        assert_eq!(count, 1, "{needle} is drawn exactly once");
    }
}

#[test]
fn a_note_taller_than_a_page_goes_to_the_notes_section() {
    let mut note_blocks = Vec::new();
    for index in 0..200 {
        note_blocks.push(para(&format!("Huge note line {index}.")));
    }
    let mut blocks = vec![Block::Para(vec![
        Inline::Str("Marker".into()),
        Inline::Space,
        Inline::Note(note_blocks),
    ])];
    for index in 0..30 {
        blocks.push(para(&format!("Body paragraph {index}.")));
    }
    let pdf = render(&doc(&[], blocks));
    let pages = content_streams(&pdf);
    let most = pages
        .iter()
        .map(|page| page.matches("(Body paragraph ").count())
        .max()
        .unwrap_or(0);
    assert!(
        most >= 6,
        "body paragraphs stay dense, most on one page: {most}"
    );
    let count = pages
        .iter()
        .filter(|page| page.contains("(Huge note line 0.) Tj"))
        .count();
    assert_eq!(count, 1, "the huge note is drawn exactly once");
}

#[test]
fn footnotes_keep_the_pdf_compliant() {
    let filler = "The quick brown fox jumps over the lazy dog and keeps running. ".repeat(20);
    let mut blocks = Vec::new();
    for index in 0..8 {
        blocks.push(noted(
            &format!("Marker{index}"),
            &format!("Note body {index}. {filler}"),
            "after",
        ));
        for line in 0..10 {
            blocks.push(para(&format!("Filler {index}.{line}.")));
        }
    }
    let pdf = render(&doc(&[], blocks));
    let report = weavon_pdf::check_pdf_compliance(&pdf, weavon_pdf::ComplianceStandard::All);
    assert!(report.passed, "{report:?}");
}
