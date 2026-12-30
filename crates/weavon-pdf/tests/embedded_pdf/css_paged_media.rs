use super::*;

/// Extracts `(x, y)` from the first `Td` text line matching `needle` in a
/// decoded page content stream.
pub(super) fn find_text_xy(stream: &str, needle: &str) -> Option<(f64, f64)> {
    for line in stream.lines() {
        if !line.contains(needle) {
            continue;
        }
        if let Some((before, _)) = line.split_once(" Td ") {
            let nums: Vec<f64> = before
                .split_whitespace()
                .rev()
                .take(2)
                .filter_map(|t| t.parse::<f64>().ok())
                .collect();
            if let [y, x] = nums[..] {
                return Some((x, y));
            }
        }
    }
    None
}

/// Collects all `/MediaBox [0 0 w h]` dimensions from the PDF text, in page order.
pub(super) fn media_boxes(pdf: &[u8]) -> Vec<(f64, f64)> {
    let file = String::from_utf8_lossy(pdf);
    let mut out = Vec::new();
    let mut rest = file.as_ref();
    while let Some(pos) = rest.find("/Type /Page ") {
        let slice = &rest[pos..];
        let end = slice.find(">>").unwrap_or(slice.len());
        let dict = &slice[..end];
        if let Some(mb) = dict.find("/MediaBox [") {
            let inner = &dict[mb + 11..];
            if let Some(close) = inner.find(']') {
                let nums: Vec<f64> = inner[..close]
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f64>().ok())
                    .collect();
                if let [_, _, w, h] = nums[..] {
                    out.push((w, h));
                }
            }
        }
        rest = &rest[pos + 12..];
    }
    out
}

#[test]
fn css_paged_media_first_left_right_margins_and_margin_boxes() {
    let css = r#"
        @page {
            size: letter;
            margin: 72pt 54pt;
            @bottom-center {
                content: "Page " counter(page) " of " counter(pages);
                font-size: 9pt;
            }
        }
        @page :first {
            size: A4 landscape;
            margin-top: 120pt;
            @top-left { content: none; }
            @top-right { content: none; }
            @bottom-center { content: none; }
        }
        @page :left {
            margin: 72pt 54pt 72pt 96pt;
            @top-left {
                content: "Even " counter(page);
                border-bottom: 0.5pt solid #888;
            }
            @top-right { content: string(chapter); }
        }
        @page :right {
            margin: 72pt 96pt 72pt 54pt;
            @top-left { content: string(chapter); }
            @top-right { content: "Odd " counter(page); }
        }
        h1 {
            string-set: chapter content(text);
            break-before: page;
        }
    "#;
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            para("CoverFirstPageBody"),
            header(1, "ch1", "Chapter One"),
            para("EvenPageBodyText"),
            header(1, "ch2", "Chapter Two"),
            para("OddPageBodyText"),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));

    let boxes = media_boxes(&pdf);
    assert_eq!(boxes.len(), 3, "expected 3 pages, got {boxes:?}");
    // Page 1: A4 landscape (841.89 x 595.28).
    assert!((boxes[0].0 - 841.89).abs() < 0.1 && (boxes[0].1 - 595.28).abs() < 0.1);
    // Page 2 & 3: US Letter (612 x 792).
    assert!((boxes[1].0 - 612.0).abs() < 0.1 && (boxes[1].1 - 792.0).abs() < 0.1);
    assert!((boxes[2].0 - 612.0).abs() < 0.1 && (boxes[2].1 - 792.0).abs() < 0.1);

    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 3);

    // Page 1 (:first): no header/footer pagination artifacts, top margin 120pt -> y < 595.28 - 120.
    assert!(
        !pages[0].contains("/Subtype /Header") && !pages[0].contains("/Subtype /Footer"),
        "page 1 should suppress header and footer:\n{}",
        pages[0]
    );
    let (_, p1_y) = find_text_xy(&pages[0], "CoverFirstPageBody").expect("page 1 body");
    assert!(
        p1_y < 595.28 - 120.0,
        "page 1 top margin 120pt should push body below 475.28, got {p1_y}"
    );

    // Page 2 (:left): margin-left 96pt, header has "Even 2" + "Chapter One" + border rule, footer has "Page 2 of 3".
    assert!(pages[1].contains("/Artifact <</Type /Pagination /Subtype /Header>> BDC"));
    assert!(pages[1].contains("/Artifact <</Type /Pagination /Subtype /Footer>> BDC"));
    assert!(pages[1].contains("(Even 2) Tj"), "page 2:\n{}", pages[1]);
    assert!(
        pages[1].contains("(Chapter One) Tj"),
        "page 2:\n{}",
        pages[1]
    );
    assert!(
        pages[1].contains("(Page 2 of 3) Tj"),
        "page 2:\n{}",
        pages[1]
    );
    let (p2_x, _) = find_text_xy(&pages[1], "EvenPageBodyText").expect("page 2 body");
    assert!(
        (p2_x - 96.0).abs() < 1.5,
        "page 2 (:left) body X should be ~96pt, got {p2_x}"
    );

    // Page 3 (:right): margin-left 54pt, header has "Chapter Two" + "Odd 3", footer has "Page 3 of 3".
    assert!(pages[2].contains("(Odd 3) Tj"), "page 3:\n{}", pages[2]);
    assert!(
        pages[2].contains("(Chapter Two) Tj"),
        "page 3:\n{}",
        pages[2]
    );
    assert!(
        pages[2].contains("(Page 3 of 3) Tj"),
        "page 3:\n{}",
        pages[2]
    );
    let (p3_x, _) = find_text_xy(&pages[2], "OddPageBodyText").expect("page 3 body");
    assert!(
        (p3_x - 54.0).abs() < 1.5,
        "page 3 (:right) body X should be ~54pt, got {p3_x}"
    );
}

