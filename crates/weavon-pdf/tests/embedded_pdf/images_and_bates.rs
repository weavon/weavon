use super::*;

fn minimal_valid_cmyk_jpeg() -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    // APP14 Adobe segment (transform = 0: inverted CMYK).
    out.extend_from_slice(&[
        0xFF, 0xEE, 0x00, 0x0E, b'A', b'd', b'o', b'b', b'e', 0x00, 0x64, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ]);
    // DQT table 0 (all 1s).
    out.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x43, 0x00]);
    out.extend_from_slice(&[1u8; 64]);
    // SOF0: 8-bit, 8x8, 4 components (1x1 sampling each, qt 0).
    out.extend_from_slice(&[
        0xFF, 0xC0, 0x00, 0x14, 0x08, 0x00, 0x08, 0x00, 0x08, 0x04, 0x01, 0x11, 0x00, 0x02, 0x11,
        0x00, 0x03, 0x11, 0x00, 0x04, 0x11, 0x00,
    ]);
    // DHT DC table 0: 1-bit code `0` -> symbol 0 (diff = 0).
    out.extend_from_slice(&[
        0xFF, 0xC4, 0x00, 0x14, 0x00, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00,
    ]);
    // DHT AC table 0: 1-bit code `0` -> symbol 0x00 (EOB).
    out.extend_from_slice(&[
        0xFF, 0xC4, 0x00, 0x14, 0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00,
    ]);
    // SOS: 4 components using DC0/AC0, Ss=0, Se=63, AhAl=0.
    out.extend_from_slice(&[
        0xFF, 0xDA, 0x00, 0x0E, 0x04, 0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x3F,
        0x00,
    ]);
    // 4 blocks * (1-bit DC=0 + 1-bit AC=EOB) = 8 zero bits = 0x00, then EOI.
    out.extend_from_slice(&[0x00, 0xFF, 0xD9]);
    out
}

fn minimal_adam7_png() -> Vec<u8> {
    // 2x2 RGB Adam7 interlaced PNG:
    // Pass 1 (0,0,8,8): 1x1 -> (0,0) = red (255,0,0)
    // Pass 2 (4,0,8,8): empty
    // Pass 3 (0,4,4,8): empty
    // Pass 4 (2,0,4,4): empty
    // Pass 5 (0,2,2,4): empty
    // Pass 6 (1,0,2,2): 1x1 -> (1,0) = green (0,255,0)
    // Pass 7 (0,1,1,2): 2x1 -> (0,1) = blue (0,0,255), (1,1) = white (255,255,255)
    let raw: Vec<u8> = vec![
        0, 255, 0, 0, // pass 1
        0, 0, 255, 0, // pass 6
        0, 0, 0, 255, 255, 255, 255, // pass 7
    ];
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(png_chunk(b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 1]));
    out.extend(png_chunk(b"IDAT", &zlib(&raw)));
    out.extend(png_chunk(b"IEND", b""));
    out
}

fn minimal_gif89a() -> Vec<u8> {
    // 2x2 GIF89a with 2-color GCT (red, blue) and LZW min_code_size=2.
    vec![
        b'G', b'I', b'F', b'8', b'9', b'a', // header
        2, 0, 2, 0, 0x80, 0, 0, // LSD: 2x2, GCT size 2
        255, 0, 0, 0, 0, 255, // GCT: color 0 red, color 1 blue
        0x2C, 0, 0, 0, 0, 2, 0, 2, 0, 0x00, // Image Descriptor 2x2
        2,    // LZW min code size = 2 (clear=4, eoi=5, 3-bit codes)
        3,    // sub-block len 3
        0x84, 0x0B, 0x05, // 3-bit LSB codes: 4(clear),0,1,0,1,5(eoi)
        0x00, // block terminator
        0x3B, // trailer
    ]
}

