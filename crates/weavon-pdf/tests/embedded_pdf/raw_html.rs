use super::*;

/// The matrix of the first image placement: its width, height, and origin.
fn first_image_matrix(pdf: &[u8]) -> [f64; 4] {
    let body = text(pdf);
    let at = body.find(" Do Q").expect("an image");
    let line_start = body[..at].rfind('q').expect("a matrix");
    let numbers: Vec<f64> = body[line_start..at]
        .split_whitespace()
        .filter_map(|word| word.parse().ok())
        .collect();
    [numbers[0], numbers[3], numbers[4], numbers[5]]
}

#[test]
fn raw_img_becomes_an_image_with_its_attributes() {
    let dot = png_rows(1, 0, &[vec![200]], 0);
    let mut context = media_context(&[("dot.png", &dot)]);
    let document = doc(
        &[],
        vec![Block::Para(vec![
            raw_html("<a href=\"https://example.com/dot\">"),
            raw_html("<img src=\"dot.png\" alt=\"a dot\" width=\"40\" height=\"20\">"),
            raw_html("</a>"),
        ])],
    );
    let pdf = render_with(&document, &mut context);
    assert_eq!(image_objects(&pdf).len(), 1, "one image object");
    // 40 x 20 pixels at 96 dpi are 30 x 15 points.
    let [width, height, _, _] = first_image_matrix(&pdf);
    assert!((width - 30.0).abs() < 0.01, "width {width}");
    assert!((height - 15.0).abs() < 0.01, "height {height}");
    let body = text(&pdf);
    assert!(
        body.contains("/Alt <FEFF006100200064006F0074>"),
        "the alt text"
    );
    assert!(body.contains("/URI (https://example.com/dot)"), "the link");
    assert!(
        body.contains("/Contents <FEFF006100200064006F0074>"),
        "the link text"
    );
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn raw_div_and_figure_lay_out_their_content() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![
            Block::raw_block(
                Format::new("html"),
                "<div><p>Inside the div</p><p>Second line</p></div>".into(),
            ),
            Block::raw_block(
                Format::new("html"),
                "<figure><figcaption>The caption</figcaption></figure>".into(),
            ),
        ],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains("Inside the div"), "{body}");
    assert!(body.contains("Second line"), "{body}");
    assert!(body.contains("The caption"), "{body}");
    assert!(body.contains("/S /Caption"), "the caption element");
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn raw_a_around_text_makes_a_link() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![Block::Para(vec![
            raw_html("<a href=\"https://example.com\">"),
            Inline::Str("site".into()),
            raw_html("</a>"),
        ])],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains("/URI (https://example.com)"), "{body}");
    assert!(body.contains("(site) Tj"), "{body}");
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn raw_img_in_a_div_is_a_block_image() {
    let dot = png_rows(1, 0, &[vec![200]], 0);
    let mut context = media_context(&[("dot.png", &dot)]);
    let document = doc(
        &[],
        vec![Block::raw_block(
            Format::new("html"),
            "<div><img src=\"dot.png\" alt=\"dot\" width=\"40\" height=\"20\"></div>".into(),
        )],
    );
    let pdf = render_with(&document, &mut context);
    assert_eq!(image_objects(&pdf).len(), 1, "one image object");
    let [width, height, _, _] = first_image_matrix(&pdf);
    assert!((width - 30.0).abs() < 0.01, "width {width}");
    assert!((height - 15.0).abs() < 0.01, "height {height}");
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn raw_figure_lays_out_a_captioned_image() {
    let dot = png_rows(1, 0, &[vec![200]], 0);
    let mut context = media_context(&[("dot.png", &dot)]);
    let document = doc(
        &[],
        vec![Block::raw_block(
            Format::new("html"),
            "<figure><img src=\"dot.png\" alt=\"dot\"><figcaption>Cap</figcaption></figure>".into(),
        )],
    );
    let pdf = render_with(&document, &mut context);
    assert_eq!(image_objects(&pdf).len(), 1, "one image object");
    let body = text(&pdf);
    assert!(body.contains("Cap"), "{body}");
    assert!(body.contains("/S /Caption"), "the caption element");
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn raw_figcaption_image_stays_a_caption() {
    let dot = png_rows(1, 0, &[vec![200]], 0);
    let mut context = media_context(&[("dot.png", &dot)]);
    let document = doc(
        &[],
        vec![Block::raw_block(
            Format::new("html"),
            "<figure><figcaption><img src=\"dot.png\" alt=\"dot\"></figcaption></figure>".into(),
        )],
    );
    let pdf = render_with(&document, &mut context);
    assert_eq!(image_objects(&pdf).len(), 1, "one image object");
    assert!(text(&pdf).contains("/S /Caption"), "the caption element");
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn raw_style_and_script_content_is_not_shown() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![Block::raw_block(
            Format::new("html"),
            "<style>.marker-style { color: magenta }</style><p>shown</p>\
             <script>markerScript()</script>"
                .into(),
        )],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains("shown"), "{body}");
    assert!(!body.contains("marker-style"), "{body}");
    assert!(!body.contains("markerScript"), "{body}");
    assert!(context.diagnostics().is_empty(), "{:?}", codes(&context));
}

#[test]
fn raw_img_without_a_file_shows_the_alt_text() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![Block::Para(vec![raw_html(
            "<img src=\"missing.png\" alt=\"a dot\">",
        )])],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert!(text(&pdf).contains("([a dot]) Tj"));
    assert_eq!(codes(&context), ["W_PDF_IMAGE_FALLBACK"]);
}

#[test]
fn unknown_raw_html_still_warns() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![
            Block::raw_block(
                Format::new("html"),
                "<div><abbr title=\"x\">kept</abbr></div>".into(),
            ),
            Block::Para(vec![raw_html("<blink>")]),
        ],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    assert_eq!(codes(&context), ["W_PDF_RAW_HTML_IGNORED"]);
    let message = &context.diagnostics()[0].message;
    assert!(message.contains("<abbr>"), "{message}");
    assert!(message.contains("<blink>"), "{message}");
    assert!(text(&pdf).contains("kept"), "the text of an ignored tag");
}