#[test]
fn css_target_counter_resolves_exact_toc_and_cross_reference_pages() {
    let css = r##"
        .toc a::after {
            content: " ... " target-counter(attr(href), page);
        }
        a.xref::after {
            content: " (page " target-counter(attr(href url), page) ")";
        }
        h1 { break-before: page; }
    "##;
    let toc_div = Block::div(
        Attr::new("toc", vec!["toc".into()], vec![]),
        vec![
            Block::Para(vec![link("#intro", "Introduction")]),
            Block::Para(vec![link("#methods", "Methods")]),
            Block::Para(vec![link("#results", "Results")]),
        ],
    );
    let xref_link = Inline::link(
        Attr::new("", vec!["xref".into()], vec![]),
        words("See Results"),
        Target::new("#results", ""),
    );
    let filler = "Filler paragraph to keep each chapter clearly separated across pages. ";
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            para("Table of Contents"),
            toc_div,
            header(1, "intro", "Introduction"),
            Block::Para(vec![xref_link]),
            para(filler),
            header(1, "methods", "Methods"),
            para(filler),
            header(1, "results", "Results"),
            para("Final findings appear here."),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));

    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 4, "expected TOC + 3 chapter pages");

    // Locate the exact 1-based page where each chapter heading lands (pages 2..=4).
    let find_heading_page = |needle: &str| -> usize {
        pages
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(idx, s)| s.contains(needle).then_some(idx + 1))
            .expect("chapter heading page")
    };
    let p_intro = find_heading_page("(Introduction) Tj");
    let p_methods = find_heading_page("(Methods) Tj");
    let p_results = find_heading_page("(Results) Tj");
    assert_eq!((p_intro, p_methods, p_results), (2, 3, 4));

    // Verify Page 1 TOC rendered exact target page numbers for every chapter.
    let toc_stream = &pages[0];
    assert!(
        toc_stream.contains("Introduction") && toc_stream.contains(&format!("({p_intro}) Tj"))
            || toc_stream.contains(&format!("Introduction ... {p_intro}")),
        "TOC missing intro page {p_intro}:\n{toc_stream}"
    );
    assert!(
        toc_stream.contains("Methods") && toc_stream.contains(&format!("({p_methods}) Tj"))
            || toc_stream.contains(&format!("Methods ... {p_methods}")),
        "TOC missing methods page {p_methods}:\n{toc_stream}"
    );
    assert!(
        toc_stream.contains("Results") && toc_stream.contains(&format!("({p_results}) Tj"))
            || toc_stream.contains(&format!("Results ... {p_results}")),
        "TOC missing results page {p_results}:\n{toc_stream}"
    );

    // Verify cross-reference on Page 2 rendered exact Results page number.
    assert!(
        pages[1].contains(&format!("See Results \\(page {p_results}\\)")),
        "cross-reference on page 2 missing page {p_results}:\n{}",
        pages[1]
    );

    // Also verify via the PDF reader's text extraction.
    let plain = extracted_text(&pdf);
    assert!(
        plain.contains(&format!("Introduction ... {p_intro}")),
        "extracted text missing TOC entry for intro:\n{plain}"
    );
    assert!(
        plain.contains(&format!("Methods ... {p_methods}")),
        "extracted text missing TOC entry for methods:\n{plain}"
    );
    assert!(
        plain.contains(&format!("Results ... {p_results}")),
        "extracted text missing TOC entry for results:\n{plain}"
    );
    assert!(
        plain.contains(&format!("See Results (page {p_results})")),
        "extracted text missing cross-ref:\n{plain}"
    );
}

/// Returns the x position of the first text object of `stream` that shows
/// `needle` as part of its decoded text.
fn text_x_of(stream: &str, needle: &str) -> Option<f64> {
    stream
        .lines()
        .filter(|line| line.contains(&format!("({needle}) Tj")))
        .filter_map(|line| {
            let (before, _) = line.split_once(" Td ")?;
            let mut nums = before.split_whitespace().rev();
            let _y: f64 = nums.next()?.parse().ok()?;
            nums.next()?.parse().ok()
        })
        .next()
}

/// Returns the x position of the last text object of `stream` that shows
/// `needle` as part of its decoded text.
fn last_text_x_of(stream: &str, needle: &str) -> Option<f64> {
    stream
        .lines()
        .rev()
        .filter(|line| line.contains(&format!("({needle}) Tj")))
        .filter_map(|line| {
            let (before, _) = line.split_once(" Td ")?;
            let mut nums = before.split_whitespace().rev();
            let _y: f64 = nums.next()?.parse().ok()?;
            nums.next()?.parse().ok()
        })
        .next()
}

#[test]
fn css_leader_fills_the_gap_and_right_aligns_toc_page_numbers() {
    // The engine's table of contents has no ancestor class, so the rule targets
    // the bare `a` element.
    let css = r##"
        a::after {
            content: leader('.') target-counter(attr(href), page);
        }
        h1 { break-before: page; }
    "##;
    let filler = "Filler paragraph to keep each chapter clearly separated across pages. ";
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            header(1, "intro", "Introduction"),
            para(filler),
            header(1, "results", "Results"),
            para("Final findings appear here."),
        ],
    );
    let mut writer_options = WriterOptions::default();
    writer_options.table_of_contents = true;
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf_from_writer_options(&document, &writer_options, &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 3, "expected TOC + 2 chapter pages");
    let toc = &pages[0];
    // The fixed ellipsis of the plain table of contents must not appear.
    assert!(
        !toc.contains('\u{2026}'),
        "leader table of contents keeps the fixed ellipsis:\n{toc}"
    );

    // Letter pages have 72pt margins, so the content box ends at x = 540.
    let (width, _) = media_boxes(&pdf).first().copied().expect("page size");
    let content_right = width - 72.0;
    for (label, page_number) in [("Introduction", "2"), ("Results", "3")] {
        let label_x = text_x_of(toc, label).expect("toc label");
        let page_x = last_text_x_of(toc, page_number).expect("toc page number");
        // A digit of the 11-point body font is 6.12 points wide, so the page
        // number ends at the right edge of the content box.
        assert!(
            (page_x + 6.12 - content_right).abs() < 0.1,
            "{label} page number x {page_x} should sit at the right edge {content_right}:\n{toc}"
        );
        assert!(
            page_x > label_x + 100.0,
            "{label} page number x {page_x} should follow the label x {label_x}:\n{toc}"
        );
        // The dots fill the gap between the label and the page number.
        let dots_line = toc
            .lines()
            .filter(|line| line.contains(" Td ") && line.matches('.').count() >= 3)
            .filter_map(|line| {
                let (before, _) = line.split_once(" Td ")?;
                let mut nums = before.split_whitespace().rev();
                let _y: f64 = nums.next()?.parse().ok()?;
                let x: f64 = nums.next()?.parse().ok()?;
                Some((x, line.matches('.').count()))
            })
            .find(|(x, _)| *x > label_x && *x < page_x);
        let Some((dots_x, dots)) = dots_line else {
            panic!("no leader dots between {label} and its page number:\n{toc}");
        };
        assert!(
            dots >= 3 && dots_x + 20.0 < page_x,
            "{label} leader has {dots} dots from x {dots_x}:\n{toc}"
        );
    }

    // The PDF text extraction reads each entry as the label, the dots and
    // the page number.
    let plain = extracted_text(&pdf);
    for (label, page_number) in [("Introduction", '2'), ("Results", '3')] {
        let Some(start) = plain.find(label) else {
            panic!("extracted text lost {label}:\n{plain}");
        };
        let after = plain.get(start + label.len()..).unwrap_or("");
        let dots = after.chars().take_while(|&c| c == '.').count();
        let tail = after.get(dots..).unwrap_or("").trim_start();
        assert!(
            dots >= 3 && tail.starts_with(page_number),
            "extracted {label} entry should read {label}...{page_number}, got {after:?}"
        );
    }
}

