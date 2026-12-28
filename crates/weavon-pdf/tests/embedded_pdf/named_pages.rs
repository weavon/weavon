use super::*;

/// Renders a document with a style sheet and returns the text of each page,
/// read from the decompressed content streams in page order.
fn render_pages_with_css(document: &Pandoc, css: &str) -> Vec<String> {
    render_boxes_and_pages(document, css)
        .into_iter()
        .map(|(_, page)| page)
        .collect()
}

/// Returns the `/MediaBox` and the content of each page.
fn render_boxes_and_pages(document: &Pandoc, css: &str) -> Vec<(String, String)> {
    let options = EmbeddedPdfOptions {
        css: Some(css.to_owned()),
        ..EmbeddedPdfOptions::default()
    };
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(document, &options, &mut context).unwrap();
    check_structure(&pdf);
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let inflated = String::from_utf8_lossy(&inflate_streams(&pdf)).into_owned();
    let maps = unicode_maps(&inflated);
    let file = decode_with(&maps, &inflated);
    let mut pages = Vec::new();
    let mut rest = file.as_str();
    while let Some(at) = rest.find("/Type /Page /") {
        let dict = &rest[at..rest[at..].find(" 0 obj").map_or(rest.len(), |e| at + e)];
        if let Some(contents_at) = dict.find("/Contents ") {
            let number: String = dict[contents_at + "/Contents ".len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            let media_box = dict
                .split("/MediaBox [")
                .nth(1)
                .and_then(|rest| rest.split(']').next());
            if let Some(stream) = stream_of(&file, &number) {
                pages.push((media_box.unwrap_or_default().to_owned(), stream));
            }
        }
        rest = &rest[at + 1..];
    }
    pages
}

/// Returns the decompressed body of object `number` when it is a stream.
fn stream_of(file: &str, number: &str) -> Option<String> {
    let object = object_body(file, number)?;
    let body = object.as_str();
    let stream_at = body.find("stream")? + "stream".len();
    let end_at = body[stream_at..].find("endstream")?;
    Some(body[stream_at..stream_at + end_at].to_owned())
}

fn page_break_div(class: &str, text: &str) -> Block {
    Block::div(Attr::new("", vec![class.into()], vec![]), vec![para(text)])
}

/// A div that starts on a new page and carries the CSS `page` name `class`.
fn named_page_div(class: &str, text: &str) -> Block {
    Block::div(
        Attr::new(
            "",
            vec![class.into()],
            vec![("style".into(), "break-before: page".into())],
        ),
        vec![para(text)],
    )
}

#[test]
fn named_pages_print_independent_page_counters() {
    let css = r#"
        @page { margin: 72pt; @bottom-center { content: counter(page); } }
        @page cover { @bottom-center { content: counter(page, upper-alpha); } }
        @page toc { @bottom-center { content: counter(page, upper-roman); } }
        .cover { page: cover; }
        .toc { page: toc; }
        .body { page: body; }
        .cover, .toc { break-after: page; }
        @page cover:first { counter-reset: page 1; }
        @page toc:first { counter-reset: page 1; }
        @page body:first { counter-reset: page 1; }
    "#;
    let document = doc(
        &[],
        vec![
            page_break_div("cover", "CoverPage"),
            named_page_div("toc", "ContentsOne"),
            named_page_div("toc", "ContentsTwo"),
            named_page_div("body", "BodyOne"),
            named_page_div("body", "BodyTwo"),
        ],
    );
    let pages = render_pages_with_css(&document, css);
    assert_eq!(pages.len(), 5, "{pages:?}");
    let footer = |index: usize| {
        let text = &pages[index];
        let start = text.rfind(" Tf (").map_or(0, |i| i + " Tf (".len());
        text[start..].split(')').next().unwrap_or("").to_owned()
    };
    assert_eq!(footer(0), "A");
    assert_eq!(footer(1), "I");
    assert_eq!(footer(2), "II");
    assert_eq!(footer(3), "1");
    assert_eq!(footer(4), "2");
}

#[test]
fn a_named_page_rule_places_the_text_of_the_page_that_it_names() {
    // The cover rule gives the cover page its size and its top margin. The
    // body page that follows keeps the size and the margin of `@page`.
    let css = r#"
        @page { size: letter; margin: 72pt; }
        @page cover { size: A5; margin: 36pt; }
        .cover { page: cover; }
        .body { page: body; }
    "#;
    let document = doc(
        &[],
        vec![
            page_break_div("cover", "CoverText"),
            named_page_div("body", "BodyText"),
        ],
    );
    let pages = render_pages_with_css(&document, css);
    assert_eq!(pages.len(), 2, "{pages:?}");
    let (_, cover_y) = text_xy(&pages[0], "CoverText").expect("the cover text");
    let (_, body_y) = text_xy(&pages[1], "BodyText").expect("the body text");
    // The first baseline is the same distance below the top margin on both
    // pages. The top margin is at 595.28 - 36 on the A5 cover page and at
    // 792 - 72 on the letter page.
    let cover_drop = 595.28 - 36.0 - cover_y;
    let body_drop = 792.0 - 72.0 - body_y;
    assert!(
        cover_drop > 0.0 && cover_drop < 20.0,
        "cover text at y={cover_y}"
    );
    assert!(
        (cover_drop - body_drop).abs() < 0.01,
        "cover text at y={cover_y}, body text at y={body_y}"
    );
}

#[test]
fn group_pages_counts_the_current_named_group() {
    let css = r#"
        @page { margin: 72pt; @bottom-center { content: counter(page) " / " counter(group-pages); } }
        .body { page: body; }
        .plain { break-before: page; }
    "#;
    let document = doc(
        &[],
        vec![
            named_page_div("body", "BodyOne"),
            named_page_div("body", "BodyTwo"),
            page_break_div("plain", "Plain"),
        ],
    );
    let pages = render_pages_with_css(&document, css);
    assert_eq!(pages.len(), 3, "{pages:?}");
    let footer = |index: usize| {
        let text = &pages[index];
        let start = text.rfind(" Tf (").map_or(0, |i| i + " Tf (".len());
        text[start..].split(')').next().unwrap_or("").to_owned()
    };
    assert_eq!(footer(0), "1 / 2");
    assert_eq!(footer(1), "2 / 2");
    // A block without a `page` property is on a page without a name, so the
    // body group ends before it and the count is of all pages.
    assert_eq!(footer(2), "3 / 3");
}

#[test]
fn a_named_group_that_spans_pages_counts_on_when_the_name_starts_again() {
    let css = r#"
        @page { margin: 72pt; @bottom-center { content: counter(page); } }
        .body { page: body; }
        @page body:first { counter-reset: page 1; }
    "#;
    let long: Vec<Block> = (0..120).map(|i| para(&format!("Line {i}"))).collect();
    let document = doc(
        &[],
        vec![
            Block::div(Attr::new("", vec!["body".into()], vec![]), long),
            named_page_div("body", "Last"),
        ],
    );
    let pages = render_pages_with_css(&document, css);
    assert!(pages.len() >= 3, "{}", pages.len());
    let footer = |index: usize| {
        let text = &pages[index];
        let start = text.rfind(" Tf (").map_or(0, |i| i + " Tf (".len());
        text[start..].split(')').next().unwrap_or("").to_owned()
    };
    for index in 0..pages.len() {
        assert_eq!(footer(index), (index + 1).to_string(), "page {index}");
    }
}

#[test]
fn group_pages_counts_every_page_of_a_group_that_spans_pages() {
    let css = r#"
        @page { margin: 72pt; @bottom-center { content: counter(page) " / " counter(group-pages); } }
        .body { page: body; }
    "#;
    let long: Vec<Block> = (0..120).map(|i| para(&format!("Line {i}"))).collect();
    let document = doc(
        &[],
        vec![Block::div(Attr::new("", vec!["body".into()], vec![]), long)],
    );
    let pages = render_pages_with_css(&document, css);
    assert!(pages.len() >= 2, "{}", pages.len());
    let footer = |index: usize| {
        let text = &pages[index];
        let start = text.rfind(" Tf (").map_or(0, |i| i + " Tf (".len());
        text[start..].split(')').next().unwrap_or("").to_owned()
    };
    for index in 0..pages.len() {
        let expected = format!("{} / {}", index + 1, pages.len());
        assert_eq!(footer(index), expected, "page {index}");
    }
}

#[test]
fn target_counter_reads_the_page_counter_of_the_target_group() {
    let css = r#"
        .toc { page: toc; break-after: page; }
        .body { page: body; break-before: page; }
        .toc a::after { content: " p." target-counter(attr(href), page, upper-roman); }
        @page toc:first { counter-reset: page 1; }
        @page body:first { counter-reset: page 1; }
    "#;
    let toc = Block::div(
        Attr::new("", vec!["toc".into()], vec![]),
        vec![Block::Para(vec![link("#intro", "Intro")])],
    );
    let body = Block::div(
        Attr::new("", vec!["body".into()], vec![]),
        vec![header(1, "intro", "Introduction")],
    );
    let document = doc(&[], vec![toc, body]);
    let pages = render_pages_with_css(&document, css);
    assert_eq!(pages.len(), 2, "{pages:?}");
    // The body group restarts the page counter, so the entry prints I.
    assert!(pages[0].contains("(Intro p.I) Tj"), "{}", pages[0]);
}

#[test]
fn stylesheets_without_named_pages_keep_the_document_page_count() {
    let css = r#"
        @page { margin: 72pt; @bottom-center { content: "Page " counter(page) " of " counter(pages); } }
        .part { break-after: page; }
    "#;
    let document = doc(
        &[],
        vec![
            page_break_div("part", "One"),
            page_break_div("part", "Two"),
            page_break_div("part", "Three"),
        ],
    );
    let pages = render_pages_with_css(&document, css);
    assert_eq!(pages.len(), 3, "{pages:?}");
    for (index, page) in pages.iter().enumerate() {
        let expected = format!("Page {} of 3", index + 1);
        assert!(page.contains(&expected), "{expected:?} not in {page:?}");
    }
}

#[test]
fn named_page_rules_do_not_leak_margins_across_multipass_target_counter() {
    let css = r#"
        @page { size: 420pt 600pt; margin: 50pt; }
        @page cover { size: 420pt 600pt; margin: 80pt 20pt 20pt 20pt; }
        @page toc { size: 420pt 600pt; margin: 50pt 100pt 50pt 100pt; }
        .cover { page: cover; break-after: page; }
        .toc { page: toc; break-after: page; }
        .toc a::after { content: " " target-counter(attr(href), page); }
        .body { page: body; }
    "#;
    let document = doc(
        &[],
        vec![
            Block::div(
                Attr::new("", vec!["cover".into()], vec![]),
                vec![para("CoverMark")],
            ),
            Block::div(
                Attr::new("", vec!["toc".into()], vec![]),
                vec![Block::Para(vec![link("#body", "ToBody")])],
            ),
            Block::div(
                Attr::new("body", vec!["body".into()], vec![]),
                vec![para("BodyMark")],
            ),
        ],
    );
    let pages = render_pages_with_css(&document, css);
    assert_eq!(pages.len(), 3, "{pages:?}");
    let (cover_x, cover_y) = text_xy(&pages[0], "CoverMark").expect("cover text");
    assert!(
        (cover_x - 20.0).abs() < 1.0,
        "cover left margin should be 20pt, got {cover_x}"
    );
    let cover_drop = 600.0 - 80.0 - cover_y;
    assert!(
        cover_drop > 0.0 && cover_drop < 20.0,
        "cover top margin shifted twice: y={cover_y}"
    );
    let (toc_x, _) = text_xy(&pages[1], "ToBody").expect("toc text");
    assert!(
        (toc_x - 100.0).abs() < 1.0,
        "toc left margin should be 100pt, got {toc_x}"
    );
    let (body_x, _) = text_xy(&pages[2], "BodyMark").expect("body text");
    assert!(
        (body_x - 50.0).abs() < 1.0,
        "body left margin should be 50pt, got {body_x}"
    );
}

#[test]
fn a_heading_in_a_list_keeps_the_table_of_contents_anchor_of_its_own_page() {
    // The list heading is drawn but not listed. The body heading has no id,
    // so its anchor comes from the shared heading order, and the entry must
    // print the page where the heading is drawn, not the list heading page.
    let css = r##"
        h1 { break-before: page; }
    "##;
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            Block::BulletList(vec![vec![header(1, "", "Hidden")]]),
            header(1, "", "Chapter One"),
            para("Body text."),
        ],
    );
    let mut writer_options = WriterOptions::default();
    writer_options.table_of_contents = true;
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf_from_writer_options(&document, &writer_options, &mut ctx).unwrap();
    check_structure(&pdf);
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 3, "contents and two chapter pages");
    let chapter_page = pages
        .iter()
        .position(|page| page.contains("Chapter One") && page.contains("Body text"))
        .expect("the chapter page");
    let contents = pages.first().expect("the contents page").clone();
    // The entry prints its page number right after the ` … ` text.
    let printed = contents
        .split("( \u{2026} ")
        .nth(1)
        .and_then(|tail| tail.split(')').next())
        .and_then(|digits| digits.parse::<usize>().ok())
        .unwrap_or_else(|| panic!("no page number in {contents}"));
    assert_eq!(printed, chapter_page + 1, "{contents}");
}

