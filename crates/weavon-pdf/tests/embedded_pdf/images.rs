use super::*;

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(char::from(TABLE[(n >> (18 - 6 * index)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Renders without PDF/A, so CMYK images can show.
fn render_without_pdfa(document: &Pandoc, context: &mut Context) -> Vec<u8> {
    let options = EmbeddedPdfOptions {
        standards: Some(vec![PdfStandard::Ua1]),
        ..EmbeddedPdfOptions::default()
    };
    let pdf = write_embedded_pdf(document, &options, context).unwrap();
    check_structure(&pdf);
    pdf
}

#[test]
fn compresses_content_streams_deterministically() {
    let blocks: Vec<Block> = (0..200)
        .map(|index| {
            para(&format!(
                "Paragraph {index} has some words that repeat often."
            ))
        })
        .collect();
    let document = doc(&[("title", meta_text("Compressed"))], blocks);
    let first = render_with(&document, &mut media_context(&[]));
    let second = render_with(&document, &mut media_context(&[]));
    assert_eq!(first, second, "the same input gives the same bytes");
    let streams: Vec<RawStream> = raw_streams(&first)
        .into_iter()
        .filter(|stream| stream.dict.ends_with(" /Filter /FlateDecode >>"))
        .collect();
    assert!(!streams.is_empty());
    let compressed: usize = streams.iter().map(|stream| stream.data.len()).sum();
    let raw: usize = streams
        .iter()
        .map(|stream| inflate(&first[stream.data.clone()]).len())
        .sum();
    assert!(
        compressed * 4 < raw,
        "compressed {compressed} bytes, raw {raw} bytes"
    );
    let uncompressed = raw_streams(&first)
        .into_iter()
        .filter(|stream| !stream.dict.contains("/Filter"))
        .count();
    assert_eq!(uncompressed, 1, "only the XMP metadata stays uncompressed");
}

#[test]
fn embeds_jpeg_images_without_change() {
    let gray = jpeg(8, 20, 10, 1, false);
    let cmyk = jpeg(8, 30, 15, 4, true);
    let mut context = media_context(&[
        ("rgb.jpg", RGB_JPEG),
        ("gray.jpg", &gray),
        ("cmyk.jpg", &cmyk),
    ]);
    let document = doc(
        &[],
        vec![
            Block::Para(vec![image("rgb.jpg", "RGB photo", &[])]),
            Block::Para(vec![image("gray.jpg", "Gray photo", &[])]),
            Block::Para(vec![image("cmyk.jpg", "CMYK photo", &[])]),
        ],
    );
    let pdf = render_without_pdfa(&document, &mut context);
    assert!(fallback_codes(&context).is_empty());
    let images = image_objects(&pdf);
    assert_eq!(images.len(), 3);
    let rgb = &images[0];
    assert!(
        rgb.dict
            .contains("/Width 16 /Height 12 /ColorSpace /DeviceRGB")
    );
    assert!(rgb.dict.contains("/BitsPerComponent 8 /Filter /DCTDecode"));
    assert_eq!(rgb.data, RGB_JPEG);
    assert!(
        images[1]
            .dict
            .contains("/Width 20 /Height 10 /ColorSpace /DeviceGray")
    );
    assert!(!images[1].dict.contains("/Decode"));
    assert!(images[2].dict.contains("/ColorSpace /DeviceCMYK"));
    assert!(images[2].dict.contains("/Decode [1 0 1 0 1 0 1 0]"));
    let body = text(&pdf);
    assert!(body.contains("/ProcSet [/PDF /Text /ImageB /ImageC]"));
    for name in ["/Im1", "/Im2", "/Im3"] {
        assert!(body.contains(&format!("{name} Do Q")), "{name}");
    }
    // A CMYK file without the Adobe segment keeps the normal decode.
    let plain = jpeg(8, 30, 15, 4, false);
    let mut context = media_context(&[("plain.jpg", &plain)]);
    let pdf = render_without_pdfa(
        &doc(&[], vec![Block::Para(vec![image("plain.jpg", "x", &[])])]),
        &mut context,
    );
    assert!(!image_objects(&pdf)[0].dict.contains("/Decode"));
}

#[test]
fn pdfa_shows_the_alt_text_for_cmyk_images() {
    let cmyk = jpeg(8, 30, 15, 4, true);
    let document = doc(
        &[],
        vec![
            Block::Para(vec![image("rgb.jpg", "RGB photo", &[])]),
            Block::Para(vec![image("cmyk.jpg", "CMYK photo", &[])]),
        ],
    );
    for standard in [PdfStandard::A2b, PdfStandard::A2u] {
        let mut context = media_context(&[("rgb.jpg", RGB_JPEG), ("cmyk.jpg", &cmyk)]);
        let options = EmbeddedPdfOptions {
            standards: Some(vec![standard]),
            ..EmbeddedPdfOptions::default()
        };
        let pdf = write_embedded_pdf(&document, &options, &mut context).unwrap();
        check_structure(&pdf);
        assert_eq!(fallback_codes(&context), ["W_PDF_PDFA_CMYK_IMAGE"]);
        let images = image_objects(&pdf);
        assert_eq!(images.len(), 1, "{standard:?}");
        assert!(images[0].dict.contains("/ColorSpace /DeviceRGB"));
        let body = text(&pdf);
        assert!(!body.contains("/DeviceCMYK"));
        assert!(body.contains("([CMYK photo]) Tj"));
    }
    // Without PDF/A, the CMYK image stays.
    let mut context = media_context(&[("rgb.jpg", RGB_JPEG), ("cmyk.jpg", &cmyk)]);
    let pdf = render_without_pdfa(&document, &mut context);
    assert!(fallback_codes(&context).is_empty());
    assert!(text(&pdf).contains("/ColorSpace /DeviceCMYK"));
}

#[test]
fn falls_back_to_alt_text_for_bad_images() {
    let mut truncated = RGB_JPEG.to_vec();
    truncated.truncate(40);
    let twelve_bit = jpeg(12, 20, 10, 3, false);
    let huge = jpeg(8, 9000, 10, 3, false);
    let two_components = jpeg(8, 20, 10, 2, false);
    let rows = vec![vec![0u8; 12]; 4];
    let mut bad_interlace = png_rows(4, 2, &rows, 0);
    bad_interlace[28] = 2; // Unknown interlace method.
    let mut bomb = b"\x89PNG\r\n\x1a\n".to_vec();
    bomb.extend(png_chunk(b"IHDR", &[0, 0, 0, 4, 0, 0, 0, 4, 8, 2, 0, 0, 0]));
    bomb.extend(png_chunk(b"IDAT", &zlib(&vec![0u8; 8 << 20])));
    bomb.extend(png_chunk(b"IEND", b""));
    let mut cut_chunk = png_rows(4, 2, &rows, 0);
    cut_chunk.truncate(cut_chunk.len() - 20);
    let wide_png = png(40_000, 1, 8, 0, &[0u8; 40_001], &[]);
    let cases: [(&str, &[u8]); 9] = [
        ("truncated.jpg", &truncated),
        ("twelve.jpg", &twelve_bit),
        ("huge.jpg", &huge),
        ("two.jpg", &two_components),
        ("interlaced.png", &bad_interlace),
        ("bomb.png", &bomb),
        ("cut.png", &cut_chunk),
        ("wide.png", &wide_png),
        ("text.png", b"not an image"),
    ];
    let mut context = media_context(&cases);
    let mut blocks: Vec<Block> = cases
        .iter()
        .map(|(name, _)| Block::Para(vec![image(name, &format!("alt {name}"), &[])]))
        .collect();
    blocks.push(Block::Para(vec![image("missing.png", "", &[])]));
    let pdf = render_with(&doc(&[], blocks), &mut context);
    assert!(image_objects(&pdf).is_empty());
    let body = text(&pdf);
    for (name, _) in &cases {
        assert!(body.contains(&format!("([alt {name}]) Tj")), "{name}");
    }
    assert!(body.contains("([image]) Tj"), "an image without alt text");
    let codes = fallback_codes(&context);
    assert_eq!(codes.len(), cases.len() + 1);
    assert!(codes.iter().all(|code| code == "W_PDF_IMAGE_FALLBACK"));
    let messages: Vec<String> = context
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    for (needle, name) in [
        ("truncated", "truncated.jpg"),
        ("12-bit", "twelve.jpg"),
        ("9000 x 10", "huge.jpg"),
        ("unknown interlace method", "interlaced.png"),
        ("longer than the header allows", "bomb.png"),
        ("truncated chunk", "cut.png"),
        ("40000 x 1", "wide.png"),
        ("not a JPEG, PNG, GIF, or WebP", "text.png"),
    ] {
        assert!(
            messages
                .iter()
                .any(|message| message.contains(name) && message.contains(needle)),
            "{name}: {messages:?}"
        );
    }
}

#[test]
fn decodes_png_color_types_depths_and_filters() {
    // RGB with each filter type: the decoded samples match the source.
    let rgb_rows: Vec<Vec<u8>> = (0..5u8)
        .map(|y| {
            (0..12u8)
                .map(|i| i.wrapping_mul(37).wrapping_add(y * 11))
                .collect()
        })
        .collect();
    let expected_rgb: Vec<u8> = rgb_rows.concat();
    for filter in 0..=4 {
        let file = png_rows(4, 2, &rgb_rows, filter);
        let mut context = media_context(&[("rgb.png", &file)]);
        let pdf = render_with(
            &doc(&[], vec![Block::Para(vec![image("rgb.png", "rgb", &[])])]),
            &mut context,
        );
        let images = image_objects(&pdf);
        assert_eq!(images.len(), 1, "filter {filter}");
        assert!(
            images[0]
                .dict
                .contains("/Width 4 /Height 5 /ColorSpace /DeviceRGB")
        );
        assert!(images[0].dict.contains("/Filter /FlateDecode"));
        assert!(!images[0].dict.contains("/SMask"));
        assert_eq!(inflate(&images[0].data), expected_rgb, "filter {filter}");
    }

    let decoded = |file: &[u8]| -> (Vec<ImageObject>, Vec<Vec<u8>>) {
        let mut context = media_context(&[("x.png", file)]);
        let pdf = render_with(
            &doc(&[], vec![Block::Para(vec![image("x.png", "x", &[])])]),
            &mut context,
        );
        assert!(
            fallback_codes(&context).is_empty(),
            "{:?}",
            context.diagnostics()
        );
        let images = image_objects(&pdf);
        let data = images.iter().map(|image| inflate(&image.data)).collect();
        (images, data)
    };

    // RGBA: the color samples and a soft mask with the alpha samples.
    let rgba = png_rows(2, 6, &[vec![10, 20, 30, 0, 40, 50, 60, 128]], 1);
    let (images, data) = decoded(&rgba);
    assert_eq!(images.len(), 2);
    assert!(
        images[0].dict.contains("/ColorSpace /DeviceRGB") && images[0].dict.contains("/SMask ")
    );
    assert!(images[1].dict.contains("/ColorSpace /DeviceGray"));
    assert_eq!(data[0], [10, 20, 30, 40, 50, 60]);
    assert_eq!(data[1], [0, 128]);

    // RGBA with only opaque pixels needs no soft mask.
    let (images, _) = decoded(&png_rows(1, 6, &[vec![1, 2, 3, 255]], 0));
    assert_eq!(images.len(), 1);

    // Gray and gray with alpha.
    let (images, data) = decoded(&png_rows(3, 0, &[vec![0, 128, 255]], 4));
    assert!(images[0].dict.contains("/ColorSpace /DeviceGray"));
    assert_eq!(data[0], [0, 128, 255]);
    let (images, data) = decoded(&png_rows(2, 4, &[vec![7, 255, 9, 0]], 3));
    assert_eq!(images.len(), 2);
    assert_eq!(
        (data[0].as_slice(), data[1].as_slice()),
        (&[7, 9][..], &[255, 0][..])
    );

    // Gray at 1, 2 and 4 bits scales to 8 bits.
    let (_, data) = decoded(&png(8, 1, 1, 0, &[0, 0b1010_0000], &[]));
    assert_eq!(data[0], [255, 0, 255, 0, 0, 0, 0, 0]);
    let (_, data) = decoded(&png(4, 1, 2, 0, &[0, 0b0001_1011], &[]));
    assert_eq!(data[0], [0, 85, 170, 255]);
    let (_, data) = decoded(&png(2, 1, 4, 0, &[0, 0xF0], &[]));
    assert_eq!(data[0], [255, 0]);

    // Gray with a transparent key value.
    let (images, data) = decoded(&png(2, 1, 8, 0, &[0, 5, 6], &[(b"tRNS", &[0, 6])]));
    assert_eq!(images.len(), 2);
    assert_eq!(data[1], [255, 0]);

    // Indexed color at 2 bits with a palette and transparency.
    let palette = [255, 0, 0, 0, 255, 0, 0, 0, 255];
    let (images, data) = decoded(&png(
        3,
        1,
        2,
        3,
        &[0, 0b0001_1000],
        &[(b"PLTE", &palette), (b"tRNS", &[255, 0])],
    ));
    assert_eq!(images.len(), 2);
    assert_eq!(data[0], [255, 0, 0, 0, 255, 0, 0, 0, 255]);
    assert_eq!(data[1], [255, 0, 255]);

    // 16-bit RGB keeps the high byte, and an RGB key value makes alpha.
    let (images, data) = decoded(&png(
        2,
        1,
        16,
        2,
        &[0, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0, 1, 0, 2, 0, 3],
        &[(b"tRNS", &[0, 1, 0, 2, 0, 3])],
    ));
    assert_eq!(images.len(), 2);
    assert_eq!(data[0], [0x12, 0x56, 0x9A, 0, 0, 0]);
    assert_eq!(data[1], [255, 0]);

    // 16-bit gray with alpha.
    let (_, data) = decoded(&png(1, 1, 16, 4, &[0, 0xAB, 0xCD, 0x80, 0x00], &[]));
    assert_eq!(
        (data[0].as_slice(), data[1].as_slice()),
        (&[0xAB][..], &[0x80][..])
    );

    // An index outside the palette is an error.
    let mut context =
        media_context(&[("bad.png", &png(1, 1, 8, 3, &[0, 9], &[(b"PLTE", &palette)]))]);
    let pdf = render_with(
        &doc(&[], vec![Block::Para(vec![image("bad.png", "bad", &[])])]),
        &mut context,
    );
    assert!(image_objects(&pdf).is_empty());
    assert!(text(&pdf).contains("([bad]) Tj"));
}

#[test]
fn shares_one_object_for_identical_images() {
    let file = png_rows(2, 2, &[vec![1, 2, 3, 4, 5, 6]], 0);
    let uri = format!("data:image/png;base64,{}", base64(&file));
    let mut context = media_context(&[("logo.png", &file)]);
    let document = doc(
        &[],
        vec![
            Block::Para(vec![image("logo.png", "Logo", &[("width", "1in")])]),
            Block::Para(vec![image(&uri, "Logo again", &[("width", "1in")])]),
            Block::Para(vec![image("logo.png", "Logo three", &[("width", "1in")])]),
        ],
    );
    let pdf = render_with(&document, &mut context);
    assert_eq!(image_objects(&pdf).len(), 1);
    let body = text(&pdf);
    assert_eq!(body.matches("/Im1 Do Q").count(), 3);
    assert!(!body.contains("/Im2"));
}

#[test]
fn embeds_more_than_256_distinct_images() {
    let files: Vec<(String, Vec<u8>)> = (0..300)
        .map(|index| {
            let red = (index % 256) as u8;
            let green = (index / 256) as u8;
            (
                format!("pixel-{index}.png"),
                png(1, 1, 8, 2, &[0, red, green, 0], &[]),
            )
        })
        .collect();
    let media: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();
    let mut context = media_context(&media);
    let blocks: Vec<Block> = files
        .iter()
        .map(|(name, _)| Block::Para(vec![image(name, "", &[])]))
        .collect();
    let pdf = render_with(&doc(&[], blocks), &mut context);
    assert_eq!(image_objects(&pdf).len(), 300);
    assert!(fallback_codes(&context).is_empty());
}

/// A formula in the form that MathJax writes: glyph outlines in `<defs>`,
/// one `<use>` for each glyph, and a rule.
fn formula_svg(index: usize) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="60" height="20" style="vertical-align: -5px" viewBox="0 -750 3000 1000"><defs><path id="x" d="M50 0Q100 400 250 450T450 0T250 -20Z"/><path id="n" d="M200 0V600L80 540V500L150 520V0Z"/></defs><g fill="currentColor" transform="scale(1,-1)"><use xlink:href="#x"/><use xlink:href="#n" x="600"/><rect width="{}" height="60" x="1200" y="220"/></g></svg>"##,
        600 + index
    )
}

/// Renders `broken` sources that fail, then one image for each of `files`,
/// eight images in each paragraph. Returns the content stream of each form
/// XObject and each diagnostic.
fn render_after_broken_images(
    broken: usize,
    files: Vec<(String, Vec<u8>)>,
) -> (Vec<String>, Vec<String>) {
    let files: Vec<(String, Vec<u8>)> = (0..broken)
        .map(|index| (format!("broken-{index}.png"), b"not an image".to_vec()))
        .chain(files)
        .collect();
    let media: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();
    let mut context = media_context(&media);
    let blocks: Vec<Block> = files
        .chunks(8)
        .map(|chunk| {
            Block::Para(
                chunk
                    .iter()
                    .map(|(name, _)| image(name, "formula", &[]))
                    .collect(),
            )
        })
        .collect();
    let pdf = render_with(&doc(&[], blocks), &mut context);
    let forms = raw_streams(&pdf)
        .into_iter()
        .filter(|stream| stream.dict.contains("/Subtype /Form"))
        .map(|stream| String::from_utf8_lossy(&inflate(&pdf[stream.data])).into_owned())
        .collect();
    let messages = context
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    (forms, messages)
}

#[test]
fn loads_4096_formula_svgs_after_broken_images() {
    let formulas = (0..=4096)
        .map(|index| {
            (
                format!("formula-{index}.svg"),
                formula_svg(index).into_bytes(),
            )
        })
        .collect();
    let (forms, messages) = render_after_broken_images(1000, formulas);
    assert_eq!(forms.len(), 4096);
    assert!(
        forms.iter().all(|ops| ops.matches("h\nf\n").count() == 3),
        "two glyphs and a rule in each formula: {}",
        forms[0]
    );
    assert_eq!(
        messages.len(),
        1001,
        "1000 broken images and the 4097th formula"
    );
    assert!(
        messages[1000].contains("more than 4096 images"),
        "{}",
        messages[1000]
    );
}

#[test]
fn a_repeated_image_does_not_count_as_a_failed_source() {
    let files = vec![
        ("a.svg".to_owned(), formula_svg(0).into_bytes()),
        ("copy-of-a.svg".to_owned(), formula_svg(0).into_bytes()),
        ("b.svg".to_owned(), formula_svg(1).into_bytes()),
    ];
    let (forms, messages) = render_after_broken_images(1023, files);
    assert_eq!(forms.len(), 2);
    assert_eq!(messages.len(), 1023, "{:?}", messages.last());
}

#[test]
fn sizes_images_from_attributes_and_the_page() {
    let mut context = media_context(&[("photo.jpg", RGB_JPEG)]);
    let document = doc(
        &[],
        vec![
            Block::Para(vec![image("photo.jpg", "natural", &[])]),
            Block::Para(vec![image("photo.jpg", "two inches", &[("width", "2in")])]),
            Block::Para(vec![image("photo.jpg", "half", &[("width", "50%")])]),
            Block::Para(vec![image("photo.jpg", "pixels", &[("height", "96px")])]),
            Block::Para(vec![image("photo.jpg", "too wide", &[("width", "20in")])]),
        ],
    );
    let pdf = render_with(&document, &mut context);
    let body = text(&pdf);
    // The fixture is 16 x 12 pixels at 72 dpi, so 16 x 12 points.
    for size in [
        "q 16 0 0 12 ",
        "q 144 0 0 108 ",
        "q 234 0 0 175.5 ",
        "q 96 0 0 72 ",
        "q 468 0 0 351 ",
    ] {
        assert!(body.contains(size), "{size}");
    }
    // Each figure is centered in the 468-point content width.
    assert!(body.contains("q 16 0 0 12 298 "));
}

fn first_image_rect(pdf: &[u8]) -> [f64; 4] {
    let body = text(pdf);
    // An SVG form XObject draws its own content with `Do` too, so take the
    // last one: the page content stream comes after the form it shows.
    let at = body.rfind(" Do Q").expect("an image");
    let line_start = body[..at].rfind('q').expect("a matrix");
    let numbers: Vec<f64> = body[line_start..at]
        .split_whitespace()
        .filter_map(|word| word.parse().ok())
        .collect();
    [numbers[0], numbers[3], numbers[4], numbers[5]]
}

fn inline_image_line(style: &str) -> (f64, [f64; 4]) {
    sized_inline_image_line("8pt", style)
}

fn sized_inline_image_line(height: &str, style: &str) -> (f64, [f64; 4]) {
    let dot = png_rows(1, 0, &[vec![200]], 0);
    let mut line = words("Xx");
    line.push(Inline::Space);
    line.push(image(
        "dot.png",
        "dot",
        &[("height", height), ("style", style)],
    ));
    line.push(Inline::Space);
    line.extend(words("yy"));
    let mut context = media_context(&[("dot.png", &dot)]);
    let pdf = render_with(&doc(&[], vec![Block::Para(line)]), &mut context);
    (text_positions(&pdf)[0], first_image_rect(&pdf))
}

#[test]
fn vertical_align_places_an_inline_image_against_the_text_line() {
    let size = 11.0;
    let line_height = 1.4 * size;
    let half_leading = (line_height - size) / 2.0;
    let ascent = 0.78 * size;
    let descent = 0.22 * size;
    let image = 8.0;
    let baseline_drop = -0.2 * size;
    let (plain, _) = inline_image_line("");
    for (align, bottom) in [
        ("baseline", baseline_drop),
        ("middle", 0.25 * size - image / 2.0),
        ("top", half_leading + ascent - image),
        ("text-top", ascent - image),
        ("bottom", -half_leading - descent),
        ("text-bottom", -descent),
        ("-6pt", baseline_drop - 6.0),
        ("-1em", baseline_drop - size),
        ("-50%", baseline_drop - line_height / 2.0),
    ] {
        let (baseline, [_, height, _, y]) = inline_image_line(&format!("vertical-align: {align}"));
        assert!((height - 8.0).abs() < 0.01, "{align}: {height}");
        assert!(
            (y - baseline - bottom).abs() < 0.01,
            "{align}: the image bottom is {} from the baseline, not {bottom}",
            y - baseline
        );
        assert!(
            (baseline - plain).abs() < 0.01,
            "{align}: {baseline} {plain}"
        );
    }
}

#[test]
fn an_extreme_vertical_align_stays_bounded() {
    let (_, bounded) = inline_image_line("vertical-align: 720pt");
    let huge_length = format!("1{}pt", "0".repeat(300));
    for align in ["1e308em", huge_length.as_str(), "1e300%"] {
        let (_, rect) = inline_image_line(&format!("vertical-align: {align}"));
        assert!(
            rect.iter().all(|value| value.is_finite()),
            "{align}: {rect:?}"
        );
        assert_eq!(rect, bounded, "{align}");
        let (_, low) = inline_image_line(&format!("vertical-align: -{align}"));
        assert!((low[1] - 8.0).abs() < 0.01, "-{align}: {low:?}");
    }
}

#[test]
fn an_explicit_baseline_keeps_a_tall_image_in_the_text_line() {
    let (baseline, [_, height, _, y]) = sized_inline_image_line("20pt", "vertical-align: baseline");
    assert!((height - 20.0).abs() < 0.01, "{height}");
    assert!((y - baseline + 2.2).abs() < 0.01, "{y} {baseline}");
}

fn baselines(pdf: &[u8]) -> Vec<f64> {
    let mut lines: Vec<f64> = Vec::new();
    for y in text_positions(pdf) {
        if lines.last().is_none_or(|last| (last - y).abs() > 0.01) {
            lines.push(y);
        }
    }
    lines
}

#[test]
fn an_inline_image_inside_the_line_box_keeps_the_line_pitch() {
    let dot = png_rows(1, 0, &[vec![200]], 0);
    let below_inline_cap_and_line_box_top = "12.5pt";
    let small = || {
        image(
            "dot.png",
            "dot",
            &[("height", below_inline_cap_and_line_box_top)],
        )
    };
    let mut lines = words("one");
    lines.push(Inline::LineBreak);
    lines.extend(words("two"));
    lines.push(Inline::Space);
    lines.push(small());
    lines.push(Inline::LineBreak);
    lines.extend(words("three"));
    let mut heading = words("Heading");
    heading.push(Inline::Space);
    heading.push(small());
    let blocks = vec![
        Block::header(2, Attr::new("h", vec![], vec![]), heading),
        Block::Para(lines),
    ];
    let mut context = media_context(&[("dot.png", &dot)]);
    let with_images = baselines(&render_with(&doc(&[], blocks), &mut context));
    let plain = baselines(&render(&doc(
        &[],
        vec![
            header(2, "h", "Heading"),
            Block::Para(vec![
                Inline::Str("one".into()),
                Inline::LineBreak,
                Inline::Str("two".into()),
                Inline::LineBreak,
                Inline::Str("three".into()),
            ]),
        ],
    )));
    assert_eq!(with_images.len(), plain.len(), "{with_images:?} {plain:?}");
    for (with_image, plain) in with_images.iter().zip(&plain) {
        assert!(
            (with_image - plain).abs() < 0.01,
            "{with_images:?} {plain:?}"
        );
    }
}

#[test]
fn a_block_image_ignores_vertical_align() {
    let dot = png_rows(1, 0, &[vec![200]], 0);
    let document = doc(
        &[],
        vec![Block::Para(vec![image(
            "dot.png",
            "dot",
            &[("height", "40pt"), ("style", "vertical-align: middle")],
        )])],
    );
    let mut context = media_context(&[("dot.png", &dot)]);
    let pdf = render_with(&document, &mut context);
    let [w, h, _, _] = first_image_rect(&pdf);
    assert!((w - 40.0).abs() < 0.01, "{w}");
    assert!((h - 40.0).abs() < 0.01, "{h}");
}

#[test]
fn moves_a_tall_figure_to_the_next_page_and_fits_it_to_the_page() {
    // A gray PNG of 1 x 10 pixels: 1 x 10 points at its natural size.
    let tall_png = png_rows(1, 0, &vec![vec![128]; 10], 0);
    let mut blocks: Vec<Block> = (0..25)
        .map(|_| para("Some words for the first page."))
        .collect();
    blocks.push(Block::Para(vec![image(
        "tall.png",
        "tall",
        &[("height", "400pt")],
    )]));
    blocks.push(Block::Para(vec![image(
        "tall.png",
        "taller than a page",
        &[("height", "2000pt")],
    )]));
    let mut context = media_context(&[("tall.png", &tall_png)]);
    let pdf = render_with(&doc(&[], blocks), &mut context);
    let streams = content_streams(&pdf);
    assert!(!streams[0].contains(" Do Q"), "the figure leaves page 1");
    let tall = streams
        .iter()
        .position(|s| s.contains("q 40 0 0 400 "))
        .unwrap();
    assert!(tall >= 1);
    // The page has 648 points of height between the margins.
    let fitted = streams
        .iter()
        .position(|s| s.contains("q 64.8 0 0 648 "))
        .expect("the tall figure scales to the page height");
    assert!(fitted > tall);
    for stream in &streams {
        for line in stream.lines().filter(|line| line.ends_with(" Do Q")) {
            let numbers: Vec<f64> = line
                .split_whitespace()
                .filter_map(|word| word.parse().ok())
                .collect();
            let (h, y) = (numbers[3], numbers[5]);
            assert!(y >= 71.99 && y + h <= 720.01, "inside the margins: {line}");
        }
    }
}

#[test]
fn loads_images_from_files_data_uris_and_respects_the_sandbox() {
    let file = png_rows(1, 0, &[vec![200]], 0);
    let host = PureHost {
        files: BTreeMap::from([("pics/dot.png".into(), file.clone())]),
        ..PureHost::default()
    };
    let mut context = Context::new(Box::new(host));
    context.state.resource_path = vec!["pics".into()];
    let uri = format!("data:image/jpeg;base64,{}", base64(RGB_JPEG));
    let document = doc(
        &[],
        vec![
            Block::Para(vec![image("dot.png", "dot", &[])]),
            Block::Para(vec![image(&uri, "inline jpeg", &[])]),
        ],
    );
    let pdf = render_with(&document, &mut context);
    assert_eq!(image_objects(&pdf).len(), 2);

    let host = PureHost::sandboxed();
    let mut context = Context::new(Box::new(host));
    let document = doc(
        &[],
        vec![Block::Para(vec![image(
            "https://example.org/a.png",
            "remote",
            &[],
        )])],
    );
    let pdf = render_with(&document, &mut context);
    assert!(image_objects(&pdf).is_empty());
    assert!(text(&pdf).contains("([remote]) Tj"));
    assert!(context.diagnostics()[0].message.contains("sandbox"));

    // A file larger than the resource limit falls back.
    let mut context = media_context(&[("photo.jpg", RGB_JPEG)]);
    context.limits.max_resource_size = 100;
    let pdf = render_with(
        &doc(&[], vec![Block::Para(vec![image("photo.jpg", "big", &[])])]),
        &mut context,
    );
    assert!(image_objects(&pdf).is_empty());
    assert!(text(&pdf).contains("([big]) Tj"));
}

#[test]
fn keeps_small_images_in_the_text_line() {
    let mut context = media_context(&[("photo.jpg", RGB_JPEG)]);
    let mut inlines = words("An icon");
    inlines.push(Inline::Space);
    inlines.push(image("photo.jpg", "icon", &[("height", "10pt")]));
    inlines.push(Inline::Space);
    inlines.extend(words("in the text, then a big one"));
    inlines.push(Inline::Space);
    inlines.push(image("photo.jpg", "big", &[("height", "100pt")]));
    inlines.push(Inline::Space);
    inlines.extend(words("and more text."));
    let pdf = render_with(&doc(&[], vec![Block::Para(inlines)]), &mut context);
    let body = text(&pdf);
    assert!(body.contains("q 13.33 0 0 10 "), "the icon keeps its size");
    assert!(body.contains("q 133.33 0 0 100 "));
    let icon = body.find("q 13.33 0 0 10 ").unwrap();
    let before = body.find("(An icon ) Tj").unwrap();
    let after = body.find("( in the text, then a big one) Tj").unwrap();
    assert!(before < icon && icon < after);
    // The big image is on its own line between the two text runs.
    let big = body.find("q 133.33 0 0 100 ").unwrap();
    let more = body.find("(and more text.) Tj").unwrap();
    assert!(after < big && big < more);
}

fn baseline_svg(root: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40" {root}>
  <rect width="100" height="40" fill="#000"/>
</svg>"##
    )
}

fn svg_image_line(root: &str, style: &str) -> (f64, [f64; 4]) {
    let svg = baseline_svg(root);
    let mut line = words("Xx");
    line.push(Inline::Space);
    line.push(image(
        "formula.svg",
        "formula",
        &[("height", "8pt"), ("style", style)],
    ));
    line.push(Inline::Space);
    line.extend(words("yy"));
    let mut context = media_context(&[("formula.svg", svg.as_bytes())]);
    let pdf = render_with(&doc(&[], vec![Block::Para(line)]), &mut context);
    (text_positions(&pdf)[0], first_image_rect(&pdf))
}

#[test]
fn an_svg_states_the_baseline_of_its_own_content() {
    let size = 11.0;
    let (baseline, [_, height, _, plain]) = svg_image_line("", "");
    assert!((height - 8.0).abs() < 0.01, "{height}");
    assert!((plain - baseline + 0.2 * size).abs() < 0.01, "{plain}");

    // A MathJax formula states its depth as a negative `vertical-align` in
    // `ex` units of the root font size, so the baseline sits that far above
    // the bottom edge. The image is drawn 8 points tall, and the rect starts
    // at its bottom edge.
    let (svg_baseline, [_, height, _, bottom]) =
        svg_image_line(r#"style="vertical-align: -0.432ex""#, "");
    assert!((height - 8.0).abs() < 0.01, "{height}");
    assert!((svg_baseline - baseline).abs() < 0.01, "{svg_baseline}");
    // The baseline is 3.456 px above the bottom of a 40 px tall image, so it
    // keeps that share of the 8 points the image is drawn at.
    let baseline_above_bottom = 3.456 * 8.0 / 40.0;
    assert!(
        (bottom - baseline + baseline_above_bottom).abs() < 0.01,
        "the image bottom is {} from the baseline, not -{baseline_above_bottom}",
        bottom - baseline
    );
    // The baseline belongs to the document, not to the text around it.
    let (_, [_, _, _, small]) =
        svg_image_line(r#"style="vertical-align: -0.432ex; font-size: 32px""#, "");
    assert!((small - bottom).abs() < 0.01, "{small} {bottom}");

    let (_, [_, _, _, y]) = svg_image_line(
        r#"style="vertical-align: -0.432ex""#,
        "vertical-align: middle",
    );
    let (_, [_, _, _, middle]) = svg_image_line("", "vertical-align: middle");
    assert!((y - middle).abs() < 0.01, "{y} {middle}");
}

#[test]
fn an_svg_baseline_outside_its_own_height_is_ignored() {
    let (plain_baseline, [_, _, _, plain]) = svg_image_line("", "");
    for shift in ["1e300px", "-1e300px", "41px", "-41px"] {
        let root = format!(r#"style="vertical-align: {shift}""#);
        let (baseline, [_, height, _, bottom]) = svg_image_line(&root, "");
        assert!(
            (baseline - plain_baseline).abs() < 0.01,
            "{shift}: text at {baseline}"
        );
        assert!((height - 8.0).abs() < 0.01, "{shift}: height {height}");
        assert!((bottom - plain).abs() < 0.01, "{shift}: bottom {bottom}");
    }
}

#[test]
fn an_svg_with_a_baseline_keeps_its_line_at_any_height() {
    // The SVG baseline counts as an explicit placement, so the 1.15 em cap
    // of an inline image does not shrink it.
    let (_, [_, height, _, _]) = svg_image_line(r#"style="vertical-align: -0.432ex""#, "");
    assert!((height - 8.0).abs() < 0.01, "{height}");
    let tall = baseline_svg(r#"style="vertical-align: -0.432ex""#);
    let line = vec![
        Inline::Str("Xx".into()),
        Inline::Space,
        image("tall.svg", "tall", &[("height", "20pt")]),
    ];
    let mut context = media_context(&[("tall.svg", tall.as_bytes())]);
    let pdf = render_with(&doc(&[], vec![Block::Para(line)]), &mut context);
    let [_, height, _, _] = first_image_rect(&pdf);
    assert!((height - 20.0).abs() < 0.01, "{height}");
}

#[test]
fn the_image_byte_budget_comes_from_the_template_variable() {
    let file = jpeg(8, 20, 10, 3, false);
    let blocks = || vec![Block::Para(vec![image("photo.jpg", "Photo", &[])])];
    let render = |value: weavon_core::templates::Val| {
        let mut context = media_context(&[("photo.jpg", &file)]);
        let mut options = WriterOptions::default();
        options.variables.insert("pdf-max-image-bytes", value);
        let pdf =
            write_embedded_pdf_from_writer_options(&doc(&[], blocks()), &options, &mut context)
                .unwrap();
        (pdf, context)
    };

    // `-V pdf-max-image-bytes=10` lowers the budget below the JPEG size.
    let (pdf, context) = render(weavon_core::templates::Val::text("10"));
    assert!(image_objects(&pdf).is_empty());
    assert!(text(&pdf).contains("([Photo]) Tj"));
    let message = context
        .diagnostics()
        .iter()
        .find(|diagnostic| diagnostic.code == "W_PDF_IMAGE_FALLBACK")
        .map(|diagnostic| diagnostic.message.clone())
        .unwrap_or_default();
    assert!(message.contains("pdf-max-image-bytes"), "{message}");

    // A budget above the JPEG size embeds it.
    let (pdf, _) = render(weavon_core::templates::Val::text("1048576"));
    assert!(!image_objects(&pdf).is_empty());

    // Repeated `-V` flags accumulate as a list, and the last value wins.
    let (pdf, _) = render(weavon_core::templates::Val::List(vec![
        weavon_core::templates::Val::text("10"),
        weavon_core::templates::Val::text("1048576"),
    ]));
    assert!(!image_objects(&pdf).is_empty());
    let (pdf, _) = render(weavon_core::templates::Val::List(vec![
        weavon_core::templates::Val::text("1048576"),
        weavon_core::templates::Val::text("10"),
    ]));
    assert!(image_objects(&pdf).is_empty());

    // The default budget fits the same image.
    let mut context = media_context(&[("photo.jpg", &file)]);
    let pdf = render_with(&doc(&[], blocks()), &mut context);
    assert!(!image_objects(&pdf).is_empty());

    // Document metadata never changes the budget.
    let mut context = media_context(&[("photo.jpg", &file)]);
    let pdf = write_embedded_pdf_from_writer_options(
        &doc(&[("pdf-max-image-bytes", meta_text("10"))], blocks()),
        &WriterOptions::default(),
        &mut context,
    )
    .unwrap();
    assert!(!image_objects(&pdf).is_empty());
}

#[test]
fn the_image_byte_budget_accepts_its_bounds_and_rejects_invalid_values() {
    let one_page = doc(&[], vec![para("Hello")]);
    let max = weavon_pdf::MAX_EMBEDDED_IMAGE_BYTES;
    let max_text = max.to_string();
    for valid in ["1", "42", " 42 ", max_text.as_str()] {
        let mut options = WriterOptions::default();
        options.variables.insert(
            "pdf-max-image-bytes",
            weavon_core::templates::Val::text(valid),
        );
        let pdf = write_embedded_pdf_from_writer_options(&one_page, &options, &mut Context::pure())
            .unwrap_or_else(|err| panic!("expected '{valid}' to succeed, got {err:?}"));
        assert!(pdf.starts_with(b"%PDF-1.7"));
    }

    let over = (max + 1).to_string();
    for invalid in [
        "0",
        over.as_str(),
        "99999999999999999999999",
        "-5",
        "+5",
        "abc",
        "10.5",
        "",
    ] {
        let mut options = WriterOptions::default();
        options.variables.insert(
            "pdf-max-image-bytes",
            weavon_core::templates::Val::text(invalid),
        );
        let err = write_embedded_pdf_from_writer_options(&one_page, &options, &mut Context::pure())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("pdf-max-image-bytes") && err.contains(&max_text),
            "invalid '{invalid}' gave unexpected error: {err}"
        );
    }

    // Invalid non-scalar template values are rejected.
    for invalid in [
        weavon_core::templates::Val::Bool(true),
        weavon_core::templates::Val::Null,
        weavon_core::templates::Val::List(Vec::new()),
    ] {
        let mut options = WriterOptions::default();
        options.variables.insert("pdf-max-image-bytes", invalid);
        let err = write_embedded_pdf_from_writer_options(&one_page, &options, &mut Context::pure())
            .unwrap_err()
            .to_string();
        assert!(err.contains("pdf-max-image-bytes"), "{err}");
    }
}

#[test]
fn the_image_byte_budget_is_validated_in_direct_options() {
    let one_page = doc(&[], vec![para("Hello")]);
    for bad in [0, weavon_pdf::MAX_EMBEDDED_IMAGE_BYTES + 1] {
        let options = EmbeddedPdfOptions {
            max_image_bytes: bad,
            ..EmbeddedPdfOptions::default()
        };
        let err = write_embedded_pdf(&one_page, &options, &mut Context::pure())
            .unwrap_err()
            .to_string();
        assert!(err.contains("image byte budget"), "{bad}: {err}");
    }
}