fn toc_pdf(css: &str, titles: Vec<Vec<Inline>>) -> Vec<u8> {
    let mut blocks = Vec::new();
    for (index, title) in titles.into_iter().enumerate() {
        blocks.push(Block::header(
            1,
            Attr::new(format!("c{index}"), vec![], vec![]),
            title,
        ));
        blocks.push(para("Chapter text."));
    }
    let css = format!("{css} h1 {{ break-before: page; }}");
    let document = doc(&[("pdf-css", meta_text(&css))], blocks);
    let mut writer_options = WriterOptions::default();
    writer_options.table_of_contents = true;
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf_from_writer_options(&document, &writer_options, &mut ctx).unwrap();
    check_structure(&pdf);
    pdf
}

#[test]
fn a_space_leader_puts_the_toc_page_number_at_the_right_edge() {
    let pdf = toc_pdf(
        "a::after { content: leader(\" \") target-counter(attr(href), page); }",
        vec![words("Introduction"), words("Results")],
    );
    let toc = &content_streams(&pdf)[0];
    assert!(!toc.contains("..."), "a space leader draws dots:\n{toc}");
    assert!(!toc.contains('\u{2026}'), "{toc}");
    let (width, _) = media_boxes(&pdf)[0];
    for page_number in ["2", "3"] {
        let page_x = last_text_x_of(toc, page_number).expect("page number");
        assert!(
            (page_x + 6.12 - (width - 72.0)).abs() < 0.1,
            "{page_x}:\n{toc}"
        );
    }
}

#[test]
fn a_number_in_a_toc_title_keeps_the_leader() {
    let mut title = words("Part");
    title.push(Inline::Space);
    title.push(Inline::Code(Box::new((Attr::default(), "2".into()))));
    title.push(Inline::Space);
    title.extend(words("Overview"));
    let pdf = toc_pdf(
        "a::after { content: leader('.') target-counter(attr(href), page); }",
        vec![title, words("Results")],
    );
    let plain = extracted_text(&pdf);
    let start = plain.find("Overview").expect("toc title");
    let after = plain.get(start + "Overview".len()..).unwrap_or("");
    let dots = after.chars().take_while(|&c| c == '.').count();
    assert!(
        dots >= 3 && after[dots..].trim_start().starts_with('2'),
        "the entry reads {after:?}"
    );
}

#[test]
fn a_roman_page_number_gets_the_leader() {
    let css = "a::after { content: leader('.') target-counter(attr(href), page, upper-roman); } \
               h1 { break-before: page; }";
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            Block::Para(vec![link("#second", "Second")]),
            header(1, "first", "First"),
            header(1, "second", "Second chapter"),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let first = &content_streams(&pdf)[0];
    assert!(
        first.contains("..."),
        "no leader before the roman number:\n{first}"
    );
    let (width, _) = media_boxes(&pdf)[0];
    let page_x = last_text_x_of(first, "III").expect("roman page number");
    assert!(page_x > width - 72.0 - 30.0, "{page_x}:\n{first}");
}

#[test]
fn a_word_of_dots_survives_a_page_width_change() {
    let css = "@page :first { margin-right: 250pt; }";
    let mut text = Vec::new();
    for _ in 0..150 {
        text.push(Inline::Emph(words("Wait")));
        text.push(Inline::Str("...".into()));
        text.push(Inline::Emph(words("then")));
        text.push(Inline::Space);
        text.extend(words("go on with more words in this sentence."));
        text.push(Inline::Space);
    }
    let document = doc(&[("pdf-css", meta_text(css))], vec![Block::Para(text)]);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    assert!(
        content_streams(&pdf).len() >= 2,
        "the paragraph crosses a page"
    );
    let plain = extracted_text(&pdf);
    assert_eq!(plain.matches("Wait...then").count(), 150, "{plain}");
}

#[test]
fn css_break_inside_avoid_keeps_cards_intact_and_handles_oversized_blocks() {
    let css = r#"
        .card {
            break-inside: avoid;
            border: 1pt solid #666;
            padding: 8pt;
            background: #f5f5f5;
        }
    "#;
    let mut blocks: Vec<Block> = (0..26)
        .map(|i| para(&format!("Lead line {i} filling most of the first page.")))
        .collect();
    // Atomic card with 8 distinct lines: won't fit at bottom of page 1, fits on page 2.
    let card = Block::div(
        Attr::new("atomic-card", vec!["card".into()], vec![]),
        (1..=8)
            .map(|i| para(&format!("AtomicCardRow{i} keeps together.")))
            .collect(),
    );
    blocks.push(card);

    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    let pages = content_streams(&pdf);
    assert!(pages.len() >= 2, "expected at least 2 pages");
    // Zero rows of the atomic card on page 1; ALL 8 rows intact on page 2!
    for i in 1..=8 {
        let token = format!("AtomicCardRow{i}");
        assert!(
            !pages[0].contains(&token),
            "{token} should not appear on page 1"
        );
        assert!(
            pages[1].contains(&token),
            "{token} should appear intact on page 2"
        );
    }

    // Oversized block taller than one full page with `break-inside: avoid`
    // must paginate normally without infinite page breaks.
    let oversized = Block::div(
        Attr::new(
            "huge",
            vec![],
            vec![("style".into(), "page-break-inside: avoid".into())],
        ),
        (0..80)
            .map(|i| para(&format!("OversizedItem{i} spanning multiple pages safely.")))
            .collect(),
    );
    let huge_doc = doc(&[], vec![para("Intro"), oversized]);
    let mut ctx2 = Context::pure();
    let pdf2 = write_embedded_pdf(&huge_doc, &EmbeddedPdfOptions::default(), &mut ctx2).unwrap();
    check_structure(&pdf2);
    let pcount = page_count(&pdf2);
    assert!(
        (2..=10).contains(&pcount),
        "oversized break-inside: avoid block should paginate cleanly, got {pcount} pages"
    );
}