#[test]
fn a_named_page_in_the_middle_of_a_page_starts_a_new_page_and_ends_with_its_box() {
    let css = r#"
        @page { size: 595pt 842pt; margin: 72pt; }
        @page wide { size: 842pt 595pt; }
        .wide { page: wide; }
    "#;
    let document = doc(
        &[],
        vec![
            para("Before"),
            page_break_div("wide", "Middle"),
            para("After"),
        ],
    );
    let pages = render_boxes_and_pages(&document, css);
    let found: Vec<(&str, &str)> = pages
        .iter()
        .map(|(media_box, page)| {
            let text = ["Before", "Middle", "After"]
                .into_iter()
                .find(|text| page.contains(&format!("({text})")))
                .unwrap_or("");
            (media_box.as_str(), text)
        })
        .collect();
    assert_eq!(
        found,
        [
            ("0 0 595 842", "Before"),
            ("0 0 842 595", "Middle"),
            ("0 0 595 842", "After")
        ]
    );
    for ((media_box, page), text) in pages.iter().zip(["Before", "Middle", "After"]) {
        let height: f64 = media_box.rsplit(' ').next().unwrap().parse().unwrap();
        let (_, y) = text_xy(page, text).unwrap();
        assert!(
            y > 0.0 && y < height - 72.0,
            "{text} at y={y} on a page {height}pt high"
        );
    }
}