fn minimal_lossless_webp() -> Vec<u8> {
    // 1x1 VP8L solid pixel (G=100, R=200, B=50, A=255) using simple 1-symbol trees.
    let mut bit_buf = 0u128;
    let mut nbits = 0u32;
    let mut push = |val: u32, count: u32| {
        bit_buf |= u128::from(val) << nbits;
        nbits += count;
    };
    push(0, 14); // width - 1 = 0 -> width 1
    push(0, 14); // height - 1 = 0 -> height 1
    push(0, 1); // alpha_is_used = 0
    push(0, 3); // version = 0
    push(0, 1); // no transforms
    push(0, 1); // no color cache
    push(0, 1); // no meta prefix codes
    // 5 simple 1-symbol Huffman trees: G=100, R=200, B=50, A=255, D=0
    for sym in [100u32, 200, 50, 255, 0] {
        push(1, 1); // is_simple = 1
        push(0, 1); // num_symbols - 1 = 0 (1 symbol)
        push(1, 1); // is_first_8bits = 1
        push(sym, 8);
    }
    let byte_len = nbits.div_ceil(8) as usize;
    let mut vp8l = vec![0x2F];
    for i in 0..byte_len {
        vp8l.push(((bit_buf >> (i * 8)) & 0xFF) as u8);
    }
    let mut webp = b"RIFF".to_vec();
    let padded_len = vp8l.len() + (vp8l.len() & 1);
    let riff_size = (4 + 8 + padded_len) as u32;
    webp.extend_from_slice(&riff_size.to_le_bytes());
    webp.extend_from_slice(b"WEBP");
    webp.extend_from_slice(b"VP8L");
    webp.extend_from_slice(&(vp8l.len() as u32).to_le_bytes());
    webp.extend_from_slice(&vp8l);
    if vp8l.len() & 1 == 1 {
        webp.push(0);
    }
    webp
}