#[test]
fn css_keep_together_moves_a_display_fraction_to_the_next_page() {
    let mut blocks = vec![para("Filler paragraph."); 26];
    blocks.push(Block::div(
        Attr::new(
            "",
            vec![],
            vec![("style".into(), "break-inside: avoid".into())],
        ),
        vec![
            para("OpeningCard"),
            Block::Para(vec![math(
                weavon_ast::MathType::DisplayMath,
                r"\frac{a}{b}",
            )]),
            para("ClosingCard"),
        ],
    ));
    let pdf = write_embedded_pdf(
        &doc(&[], blocks),
        &EmbeddedPdfOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    check_structure(&pdf);
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 2);
    assert!(!pages[0].contains("OpeningCard"));
    let open = pages[1].find("OpeningCard").unwrap();
    let formula = pages[1].find("(a) Tj").unwrap();
    let close = pages[1].find("ClosingCard").unwrap();
    assert!(open < formula && formula < close, "{}", pages[1]);
}

#[test]
fn css_keep_together_ignores_hidden_inline_content() {
    let hidden = Attr::new("", vec!["hidden".into()], vec![]);
    let long = words(&"Hidden text with a substantial width. ".repeat(12));
    let middle = Block::Para(vec![
        Inline::span(hidden.clone(), long.clone()),
        Inline::link(hidden.clone(), long.clone(), Target::new("#hidden", "")),
        Inline::image(hidden, long.clone(), Target::new("hidden.svg", "")),
        Inline::raw_inline(Format("html".into()), "<span class=\"hidden\">".into()),
        math(weavon_ast::MathType::DisplayMath, r"\frac{a}{b}"),
        Inline::raw_inline(Format("html".into()), "</span>".into()),
        Inline::Str("Ordinary middle.".into()),
    ]);
    let mut blocks = vec![para("Filler paragraph."); 26];
    blocks.push(Block::div(
        Attr::new(
            "",
            vec![],
            vec![("style".into(), "break-inside: avoid".into())],
        ),
        vec![para("OpeningCard"), middle, para("ClosingCard")],
    ));
    let document = doc(
        &[("pdf-css", meta_text(".hidden { display: none; }"))],
        blocks,
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    assert!(pages[0].contains("ClosingCard"));
    assert!(!pages[0].contains("Hidden text"));
}

#[test]
fn math_alphabet_fallback_reports_once_and_preserves_actual_text() {
    let document = doc(
        &[],
        vec![
            Block::Para(vec![math(
                weavon_ast::MathType::InlineMath,
                r"\mathbb{R} \cdot \mathbb{R}",
            )]),
            Block::Para(vec![math(weavon_ast::MathType::InlineMath, r"\mathbb{R}")]),
        ],
    );
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    assert_eq!(codes(&context), ["W_PDF_MATH_ALPHABET_FALLBACK"]);
    assert!(context.diagnostics()[0].message.contains('ℝ'));
    let body = text(&pdf);
    assert_eq!(
        body.matches("/Span << /ActualText <FEFF211D> >> BDC ")
            .count(),
        3
    );
    assert!(body.contains("/Span << /ActualText <FEFF22C5> >> BDC "));
}

#[test]
fn css_flexbox_card_grid_wraps_stretches_and_tags_links() {
    let css = r#"
        .grid {
            display: flex;
            flex-wrap: wrap;
            gap: 12pt;
            justify-content: space-between;
            align-items: stretch;
        }
        .card {
            flex: 0 0 calc(50% - 6pt);
            padding: 8pt;
            border: 1pt solid #444;
            border-radius: 6pt;
            background: #f4f6f8;
            break-inside: avoid;
        }
    "#;
    let card1 = Block::div(
        Attr::new("c1", vec!["card".into()], vec![]),
        vec![
            para("CardOneTitle"),
            Block::Para(vec![link("#details", "ReadMoreLink")]),
        ],
    );
    let card2 = Block::div(
        Attr::new("c2", vec!["card".into()], vec![]),
        vec![
            para("CardTwoTitle"),
            para("Extra line one inside the taller second card."),
            para("Extra line two inside the taller second card."),
            para("Extra line three inside the taller second card."),
            para("Extra line four inside the taller second card."),
        ],
    );
    let card3 = Block::div(
        Attr::new("c3", vec!["card".into()], vec![]),
        vec![para("CardThreeRowTwo")],
    );
    let grid = Block::div(
        Attr::new("cards", vec!["grid".into()], vec![]),
        vec![card1, card2, card3],
    );
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![grid, header(2, "details", "Details Section")],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));

    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let stream = &pages[0];

    // Verify Card 1 and Card 2 are side-by-side at the same top Y, and Card 3 wrapped to row 2.
    let (c1_x, c1_y) = find_text_xy(stream, "CardOneTitle").expect("card 1");
    let (c2_x, c2_y) = find_text_xy(stream, "CardTwoTitle").expect("card 2");
    let (c3_x, c3_y) = find_text_xy(stream, "CardThreeRowTwo").expect("card 3");
    assert!(
        (c1_y - c2_y).abs() < 0.5,
        "card 1 and card 2 should share row 1 top Y: {c1_y} vs {c2_y}"
    );
    assert!(
        c2_x > c1_x + 200.0,
        "card 2 should sit to the right of card 1: {c1_x} vs {c2_x}"
    );
    assert!(
        (c3_x - c1_x).abs() < 1.0,
        "card 3 should wrap back to left column X: {c3_x} vs {c1_x}"
    );
    assert!(
        c3_y < c2_y - 60.0,
        "card 3 should sit below tall card 2 on row 2: {c3_y} vs {c2_y}"
    );

    // Verify rounded-rect curves (` c `) and equalized stretched card bottom Y for Row 1!
    // Each rounded card stroke line ends with ` c h S` and starts with `... RG 1 w x0 y0 m`.
    let mut stroke_bottoms: Vec<f64> = Vec::new();
    for line in stream.lines() {
        if line.contains(" RG 1 w ") && line.ends_with(" c h S") {
            let after_w = line.split_once(" RG 1 w ").map(|(_, r)| r).unwrap_or("");
            let tokens: Vec<&str> = after_w.split_whitespace().collect();
            if tokens.len() >= 3
                && tokens[2] == "m"
                && let Ok(bottom_y) = tokens[1].parse::<f64>()
            {
                stroke_bottoms.push(bottom_y);
            }
        }
    }
    assert_eq!(
        stroke_bottoms.len(),
        3,
        "expected 3 rounded-border cards, found {stroke_bottoms:?}"
    );
    assert!(
        (stroke_bottoms[0] - stroke_bottoms[1]).abs() < 0.05,
        "stretched row 1 cards should share identical bottom border Y: {stroke_bottoms:?}"
    );
    assert!(
        stroke_bottoms[2] < stroke_bottoms[0] - 10.0,
        "row 2 card should sit below row 1 bottom: {stroke_bottoms:?}"
    );

    // Verify internal link inside Card 1 produced a live PDF link annotation.
    let full = text(&pdf);
    assert!(
        full.contains("/Subtype /Link") && full.contains("/Dest ["),
        "link inside flex card should produce a PDF /Dest annotation"
    );
}

