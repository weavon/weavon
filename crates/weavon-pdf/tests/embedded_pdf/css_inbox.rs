use super::*;

/// Builds a document with one style sheet and renders it to PDF, checking the
/// structure and diagnostics like the other embedded PDF tests.
fn render_css(css: &str, blocks: Vec<Block>) -> Vec<u8> {
    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    pdf
}

#[test]
fn div_text_style_applies_size_line_height_and_alignment_to_paragraphs() {
    let css = r#"
        .title {
            font-size: 24pt;
            line-height: 1.5;
            text-align: center;
            color: #123456;
        }
    "#;
    let long = (0..80)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![Block::div(
            Attr::new("", vec!["title".into()], vec![]),
            vec![para(&long)],
        )],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    assert!(stream.contains("24 Tf"), "missing 24pt size:\n{stream}");
    let (x, _) = text_xy(stream, "word0").expect("first word");
    assert!(x > 72.0 + 10.0, "centered line starts at {x}");
    let (_, y0) = text_xy(stream, "word0").expect("first word");
    let (_, y1) = text_xy(stream, "word79").expect("last word");
    let lines = ((y0 - y1) / (24.0 * 1.5)).round();
    assert!(
        lines >= 1.0 && ((y0 - y1) - lines * 36.0).abs() < 0.2,
        "line height should follow 24pt * 1.5, y0={y0}, y1={y1}"
    );
}

#[test]
fn a_heading_size_and_line_height_stay_in_the_range_of_the_engine() {
    let heading = |rule: &str| {
        let blocks = vec![header(1, "a", "Topic"), para("Body")];
        let pdf = render_css(&format!("h1 {{ {rule} }}"), blocks);
        let stream = content_streams(&pdf).concat();
        let before = &stream[..stream.find("(Topic)").expect("the heading")];
        let size = before[..before.rfind(" Tf").expect("a font")]
            .rsplit(' ')
            .next()
            .and_then(|size| size.parse::<f64>().ok());
        let (_, top) = text_xy(&stream, "Topic").expect("the heading");
        let (_, below) = text_xy(&stream, "Body").expect("the text");
        (size.expect("a size"), top - below)
    };
    for (rule, size) in [
        ("font-size: 0pt; line-height: 0", 4.0),
        ("font-size: 0.001em", 4.0),
        ("font-size: 900pt", 96.0),
        ("font-size: 30pt", 30.0),
    ] {
        assert_eq!(heading(rule).0, size, "{rule}");
    }
    let (_, flat) = heading("font-size: 20pt; line-height: 0; margin-bottom: 0");
    assert!(flat > 9.0, "the text covers the heading: {flat}");
    let (_, tall) = heading("font-size: 20pt; line-height: 1000; margin-bottom: 0");
    assert!((20.0..90.0).contains(&tall), "{tall}");
}

#[test]
fn div_four_sided_padding_and_single_side_borders_apply() {
    let css = r#"
        .frame {
            padding-top: 20pt;
            padding-right: 30pt;
            padding-bottom: 10pt;
            padding-left: 100pt;
            border-top: 2pt solid #ff0000;
            border-left: 3pt solid #0000ff;
            border-bottom: 1pt solid #00ff00;
            background: #eeeeee;
        }
    "#;
    let pdf = render_css(
        css,
        vec![Block::div(
            Attr::new("", vec!["frame".into()], vec![]),
            vec![para("Inside")],
        )],
    );
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    let (x, _) = text_xy(stream, "Inside").expect("inside text");
    assert!(
        (x - 172.0).abs() < 1.0,
        "left padding of 100pt should move text to x=172, got {x}"
    );
    assert!(
        stream.contains("1 0 0 RG"),
        "missing red top border:\n{stream}"
    );
    assert!(
        stream.contains("0 0 1 RG"),
        "missing blue left border:\n{stream}"
    );
    assert!(
        stream.contains("0 1 0 RG"),
        "missing green bottom border:\n{stream}"
    );
}

#[test]
fn string_set_literal_feeds_the_running_header() {
    let css = r#"
        @page {
            margin: 72pt;
            @top-right { content: string(run); }
        }
        .cover { break-after: page; }
        .toc { page: toc; string-set: run "BOOK-TITLE"; break-after: page; }
    "#;
    let pdf = render_css(
        css,
        vec![
            Block::div(
                Attr::new("", vec!["cover".into()], vec![]),
                vec![para("CoverText")],
            ),
            Block::div(
                Attr::new("", vec!["toc".into()], vec![]),
                vec![para("ContentsText")],
            ),
            para("BodyText"),
        ],
    );
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 3, "{pages:?}");
    assert!(
        !pages[0].contains("BOOK-TITLE"),
        "literal string must start on its page: {}",
        pages[0]
    );
    assert!(
        pages[1].contains("(BOOK-TITLE) Tj"),
        "toc header should show the literal: {}",
        pages[1]
    );
}

#[test]
fn paragraph_margins_collapse_with_heading_margins_and_links_take_css_color() {
    let css = r#"
        p { margin: 0 0 60pt; }
        h1 { margin: 5pt 0 4pt; }
        a { color: #ff0000; }
    "#;
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            para("FirstLine"),
            header(1, "", "HeadingLine"),
            para("SecondLine"),
            Block::Para(vec![link("https://example.com/", "Redlink")]),
        ],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];
    let (_, first_y) = text_xy(stream, "FirstLine").expect("first paragraph");
    let (_, heading_y) = text_xy(stream, "HeadingLine").expect("heading");
    assert!(
        first_y - heading_y > 80.0,
        "p margin-bottom 60pt should collapse with h1 margin-top 5pt, got gap {}",
        first_y - heading_y
    );
    let red_line = stream
        .lines()
        .find(|line| line.contains("Redlink"))
        .expect("link text line");
    assert!(
        red_line.contains("1 0 0 rg"),
        "link should use the CSS color: {red_line}"
    );
}