#[test]
fn downscales_oversized_png_screenshots_and_decodes_adam7_gif_webp_and_cmyk_jpeg() {
    // 1. Oversized 4000x3000 RGBA PNG (48 MB raw > 32 MiB cap) and 9000x40 RGB PNG (> 8192 px).
    // Compress zero scanlines directly so test construction is fast.
    let mut big_rgba_raw = Vec::with_capacity(3000 * (4000 * 4 + 1));
    for _ in 0..3000 {
        big_rgba_raw.push(0);
        big_rgba_raw.resize(big_rgba_raw.len() + 4000 * 4, 128);
    }
    let big_rgba = png(4000, 3000, 8, 6, &big_rgba_raw, &[]);
    drop(big_rgba_raw);

    let mut wide_rgb_raw = Vec::with_capacity(40 * (9000 * 3 + 1));
    for _ in 0..40 {
        wide_rgb_raw.push(0);
        wide_rgb_raw.resize(wide_rgb_raw.len() + 9000 * 3, 200);
    }
    let wide_rgb = png(9000, 40, 8, 2, &wide_rgb_raw, &[]);
    drop(wide_rgb_raw);

    let adam7 = minimal_adam7_png();
    let gif = minimal_gif89a();
    let webp = minimal_lossless_webp();
    let cmyk_jpg = minimal_valid_cmyk_jpeg();

    let mut ctx = media_context(&[
        ("big.png", &big_rgba),
        ("wide.png", &wide_rgb),
        ("adam7.png", &adam7),
        ("anim.gif", &gif),
        ("pic.webp", &webp),
        ("print.jpg", &cmyk_jpg),
    ]);
    let document = doc(
        &[("title", meta_text("Image Coverage"))],
        vec![
            Block::Para(vec![image("big.png", "Big screenshot", &[])]),
            Block::Para(vec![image("wide.png", "Wide banner", &[])]),
            Block::Para(vec![image("adam7.png", "Interlaced PNG", &[])]),
            Block::Para(vec![image("anim.gif", "GIF image", &[])]),
            Block::Para(vec![image("pic.webp", "WebP image", &[])]),
            Block::Para(vec![image("print.jpg", "CMYK photo", &[])]),
        ],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert!(
        ctx.diagnostics().is_empty(),
        "all 6 images must embed without fallback warnings: {:?}",
        ctx.diagnostics()
    );
    let objs = image_objects(&pdf);
    assert!(
        objs.len() >= 6,
        "expected >= 6 embedded images, got {}",
        objs.len()
    );
    assert!(
        !text(&pdf).contains("/DeviceCMYK"),
        "CMYK JPEG under PDF/A must convert cleanly to DeviceRGB"
    );
    let rep = weavon_pdf::check_pdf_compliance(&pdf, weavon_pdf::ComplianceStandard::All);
    assert!(rep.passed, "{}", rep.format_human());
}

#[test]
fn missing_image_help_mentions_path_and_non_pdf_assembly_says_input() {
    let mut ctx = Context::pure();
    let document = doc(
        &[],
        vec![Block::Para(vec![image(
            "does-not-exist.png",
            "Missing",
            &[],
        )])],
    );
    let _pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let diag = ctx
        .diagnostics()
        .iter()
        .find(|d| d.code == "W_PDF_IMAGE_FALLBACK")
        .expect("missing image diagnostic");
    let help = diag.help.as_deref().unwrap_or("");
    assert!(
        help.contains("path") || help.contains("--resource-path"),
        "missing image help should point to path/--resource-path, got: {help:?}"
    );
    assert!(
        !help.contains("non-interlaced PNG"),
        "missing image must not emit misleading format help: {help:?}"
    );

    let err = write_embedded_pdf(
        &doc(&[], vec![para("Body")]),
        &EmbeddedPdfOptions {
            prepend_pdfs: vec![b"plain text not pdf".to_vec()],
            ..EmbeddedPdfOptions::default()
        },
        &mut Context::pure(),
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("the input is not a PDF file"),
        "expected 'the input is not a PDF file', got: {err}"
    );
    assert!(!err.contains("the output is not a PDF file"), "{err}");
}

#[test]
fn never_hyphenates_centered_titles_or_headings_and_suppresses_page1_header() {
    let document = doc(
        &[("title", meta_text("Field Guide to Modern Documentation"))],
        vec![
            header(1, "h1", "Comprehensive Internationalization Documentation"),
            para("Body text."),
            Block::raw_block(Format("latex".into()), "\\newpage".into()),
            para("Second page body."),
        ],
    );
    let pdf =
        write_embedded_pdf(&document, &PdfPreset::Book.options(), &mut Context::pure()).unwrap();
    check_structure(&pdf);
    let streams = content_streams(&pdf);
    assert_eq!(streams.len(), 2);
    assert!(
        !streams[0].contains("/Subtype /Header>> BDC"),
        "book page 1 with title block must suppress running header"
    );
    assert!(
        streams[1].contains("/Subtype /Header>> BDC"),
        "book page 2 must render running header"
    );
    assert!(
        !streams[0].contains("<FEFF00AD>") && !streams[0].contains("(Docu) Tj"),
        "centered title and headings must not hyphenate:\n{}",
        streams[0]
    );
}

#[test]
fn redline_table_divs_and_adjacent_inline_spans_render_with_color_and_spacing() {
    let inserted_row = Row {
        attr: Attr::default(),
        cells: vec![Cell {
            attr: Attr::default(),
            align: Alignment::AlignDefault,
            row_span: 1,
            col_span: 1,
            content: vec![Block::div(
                Attr::new("", vec!["insertion".into()], Vec::new()),
                vec![Block::Plain(words("AddedRow"))],
            )],
        }],
    };
    let deleted_row = Row {
        attr: Attr::default(),
        cells: vec![Cell {
            attr: Attr::default(),
            align: Alignment::AlignDefault,
            row_span: 1,
            col_span: 1,
            content: vec![Block::div(
                Attr::new("", vec!["deletion".into()], Vec::new()),
                vec![Block::Plain(words("RemovedRow"))],
            )],
        }],
    };
    let table = Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default()].into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![Cell {
                    attr: Attr::default(),
                    align: Alignment::AlignDefault,
                    row_span: 1,
                    col_span: 1,
                    content: vec![Block::Plain(words("Item"))],
                }],
            }],
        },
        bodies: vec![TableBody {
            body: vec![inserted_row, deleted_row],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }));
    let adjacent_redline = Block::Para(vec![
        Inline::span(
            Attr::new("", vec!["deletion".into()], Vec::new()),
            vec![Inline::Str("twelve".into())],
        ),
        Inline::span(
            Attr::new("", vec!["insertion".into()], Vec::new()),
            vec![Inline::Str("twenty-four".into())],
        ),
    ]);
    let document = doc(&[], vec![table, adjacent_redline]);
    let pdf = write_embedded_pdf(
        &document,
        &EmbeddedPdfOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let stream = &content_streams(&pdf)[0];
    assert!(
        stream.contains("0 0.47 0.2 rg") && stream.contains("0.74 0.07 0.2 rg"),
        "table Div.insertion and Div.deletion must propagate green/red styling:\n{stream}"
    );
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    let page_text = &surface.page_texts[0].1;
    assert!(
        page_text.contains("twelve twenty-four"),
        "adjacent deletion+insertion spans must have clean spacing, got: {page_text:?}"
    );
}