#[test]
fn css_flexbox_inline_directions_and_justify_modes() {
    let center_row = Block::div(
        Attr::new(
            "row-center",
            vec![],
            vec![(
                "style".into(),
                "display: flex; justify-content: center; gap: 10pt; align-items: flex-start".into(),
            )],
        ),
        vec![
            Block::div(
                Attr::new(
                    "",
                    vec![],
                    vec![(
                        "style".into(),
                        "width: 100pt; border: 1pt solid #333; padding: 4pt".into(),
                    )],
                ),
                vec![para("CenteredA")],
            ),
            Block::div(
                Attr::new(
                    "",
                    vec![],
                    vec![(
                        "style".into(),
                        "width: 100pt; border: 1pt solid #333; padding: 4pt".into(),
                    )],
                ),
                vec![para("CenteredB")],
            ),
        ],
    );
    let end_row = Block::div(
        Attr::new(
            "row-end",
            vec![],
            vec![(
                "style".into(),
                "display: flex; justify-content: flex-end; gap: 10pt".into(),
            )],
        ),
        vec![Block::div(
            Attr::new(
                "",
                vec![],
                vec![("style".into(), "width: 120pt; padding: 4pt".into())],
            ),
            vec![para("RightAlignedCard")],
        )],
    );
    let col_flex = Block::div(
        Attr::new(
            "col-stack",
            vec![],
            vec![(
                "style".into(),
                "display: flex; flex-direction: column; row-gap: 16pt".into(),
            )],
        ),
        vec![
            Block::div(Attr::default(), vec![para("ColItemOne")]),
            Block::div(Attr::default(), vec![para("ColItemTwo")]),
        ],
    );
    let document = doc(&[], vec![center_row, end_row, col_flex]);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    let pages = content_streams(&pdf);
    let stream = &pages[0];

    // US Letter default content box: x=72..540 (w=468). Centered 210pt group starts at ~72 + (468-210)/2 = 201pt.
    let (ca_x, ca_y) = find_text_xy(stream, "CenteredA").expect("CenteredA");
    let (cb_x, cb_y) = find_text_xy(stream, "CenteredB").expect("CenteredB");
    assert!((ca_y - cb_y).abs() < 0.5);
    assert!(
        ca_x > 195.0 && ca_x < 215.0,
        "expected centered x ~205, got {ca_x}"
    );
    assert!(
        cb_x > ca_x + 100.0,
        "CenteredB should sit to the right of CenteredA"
    );

    // Flex-end 120pt card starts at ~540 - 120 = 420pt.
    let (re_x, _) = find_text_xy(stream, "RightAlignedCard").expect("RightAlignedCard");
    assert!(
        re_x > 415.0 && re_x < 435.0,
        "expected flex-end x ~424, got {re_x}"
    );

    // Column flex stacks vertically at same X.
    let (c1_x, c1_y) = find_text_xy(stream, "ColItemOne").expect("ColItemOne");
    let (c2_x, c2_y) = find_text_xy(stream, "ColItemTwo").expect("ColItemTwo");
    assert!((c1_x - c2_x).abs() < 0.5);
    assert!(
        c2_y < c1_y - 20.0,
        "ColItemTwo should sit below ColItemOne with row-gap"
    );
}

#[test]
fn css_unicode_selector_and_small_page_with_css_margin() {
    let css = r#"
        .abcé { color: red; }
        @page { size: 2in 3in; margin: 20pt; }
    "#;
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![Block::div(
            Attr::new("", vec!["abcé".into()], vec![]),
            vec![para("Pocket card text that fits inside 2in by 3in.")],
        )],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));
    assert!(content_streams(&pdf)[0].contains("1 0 0 rg"));
    let boxes = media_boxes(&pdf);
    assert_eq!(boxes.len(), 1);
    assert!((boxes[0].0 - 144.0).abs() < 0.1 && (boxes[0].1 - 216.0).abs() < 0.1);
}

#[test]
fn css_narrower_post_first_page_rewraps_paragraph_and_active_frame() {
    // Blocker 2: `@page :first` is wide landscape; `@page` is narrow 4in x 6in.
    // A framed div containing a long paragraph breaks mid-paragraph onto page 2;
    // both the re-wrapped lines AND the reopened frame must fit inside 288pt!
    let css = r#"
        @page {
            size: 4in 6in;
            margin: 36pt;
        }
        @page :first {
            size: A4 landscape;
            margin: 36pt;
        }
        .framed {
            border: 1pt solid #444;
            padding: 8pt;
            background: #f5f5f5;
        }
    "#;
    let long_sentence = "Alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike november oscar papa quebec romeo sierra tango uniform victor whiskey xray yankee zulu. ";
    // Fill most of page 1 (595.28pt tall landscape), then open a framed div
    // whose single long paragraph breaks across page 1 -> page 2.
    let mut blocks: Vec<Block> = (0..22)
        .map(|i| para(&format!("Lead paragraph {i} on the wide first page.")))
        .collect();
    blocks.push(Block::div(
        Attr::new("cross-frame", vec!["framed".into()], vec![]),
        vec![para(&long_sentence.repeat(12))],
    ));

    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));

    let boxes = media_boxes(&pdf);
    assert!(boxes.len() >= 2, "expected >= 2 pages, got {boxes:?}");
    assert!((boxes[0].0 - 841.89).abs() < 0.1);
    assert!((boxes[1].0 - 288.0).abs() < 0.1);

    let streams = content_streams(&pdf);
    let page2 = &streams[1];
    // Every rectangle drawn on page 2 (`x y w h re`) must fit inside 288pt width
    // (content box right edge is 288 - 36 = 252pt).
    let mut saw_rect = false;
    for line in page2.lines() {
        if let Some((before, _)) = line.split_once(" re ") {
            let nums: Vec<f64> = before
                .split_whitespace()
                .rev()
                .take(4)
                .filter_map(|t| t.parse::<f64>().ok())
                .collect();
            if let [_, w, _, x] = nums[..] {
                saw_rect = true;
                assert!(
                    x + w <= 253.0,
                    "page 2 frame rect overflows narrow page: x={x}, w={w}, right={} in `{line}`",
                    x + w
                );
            }
        }
        // Every text Td X coordinate on page 2 must be strictly within page 2's MediaBox.
        if let Some((before, _)) = line.split_once(" Td ") {
            let nums: Vec<f64> = before
                .split_whitespace()
                .rev()
                .take(2)
                .filter_map(|t| t.parse::<f64>().ok())
                .collect();
            if let [_, x] = nums[..] {
                assert!(
                    x < 252.0,
                    "page 2 text starts outside narrow content box: x={x} in `{line}`"
                );
            }
        }
    }
    assert!(saw_rect, "expected reopened frame rect on page 2:\n{page2}");

    // Ensure all text on page 2 actually wrapped into many short lines (if it
    // hadn't re-wrapped from the ~750pt wide first page, there would only be a
    // few wide lines overflowing off the right edge of the 288pt page).
    let td_lines = page2.lines().filter(|l| l.contains(" Td ")).count();
    assert!(
        td_lines >= 15,
        "expected re-wrapped narrow lines on page 2, got only {td_lines} Td lines"
    );
}

