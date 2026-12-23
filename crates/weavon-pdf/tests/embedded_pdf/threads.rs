use super::*;
use weavon_ast::QuoteType;
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

const WORDS: [&str; 24] = [
    "layout",
    "paragraph",
    "typesetting",
    "line",
    "representation",
    "of",
    "measurement",
    "a",
    "hyphenation",
    "column",
    "AVATAR",
    "the",
    "well-known",
    "either/or",
    "caf\u{e9}",
    "12.5%",
    "(optional)",
    "information,",
    "page.",
    "in",
    "structure",
    "is",
    "\u{201c}quoted\u{201d}",
    "responsibility",
];

fn prose(seed: usize, count: usize) -> Vec<Inline> {
    let mut state = seed as u64 + 1;
    let mut out = Vec::new();
    for index in 0..count {
        state = state.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(11);
        if index > 0 {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(
            WORDS[(state >> 33) as usize % WORDS.len()].into(),
        ));
    }
    out
}

fn styled(index: usize) -> Block {
    let part = prose(index + 7, 9);
    let change = match index % 13 {
        0 => Inline::Emph(part),
        1 => Inline::Strong(part),
        2 => Inline::Underline(part),
        3 => Inline::Strikeout(part),
        4 => Inline::Superscript(part),
        5 => Inline::Subscript(part),
        6 => Inline::SmallCaps(part),
        7 => Inline::Quoted(QuoteType::DoubleQuote, part),
        8 => Inline::LineBreak,
        9 => Inline::Strong(vec![Inline::Emph(vec![Inline::Subscript(part)])]),
        10 => link("https://example.org/", "a link"),
        11 => Inline::Note(vec![para("A note.")]),
        _ => Inline::Str("plain".into()),
    };
    let mut inlines = prose(index, 40);
    inlines.extend([Inline::Space, change, Inline::Space]);
    inlines.extend(prose(index + 3, 60));
    Block::Para(inlines)
}

fn long_document() -> Pandoc {
    let mut document = rich_document();
    let sections = document.blocks.clone();
    document.blocks.clear();
    for section in 0..3 {
        document.blocks.extend(sections.iter().cloned());
        document
            .blocks
            .extend((0..20).map(|n| Block::Para(prose(n, 100))));
        document
            .blocks
            .extend((0..60).map(|n| styled(section * 100 + n)));
    }
    document
}

fn render_on(threads: usize, document: &Pandoc, options: &EmbeddedPdfOptions) -> Vec<u8> {
    let options = EmbeddedPdfOptions {
        threads: Some(threads),
        ..options.clone()
    };
    write_embedded_pdf(document, &options, &mut Context::pure()).unwrap()
}

#[test]
fn a_long_document_has_the_same_bytes_for_each_number_of_threads() {
    let document = long_document();
    let mirrored = "@page :left { margin: 72pt 54pt 72pt 120pt } @page :right { margin: 72pt }";
    let mut paged = document.clone();
    paged.meta.0.insert("pdf-css".into(), meta_text(mirrored));
    let plain = EmbeddedPdfOptions::default();
    let contents = EmbeddedPdfOptions {
        table_of_contents: true,
        ..EmbeddedPdfOptions::default()
    };
    for (document, options) in [
        (&document, &plain),
        (&document, &contents),
        (&paged, &contents),
    ] {
        let single = render_on(1, document, options);
        check_structure(&single);
        assert!(page_count(&single) > 20, "{}", page_count(&single));
        let report = check_pdf_compliance(&single, ComplianceStandard::PdfUa1);
        assert!(report.passed, "{report:?}");
        for threads in [0, 2, 4, 8] {
            let shared = render_on(threads, document, options);
            assert!(shared == single, "{threads} threads change the file");
        }
    }
}

#[test]
fn a_deadline_gives_the_full_file_or_a_timeout() {
    let document = long_document();
    let options = EmbeddedPdfOptions {
        threads: Some(4),
        ..EmbeddedPdfOptions::default()
    };
    let full = render_on(1, &document, &options);
    let mut timeouts = 0;
    for step in 0..12 {
        let mut context = Context::pure();
        let time = std::time::Duration::from_millis(1 << step);
        context.set_deadline(Some(Instant::now() + time));
        match write_embedded_pdf(&document, &options, &mut context) {
            Ok(file) => assert!(file == full, "{time:?}"),
            Err(error) => {
                assert_eq!(error, Error::Timeout, "{time:?}");
                timeouts += 1;
            }
        }
    }
    assert!(timeouts > 0);
}

#[test]
fn prose_looks_the_same_as_the_same_text_in_a_span() {
    let blocks: Vec<Block> = (0..26)
        .filter(|n| !matches!(n % 13, 10 | 11))
        .map(styled)
        .collect();
    let spans = (blocks.iter())
        .map(|block| {
            let Block::Para(inlines) = block else {
                panic!("a paragraph");
            };
            Block::Para(vec![Inline::span(Attr::default(), inlines.clone())])
        })
        .collect();
    let options = EmbeddedPdfOptions {
        table_of_contents: true,
        ..EmbeddedPdfOptions::default()
    };
    let shown = |blocks: Vec<Block>| {
        content_streams(&render_on(
            1,
            &doc(&[("title", meta_text("T"))], blocks),
            &options,
        ))
    };
    assert_eq!(shown(blocks), shown(spans));
}