#[test]
fn honors_yaml_toc_and_numbersections_and_strips_raw_tex_from_toc() {
    let heading_with_math = Block::header(
        1,
        Attr::new("calc", Vec::new(), Vec::new()),
        vec![
            Inline::Str("Rate".into()),
            Inline::Space,
            math(weavon_ast::MathType::InlineMath, r"\frac{a}{b}"),
            Inline::RawInline(Box::new((Format("latex".into()), r"\hspace{1pt}".into()))),
        ],
    );
    let document = doc(
        &[
            ("title", meta_text("YAML TOC Test")),
            ("toc", MetaValue::MetaBool(true)),
            ("numbersections", MetaValue::MetaBool(true)),
        ],
        vec![
            heading_with_math,
            para("Body."),
            header(2, "sub", "Details"),
            para("More."),
        ],
    );
    let pdf = write_embedded_pdf_from_writer_options(
        &document,
        &WriterOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    let all_text: String = surface
        .page_texts
        .iter()
        .map(|(_, t)| t.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("Contents"),
        "YAML toc: true must render TOC: {all_text}"
    );
    assert!(
        all_text.contains("1.1 Details"),
        "YAML numbersections: true must number sections: {all_text}"
    );
    assert!(
        all_text.contains("1 Rate a/b")
            && !all_text.contains(r"\frac")
            && !all_text.contains(r"\hspace"),
        "TOC must strip raw TeX formatting artifacts: {all_text}"
    );
}

#[test]
fn warns_on_unresolvable_mainfont_names_and_non_font_files() {
    for bad in ["NonExistentFontFamilyXYZ123", "/etc/passwd"] {
        let mut ctx =
            context_with_files(&[("/etc/passwd", b"root:x:0:0:root:/root:/bin/sh".to_vec())]);
        let document = doc(&[("mainfont", meta_text(bad))], vec![para("Hello")]);
        let _pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        assert!(
            ctx.diagnostics()
                .iter()
                .any(|d| d.code == "W_PDF_FONT_UNAVAILABLE"),
            "expected W_PDF_FONT_UNAVAILABLE for mainfont={bad}, got: {:?}",
            ctx.diagnostics()
        );
    }
}

#[test]
fn assembled_pdf_with_bates_avoids_duplicate_page_one_and_offsets_body_without_bates() {
    let cover = write_embedded_pdf(
        &doc(&[], vec![para("COVER_ONLY")]),
        &EmbeddedPdfOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let appendix = write_embedded_pdf(
        &doc(&[], vec![para("APPENDIX_ONLY")]),
        &EmbeddedPdfOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let body = doc(&[], vec![para("BODY_ONLY")]);

    // With Bates: no stale bare "1" page numbers on cover/body/appendix pages.
    let with_bates = write_embedded_pdf(
        &body,
        &EmbeddedPdfOptions {
            prepend_pdfs: vec![cover.clone()],
            append_pdfs: vec![appendix.clone()],
            bates: Some("CASE-000001".into()),
            ..EmbeddedPdfOptions::default()
        },
        &mut Context::pure(),
    )
    .unwrap();
    let surface = weavon_pdf::extract_pdf_audit_surface(&with_bates).unwrap();
    assert_eq!(surface.page_count, 3);
    for (idx, bates) in ["CASE-000001", "CASE-000002", "CASE-000003"]
        .iter()
        .enumerate()
    {
        let txt = &surface.page_texts[idx].1;
        assert!(
            txt.contains(bates),
            "page {} missing {bates}: {txt:?}",
            idx + 1
        );
        assert!(
            !txt.lines().any(|line| line.trim() == "1"),
            "page {} must not show stale bare page number '1' alongside {bates}: {txt:?}",
            idx + 1
        );
    }

    // Without Bates: body page is numbered 2 (offset by 1 prepended page), not 1.
    let without_bates = write_embedded_pdf(
        &body,
        &EmbeddedPdfOptions {
            prepend_pdfs: vec![cover],
            append_pdfs: vec![appendix],
            ..EmbeddedPdfOptions::default()
        },
        &mut Context::pure(),
    )
    .unwrap();
    let surface2 = weavon_pdf::extract_pdf_audit_surface(&without_bates).unwrap();
    assert!(
        surface2.page_texts[1]
            .1
            .lines()
            .any(|line| line.trim() == "2"),
        "body page 2 should show '2', got: {:?}",
        surface2.page_texts[1].1
    );
}

#[test]
fn fragment_fallback_excludes_tectonic_and_suppresses_contradictory_help() {
    // 1. Even if tectonic is installed, --pdf-fallback=fragment must NEVER invoke it
    // because tectonic ignores openin_any=p file isolation.
    let tectonic_host = FragmentHost::new(fragment_pdf(), &["tectonic"]);
    let tectonic_log = std::sync::Arc::clone(&tectonic_host.log);
    let mut tectonic_ctx = Context::new(Box::new(tectonic_host));
    let _pdf = write_embedded_pdf(
        &tikz_document(None),
        &EmbeddedPdfOptions {
            fallback: Some(PdfFallbackMode::Fragment),
            ..EmbeddedPdfOptions::default()
        },
        &mut tectonic_ctx,
    )
    .unwrap();
    let entries = tectonic_log.lock().unwrap();
    assert!(
        !entries.iter().any(|entry| entry.contains("tectonic")),
        "fragment fallback must never invoke tectonic: {:?}",
        *entries
    );
    for engine in ["lualatex", "xelatex", "pdflatex"] {
        assert!(
            entries
                .iter()
                .any(|entry| entry.contains(&format!("run {engine} "))),
            "expected isolated TeX engine {engine} in log: {:?}",
            *entries
        );
    }
    assert!(
        tectonic_ctx
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_FRAGMENT_FAILED"),
        "expected W_PDF_FRAGMENT_FAILED when only tectonic is installed: {:?}",
        tectonic_ctx.diagnostics()
    );
    for diag in tectonic_ctx.diagnostics() {
        let help = diag.help.as_deref().unwrap_or("");
        assert!(
            !help.contains("tectonic") && !help.contains("--pdf-fallback=fragment"),
            "help must not recommend tectonic or contradictorily suggest --pdf-fallback=fragment: {diag:?}"
        );
    }

    // 2. Isolated engines (e.g. pdflatex) still compile fragments cleanly.
    let pdf_host = FragmentHost::new(fragment_pdf(), &["pdflatex"]);
    let mut pdf_ctx = Context::new(Box::new(pdf_host));
    let pdf = write_embedded_pdf(
        &tikz_document(None),
        &EmbeddedPdfOptions {
            fallback: Some(PdfFallbackMode::Fragment),
            ..EmbeddedPdfOptions::default()
        },
        &mut pdf_ctx,
    )
    .unwrap();
    check_structure(&pdf);
    assert!(
        pdf_ctx.diagnostics().is_empty(),
        "{:?}",
        pdf_ctx.diagnostics()
    );
}

#[test]
fn display_equations_have_visible_vertical_spacing_and_upright_mathbf_in_pdf() {
    let document = doc(
        &[],
        vec![Block::Para(vec![
            Inline::Str("Before".into()),
            math(
                weavon_ast::MathType::DisplayMath,
                r"\mathbf{A} x \in \emptyset",
            ),
            Inline::Str("After".into()),
        ])],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    assert!(ctx.diagnostics().is_empty(), "{:?}", ctx.diagnostics());
    let stream = &content_streams(&pdf)[0];
    assert!(
        stream.contains("/F2 ") && !stream.contains("/F4 "),
        "\\mathbf{{A}} must use upright bold /F2, not bold-italic /F4:\n{stream}"
    );
    let (_, before_y) = text_xy(stream, "(Before)").expect("Before y");
    let (_, after_y) = text_xy(stream, "(After)").expect("After y");
    let normal_two_lines = 11.0 * 1.45 * 2.0;
    assert!(
        (before_y - after_y) > normal_two_lines + 8.0,
        "display equation should add visible vertical spacing: before_y={before_y}, after_y={after_y}"
    );
}

#[test]
fn jpeg_deadline_error_propagates_instead_of_swallowing_into_warning() {
    // A cancelled/expired context hitting CMYK JPEG decode must return Err,
    // never swallow the deadline error into a W_PDF_IMAGE_FALLBACK warning.
    let cmyk_jpg = minimal_valid_cmyk_jpeg();
    let mut ctx = media_context(&[("print.jpg", &cmyk_jpg)]);
    let cancel = weavon_core::CancelToken::new();
    cancel.cancel();
    ctx.set_cancel_token(Some(cancel));
    let document = doc(
        &[],
        vec![Block::Para(vec![image("print.jpg", "CMYK photo", &[])])],
    );
    let result = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx);
    assert!(
        result.is_err(),
        "deadline/cancel during JPEG decode must propagate Err, not swallow into warning"
    );
}

#[test]
fn sandbox_bundled_arimo_emits_no_warning_and_system_font_discovery_uses_host() {
    struct SandboxHost;
    impl Host for SandboxHost {
        fn is_sandboxed(&self) -> bool {
            true
        }
    }

    // 1. Explicitly requesting bundled Arimo / Cousine under --sandbox emits zero warnings.
    let mut sandbox_ctx = Context::new(Box::new(SandboxHost));
    let doc_bundled = doc(
        &[
            ("mainfont", meta_text("Arimo")),
            ("monofont", meta_text("Cousine")),
        ],
        vec![para("Bundled fonts under sandbox.")],
    );
    let pdf = write_embedded_pdf(
        &doc_bundled,
        &EmbeddedPdfOptions::default(),
        &mut sandbox_ctx,
    )
    .unwrap();
    check_structure(&pdf);
    assert!(
        sandbox_ctx.diagnostics().is_empty(),
        "bundled Arimo/Cousine under --sandbox must not emit W_PDF_FONT_UNAVAILABLE: {:?}",
        sandbox_ctx.diagnostics()
    );

    // 2. Non-sandboxed system font discovery routes env + directory queries through context.host().
    struct VirtualFontHost {
        font_dir: String,
        font_file: String,
        font_bytes: Vec<u8>,
        listed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }
    impl Host for VirtualFontHost {
        fn environment_variable(&mut self, name: &str) -> Option<weavon_ast::Text> {
            match name {
                "HOME" | "WINDIR" => Some(weavon_core::shared::text_from("/virtual-home")),
                _ => None,
            }
        }
        fn list_directory(&mut self, path: &str) -> std::io::Result<Vec<weavon_ast::Text>> {
            if path == self.font_dir {
                self.listed.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(vec![weavon_core::shared::text_from(&self.font_file)])
            } else {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            }
        }
        fn path_kind(
            &mut self,
            path: &str,
            _follow_links: bool,
        ) -> std::io::Result<weavon_core::PathKind> {
            let full = format!("{}/{}", self.font_dir, self.font_file);
            if path == full {
                Ok(weavon_core::PathKind::File)
            } else if path == self.font_dir {
                Ok(weavon_core::PathKind::Directory)
            } else {
                Ok(weavon_core::PathKind::Missing)
            }
        }
        fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
            let full = format!("{}/{}", self.font_dir, self.font_file);
            if path == full {
                Ok(self.font_bytes.clone())
            } else {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            }
        }
    }

    #[cfg(target_os = "macos")]
    let expected_dir = "/virtual-home/Library/Fonts".to_owned();
    #[cfg(target_os = "linux")]
    let expected_dir = "/virtual-home/.local/share/fonts".to_owned();
    #[cfg(target_os = "windows")]
    let expected_dir = "/virtual-home/Fonts".to_owned();

    let listed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut host_ctx = Context::new(Box::new(VirtualFontHost {
        font_dir: expected_dir,
        font_file: "VirtualCousine.ttf".to_owned(),
        font_bytes: weavon_data::fonts::cousine_regular().to_vec(),
        listed: std::sync::Arc::clone(&listed),
    }));
    host_ctx.set_compat_mode(weavon_core::CompatMode::Native);
    let doc_virtual = doc(
        &[("mainfont", meta_text("VirtualCousine"))],
        vec![para("Resolved via Host.")],
    );
    let pdf2 =
        write_embedded_pdf(&doc_virtual, &EmbeddedPdfOptions::default(), &mut host_ctx).unwrap();
    check_structure(&pdf2);
    assert!(
        listed.load(std::sync::atomic::Ordering::SeqCst),
        "system font discovery must call Host::list_directory"
    );
    assert!(
        host_ctx.diagnostics().is_empty(),
        "Host-discovered font must load cleanly without warnings: {:?}",
        host_ctx.diagnostics()
    );
    assert!(
        text(&pdf2).contains("+Cousine-Regular"),
        "expected virtual host font Cousine-Regular embedded in PDF"
    );
}

#[test]
fn bates_suppresses_css_page_counters_and_preserves_graphics_in_numeric_footers() {
    // 1. CSS @page margin box with counter(page) must not collide with Bates stamps on body pages.
    let css = "@page { @bottom-right { content: counter(page); } @bottom-center { content: \"Page \" counter(page) \" of \" counter(pages); } @top-left { content: \"KEEP_HEADER\"; } }";
    let body = doc(
        &[],
        vec![
            Block::raw_block(
                Format("html".into()),
                format!("<style>{css}</style>").into(),
            ),
            para("Body content with Bates."),
        ],
    );
    let pdf = write_embedded_pdf(
        &body,
        &EmbeddedPdfOptions {
            bates: Some("CASE-000001".into()),
            ..EmbeddedPdfOptions::default()
        },
        &mut Context::pure(),
    )
    .unwrap();
    check_structure(&pdf);
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    let page_txt = &surface.page_texts[0].1;
    assert!(
        page_txt.contains("CASE-000001"),
        "missing Bates stamp CASE-000001: {page_txt:?}"
    );
    assert!(
        page_txt.contains("KEEP_HEADER"),
        "non-counter CSS header should stay: {page_txt:?}"
    );
    assert!(
        !page_txt.contains("Page 1 of 1"),
        "CSS counter(page) box must be suppressed when Bates is active: {page_txt:?}"
    );

    // 2. Imported PDF whose footer block shares vector graphics (border rule `m ... l S`)
    // with a numeric page number `1` must NOT have its footer graphics deleted under Bates!
    let cover_css =
        "@page { @bottom-center { content: counter(page); border-top: 1pt solid #000000; } }";
    let cover_doc = doc(
        &[],
        vec![
            Block::raw_block(
                Format("html".into()),
                format!("<style>{cover_css}</style>").into(),
            ),
            para("COVER_WITH_FOOTER_RULE"),
        ],
    );
    let cover_pdf = write_embedded_pdf(
        &cover_doc,
        &EmbeddedPdfOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let cover_streams = content_streams(&cover_pdf);
    assert!(
        cover_streams[0].contains(" m ") && cover_streams[0].contains(" l S"),
        "cover page should draw a footer border line before assembly: {}",
        cover_streams[0]
    );

    let assembled = write_embedded_pdf(
        &doc(&[], vec![para("MAIN_BODY")]),
        &EmbeddedPdfOptions {
            prepend_pdfs: vec![cover_pdf],
            bates: Some("CASE-000001".into()),
            ..EmbeddedPdfOptions::default()
        },
        &mut Context::pure(),
    )
    .unwrap();
    check_structure(&assembled);
    // Page 1 is the imported cover wrapped in a Form XObject; its footer graphics (`m ... l S`)
    // must NOT have been deleted by strip_bare_pagination_footers!
    let inflated_bytes = inflate_streams(&assembled);
    let inflated = String::from_utf8_lossy(&inflated_bytes);
    assert!(
        inflated.contains(" m ") && inflated.contains(" l S"),
        "footer block containing vector rule graphics must not be deleted during Bates assembly"
    );
}