#[test]
fn css_break_before_right_in_columns_advances_to_physical_right_page() {
    // Blocker 5: in a 2-column layout, `break-before: right` after content in
    // column 1 of page 1 must advance to physical page 3 (recto), not column 2 of page 1.
    let css = r#"
        body { columns: 2; }
        h1 { break-before: right; }
    "#;
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            para("OpeningContentColOne"),
            header(1, "ch2", "RectoChapter"),
            para("RectoChapterBody"),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));

    let streams = content_streams(&pdf);
    assert_eq!(
        streams.len(),
        3,
        "expected 3 physical pages (page 1 content, blank verso page 2, recto page 3)"
    );
    assert!(streams[0].contains("OpeningContentColOne"));
    assert!(
        !streams[0].contains("RectoChapter"),
        "break-before: right must not stay on page 1 column 2:\n{}",
        streams[0]
    );
    assert!(
        !streams[1].contains("RectoChapter"),
        "break-before: right must skip even verso page 2:\n{}",
        streams[1]
    );
    assert!(
        streams[2].contains("RectoChapter") && streams[2].contains("RectoChapterBody"),
        "break-before: right should land on physical page 3:\n{}",
        streams[2]
    );
}

#[test]
fn css_only_link_populates_pdf_ua_contents_and_strict_target_counter_and_single_warnings() {
    // Blocker 8: empty link with CSS `::after` text must still populate `/Contents`.
    // Clean Minor 4: invalid `target-counter(attr(data-href), page)` is ignored.
    // Blocker 6: multi-pass `target-counter` does not duplicate warnings from discarded passes.
    let css = r##"
        a.page-only::after { content: "Page " target-counter(attr(href), page); }
        a.bad-tc::after { content: target-counter(attr(data-href), page); }
        h1 { break-before: page; }
    "##;
    let empty_link = Inline::link(
        Attr::new("", vec!["page-only".into()], vec![]),
        vec![],
        Target::new("#dest", ""),
    );
    let bad_tc_link = Inline::link(
        Attr::new("", vec!["bad-tc".into()], vec![]),
        words("PlainLink"),
        Target::new("#dest", ""),
    );
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            Block::Para(vec![empty_link, Inline::Space, bad_tc_link]),
            Block::raw_block(Format::new("latex"), "\\nonexistentcommand{x}".into()),
            header(1, "dest", "Destination"),
            para("Target paragraph."),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);

    assert_eq!(
        codes(&ctx),
        ["W_PDF_CSS_IGNORED", "W_PDF_UNSUPPORTED_RAW_LATEX"],
        "expected single non-duplicated warnings across target-counter passes"
    );

    let body = text(&pdf);
    let annots = body.matches("/Subtype /Link").count();
    assert!(annots >= 2, "expected at least 2 link annotations");
    assert_eq!(
        body.matches("/Contents <FEFF").count(),
        annots,
        "every PDF/UA-1 link annotation must have /Contents"
    );
    // The empty CSS-only link must carry its generated "Page 2" text in `/Contents`.
    assert!(
        body.contains(&format!("/Contents {}", utf16_hex("Page 2"))),
        "CSS-only link should populate /Contents with generated text"
    );
    // `a.bad-tc` must NOT emit any page counter text.
    let plain = extracted_text(&pdf);
    assert!(plain.contains("Page 2"), "extracted text:\n{plain}");
    assert!(
        !plain.contains("PlainLink2") && !plain.contains("PlainLink 2"),
        "invalid target-counter should not resolve:\n{plain}"
    );
}

#[test]
fn css_deeply_nested_flex_and_margin_box_bounds_and_flex_basis_auto_width() {
    // Blocker 7: deeply nested `display: flex` divs must respect max_depth without overflow.
    let css = r#"
        @page {
            @top-left { content: "LeftAlignedRight"; text-align: right; }
            @top-right { content: "RightSlot"; }
        }
        .fx { display: flex; }
        .auto-w { flex: 0 0 auto; width: 120pt; border: 1pt solid #333; padding: 4pt; }
        .huge-grow { flex-grow: 1e300; flex-shrink: 1e300; padding: 4pt; }
    "#;
    let mut nested = para("DeepLeafText");
    for _ in 0..110 {
        nested = Block::div(Attr::new("", vec!["fx".into()], vec![]), vec![nested]);
    }
    let flex_row_test = Block::div(
        Attr::new("", vec!["fx".into()], vec![]),
        vec![
            Block::div(
                Attr::new("", vec!["auto-w".into()], vec![]),
                vec![para("FixedAutoBasis")],
            ),
            Block::div(
                Attr::new("", vec!["huge-grow".into()], vec![]),
                vec![para("HugeGrowSibling")],
            ),
        ],
    );
    let document = doc(&[("pdf-css", meta_text(css))], vec![flex_row_test, nested]);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));

    let streams = content_streams(&pdf);
    let p0 = &streams[0];
    // Clean Minor 6: `FixedAutoBasis` uses its explicit 120pt width despite `flex-basis: auto`,
    // so `HugeGrowSibling` starts right around 72 + 120 = 192pt (and finite, not NaN).
    let (fx1, _) = find_text_xy(p0, "FixedAutoBasis").expect("FixedAutoBasis");
    let (fx2, _) = find_text_xy(p0, "HugeGrowSibling").expect("HugeGrowSibling");
    assert!(
        (fx2 - fx1 - 120.0).abs() < 12.0,
        "flex-basis: auto should fall back to width: 120pt; got fx1={fx1}, fx2={fx2}"
    );
    // Clean Minor 3: `@top-left` with `text-align: right` stays in the left half
    // (<= 72 + 468/2 = 306pt) and does not overlap `@top-right`!
    let (tl_x, _) = find_text_xy(p0, "LeftAlignedRight").expect("LeftAlignedRight");
    let (tr_x, _) = find_text_xy(p0, "RightSlot").expect("RightSlot");
    assert!(
        tl_x < 306.0 && tr_x > 450.0,
        "margin-box alignment must stay inside each box: tl_x={tl_x}, tr_x={tr_x}"
    );
    assert!(extracted_text(&pdf).contains("DeepLeafText"));
}