#[test]
fn a_named_page_at_the_end_adds_no_blank_page() {
    let css = r#"
        @page wide { size: 842pt 595pt; }
        .wide { page: wide; }
    "#;
    let document = doc(&[], vec![para("Before"), page_break_div("wide", "Last")]);
    let pages = render_boxes_and_pages(&document, css);
    assert_eq!(pages.len(), 2, "{pages:?}");
    assert!(pages[1].1.contains("(Last)"), "{pages:?}");
}

#[test]
fn a_first_except_string_stays_off_the_page_that_sets_it() {
    let css = "h1 { string-set: chapter content(); break-before: page } \
               @page { @top-left { content: \"[\" string(chapter, first-except) \"]\" } }";
    let document = doc(
        &[],
        vec![
            header(1, "one", "Alpha"),
            para("start"),
            page_break_div("more", "middle"),
            header(1, "two", "Beta"),
        ],
    );
    let css = format!("{css} .more {{ break-before: page }}");
    let pages = render_pages_with_css(&document, &css);
    let heads: Vec<&str> = pages
        .iter()
        .map(|page| {
            if page.contains("[Alpha]") {
                "Alpha"
            } else {
                ""
            }
        })
        .collect();
    assert_eq!(heads, ["", "Alpha", ""]);
    assert!(pages[0].contains("([]) Tj") && pages[2].contains("([]) Tj"));
}