#[test]
fn inline_code_takes_its_css_color_and_background() {
    let blocks = vec![Block::Para(vec![
        Inline::Str("before ".into()),
        Inline::Code(Box::new((Attr::default(), "code".into()))),
    ])];
    let css = "code { color: #ff0000; background: #00ff00; }";
    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains("1 0 0 rg"), "code text color:\n{body}");
    assert!(body.contains("0 1 0 rg"), "code background:\n{body}");
}

#[test]
fn inline_code_takes_its_class_rule_and_clears_the_pill() {
    // The class rule sets the color and clears the pill; the inline style
    // selects a proportional family, so the mono face must not be used.
    let attr = Attr::new(
        "",
        vec!["hl".into()],
        vec![("style".into(), "font-family: serif".into())],
    );
    let blocks = vec![Block::Para(vec![Inline::Code(Box::new((
        attr,
        "code".into(),
    )))])];
    let css = "code.hl { color: #ff0000; background: none; }";
    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains("1 0 0 rg"), "code text color:\n{body}");
    assert!(
        !body.contains("0.92 0.93 0.95 rg"),
        "the engine pill must be cleared:\n{body}"
    );
    let file = String::from_utf8_lossy(&pdf);
    assert!(
        !file.contains("+Cousine"),
        "the inline style must drop the mono face:\n{file}"
    );
    assert_eq!(extracted_text(&pdf), "code");
}

#[test]
fn inline_code_takes_its_css_size_weight_style_padding_and_border() {
    let blocks = vec![Block::Para(vec![Inline::Code(Box::new((
        Attr::default(),
        "code".into(),
    )))])];
    let css = "code { font-size: 20pt; font-weight: bold; font-style: italic; \
               padding: 2pt 5pt; border: 1pt solid #0000ff; }";
    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let mut context = Context::pure();
    // The page number would add a second text run and its own style.
    let options = EmbeddedPdfOptions {
        page_numbers: false,
        ..EmbeddedPdfOptions::default()
    };
    let pdf = write_embedded_pdf(&document, &options, &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains(" 20 Tf"), "the author size:\n{body}");
    assert!(body.contains("2 Tr"), "the author weight:\n{body}");
    assert!(body.contains("1 0 0.21 1"), "the author style:\n{body}");
    assert!(body.contains("0 0 1 RG"), "the border color:\n{body}");
    assert!(body.contains("re S"), "the border stroke:\n{body}");
    let pill = body
        .lines()
        .find(|line| line.contains("0.92 0.93 0.95 rg"))
        .expect("the code pill");
    let rect = pill
        .split_once(" rg ")
        .and_then(|(_, rest)| rest.split(" re ").next())
        .expect("the pill rectangle");
    let nums: Vec<f64> = rect
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    assert_eq!(nums.len(), 4, "{pill}");
    // "code" at 20 pt in the 0.6 em mono face is 48 pt wide, plus 2 x 5 pt
    // padding. The height is 1.12 em plus 2 x 2 pt padding.
    assert!((nums[2] - 58.0).abs() < 0.1, "padded width: {pill}");
    assert!((nums[3] - 26.4).abs() < 0.1, "padded height: {pill}");
}

#[test]
fn a_style_sheet_file_is_found_beside_the_input_and_on_the_resource_path() {
    let sheet = |width: u32| format!("@page {{ size: {width}pt 400pt }}").into_bytes();
    let render = |css: &str, resource_path: &[&str]| {
        let mut host = PureHost::default();
        host.files.insert("doc/inside.css".into(), sheet(310));
        host.files.insert("styles/shared.css".into(), sheet(320));
        host.files.insert("outside.css".into(), sheet(330));
        let policy = CapabilityPolicy::deny_all()
            .allow_read_root("doc")
            .allow_read_root("styles");
        let mut context = Context::new(Box::new(PolicyHost::new(host, policy)));
        context.set_compat_mode(CompatMode::Native);
        context.state.resource_path = resource_path.iter().map(|&dir| dir.into()).collect();
        context.source_map_mut().add_file("doc/in.md", "Text");
        let document = doc(&[("pdf-css", meta_text(css))], vec![para("Text")]);
        let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context)
            .expect("the PDF is written");
        let missing = context
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "W_PDF_CSS_UNAVAILABLE");
        (media_boxes(&pdf)[0].0, missing)
    };

    assert_eq!(render("inside.css", &["."]), (310.0, false));
    assert_eq!(render("inside.css", &[]), (310.0, false));
    assert_eq!(render("shared.css", &[".", "styles"]), (320.0, false));
    assert_eq!(render("../styles/shared.css", &["."]), (320.0, false));
    for outside in ["../outside.css", "outside.css", "missing.css"] {
        let (width, missing) = render(outside, &[".", "styles"]);
        assert!(missing && width != 330.0, "{outside}");
    }
}

#[test]
fn css_page_box_padding_border_background_and_margin_boxes() {
    let css = r#"
        @page {
            size: 300pt 420pt;
            margin: 40pt;
            padding: 6pt;
            border: 2pt solid #ff0000;
            background-color: #eeeeee;
            @top-left {
                content: "Head";
                background-color: #ffeeee;
                border: 1pt solid #000000;
                padding: 3pt;
                width: 100%;
                vertical-align: bottom;
            }
            @top-left-corner { content: "TLC"; }
            @left-top { content: "LT"; }
        }
    "#;
    let document = doc(&[("pdf-css", meta_text(css))], vec![para("BodyText")]);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let page = &pages[0];
    assert!(
        page.contains("0.93 0.93 0.93 rg"),
        "page background:\n{page}"
    );
    assert!(page.contains("1 0 0 rg"), "page border:\n{page}");
    assert!(
        page.contains("1 0.93 0.93 rg"),
        "margin box background:\n{page}"
    );
    assert!(page.contains("(Head) Tj") && page.contains("TLC") && page.contains("LT"));
    let (x, _) = find_text_xy(page, "BodyText").expect("body text");
    assert!(
        (x - 48.0).abs() < 1.0,
        "page border and padding move the content to 48pt, got {x}"
    );
}

#[test]
fn css_page_border_paints_top_bottom_left_right_order() {
    let css = r#"
        @page {
            size: 200pt 300pt;
            margin: 20pt;
            border-top: 4pt solid #ff0000;
            border-right: 4pt solid #00ff00;
            border-bottom: 4pt solid #0000ff;
            border-left: 4pt solid #ffff00;
        }
    "#;
    let document = doc(&[("pdf-css", meta_text(css))], vec![para("Body")]);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    let page = &pages[0];
    let top = page.find("1 0 0 rg").expect("top border color");
    let bottom = page.find("0 0 1 rg").expect("bottom border color");
    let left = page.find("1 1 0 rg").expect("left border color");
    let right = page.find("0 1 0 rg").expect("right border color");
    assert!(
        top < bottom && bottom < left && left < right,
        "expected top, bottom, left, right border paint order, got ({top}, {bottom}, {left}, {right})\n{page}"
    );
}

#[test]
fn css_blank_nth_page_and_named_group_reset_with_custom_counters() {
    let css = r#"
        @page {
            size: 300pt 420pt;
            margin: 36pt;
            @top-center { content: "P" counter(page); }
            @bottom-center { content: counter(page) "-" counter(section, upper-roman); }
            counter-increment: section;
        }
        @page :blank { @top-center { content: "BLANK"; } }
        @page :nth(2) { @top-right { content: "SECOND"; } }
        @page :nth(2 of body) { counter-reset: page 5; }
        .cover { page: cover; break-after: page; }
        .body { page: body; break-before: page; }
    "#;
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            para("FirstPageText"),
            Block::div(
                Attr::new(
                    "",
                    vec![],
                    vec![("style".into(), "break-before: right".into())],
                ),
                vec![para("RightPageText")],
            ),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 3, "{pages:?}");
    assert!(pages[0].contains("FirstPageText"));
    assert!(
        pages[1].contains("BLANK") && pages[1].contains("SECOND"),
        "blank page boxes:\n{}",
        pages[1]
    );
    assert!(pages[2].contains("RightPageText"));
    assert!(
        pages[0].contains("(1-I) Tj"),
        "page counters:\n{}",
        pages[0]
    );
    assert!(
        pages[1].contains("(2-II) Tj"),
        "page counters:\n{}",
        pages[1]
    );
    assert!(
        pages[2].contains("(3-III) Tj"),
        "page counters:\n{}",
        pages[2]
    );

    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            Block::div(
                Attr::new("", vec!["cover".into()], vec![]),
                vec![para("CoverText")],
            ),
            Block::div(
                Attr::new("", vec!["body".into()], vec![]),
                vec![para("BodyOne")],
            ),
            Block::div(
                Attr::new("", vec!["body".into()], vec![]),
                vec![para("BodyTwo")],
            ),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 3, "{pages:?}");
    assert!(pages[0].contains("(1-I) Tj"), "{}", pages[0]);
    assert!(pages[1].contains("(2-II) Tj"), "{}", pages[1]);
    assert!(
        pages[2].contains("(5-III) Tj"),
        "the second body page resets the page counter and counts its own section:\n{}",
        pages[2]
    );
}

#[test]
fn css_string_set_attr_and_content_before() {
    let css = r#"
        @page {
            margin: 36pt;
            @top-left { content: string(pre); }
            @top-right { content: string(short); }
            @bottom-center { content: string(first); }
        }
        .cover { break-after: page; }
        .titled::before { content: "PreMarker"; }
        .titled {
            string-set: pre content(before), short attr(data-short), first content(first-letter);
        }
    "#;
    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            Block::div(
                Attr::new("", vec!["cover".into()], vec![]),
                vec![para("CoverText")],
            ),
            Block::div(
                Attr::new(
                    "",
                    vec!["titled".into()],
                    vec![
                        ("data-short".into(), "ShortMarker".into()),
                        ("style".into(), "break-before: page".into()),
                    ],
                ),
                vec![para("AlphaBody")],
            ),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 2, "{pages:?}");
    assert!(
        pages[1].contains("PreMarker")
            && pages[1].contains("ShortMarker")
            && pages[1].contains("(A) Tj"),
        "string-set values:\n{}",
        pages[1]
    );
    assert!(!pages[0].contains("ShortMarker"));
}

#[test]
fn each_page_margin_box_places_its_label_in_its_own_region() {
    let positions = [
        ("top-left-corner", 0, 4),
        ("top-left", 1, 4),
        ("top-center", 2, 4),
        ("top-right", 3, 4),
        ("top-right-corner", 4, 4),
        ("right-top", 4, 3),
        ("right-middle", 4, 2),
        ("right-bottom", 4, 1),
        ("bottom-right-corner", 4, 0),
        ("bottom-right", 3, 0),
        ("bottom-center", 2, 0),
        ("bottom-left", 1, 0),
        ("bottom-left-corner", 0, 0),
        ("left-bottom", 0, 1),
        ("left-middle", 0, 2),
        ("left-top", 0, 3),
    ];
    let mut css = String::from("@page { size: 500pt 500pt; margin: 100pt;");
    for (name, x, y) in positions {
        css.push_str(&format!(
            "@{name} {{content:'C{x}{y}'; text-align: center; vertical-align: middle;}}"
        ));
    }
    css.push('}');
    let document = doc(
        &[
            ("pdf-css", meta_text(&css)),
            ("pdf-css-strict", meta_text("true")),
        ],
        vec![para("Body")],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));
    let pages = content_streams(&pdf);
    assert_eq!(pages.len(), 1);
    for (name, x, y) in positions {
        let label = format!("C{x}{y}");
        let (left, baseline) =
            find_text_xy(&pages[0], &label).unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(
            (
                (left / 100.).floor() as i32,
                (baseline / 100.).floor() as i32
            ),
            (x, y),
            "{name} at ({left}, {baseline})"
        );
    }
}
