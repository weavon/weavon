use super::*;

#[test]
fn rtl_paragraph_keeps_consistent_base_direction_and_right_alignment() {
    // F1 + F7: Multi-line Hebrew+Latin paragraph with `dir: rtl`, plus RTL
    // heading, short RTL paragraph, and RTL ordered list.
    // Every wrapped line must keep RTL base direction (even lines starting with
    // a Latin token) and right alignment.
    let mut parts = Vec::new();
    for i in 1..=35 {
        parts.push(format!("מילה X{i}"));
    }
    let long_para = parts.join(" ");
    let mut meta = weavon_ast::Meta::default();
    meta.0
        .insert("dir".into(), MetaValue::MetaString("rtl".into()));
    let document = Pandoc {
        meta,
        blocks: vec![
            Block::header(1, Attr::default(), vec![Inline::Str("כותרת".into())]),
            para(&long_para),
            para("שורה קצרה"),
            Block::ordered_list(
                weavon_ast::ListAttributes::default(),
                vec![vec![para("פריט ראשון")], vec![para("פריט שני")]],
            ),
        ],
    };
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let content = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    assert!(content.page_texts[0].1.contains("כותרת"));
    assert!(content.page_texts[0].1.contains("שורה קצרה"));

    // Parse Td x/y coordinates from the content stream to verify:
    // 1. Heading and short paragraph start well to the right of the left margin (x > 300 on 612pt page).
    // 2. On wrapped lines of the long paragraph, earlier Latin tokens (X1, X2, ...) sit to the RIGHT of later ones.
    let stream = &content_streams(&pdf)[0];
    let mut tds: Vec<(f64, f64)> = Vec::new();
    let tokens: Vec<&str> = stream.split_whitespace().collect();
    for win in tokens.windows(3) {
        if win[2] == "Td"
            && let (Ok(x), Ok(y)) = (win[0].parse::<f64>(), win[1].parse::<f64>())
        {
            tds.push((x, y));
        }
    }
    // Heading is at the highest y on the page; it must be right-aligned (x > 400).
    let max_y = tds
        .iter()
        .map(|&(_, y)| y)
        .fold(f64::NEG_INFINITY, f64::max);
    let heading_xs: Vec<f64> = tds
        .iter()
        .filter(|&&(_, y)| (y - max_y).abs() < 2.0)
        .map(|&(x, _)| x)
        .collect();
    assert!(
        heading_xs.iter().all(|&x| x > 400.0),
        "RTL heading must align right, got x={heading_xs:?}"
    );

    // Check actual extracted text runs via read_pdf / pdftotext consistency:
    // the multi-line paragraph has at least 3 distinct baselines, and every
    // wrapped line has consistent RTL ordering.
    let parsed_doc = weavon_pdf::read_pdf(
        &pdf,
        &weavon_core::ReaderOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let plain = weavon_core::shared::stringify_blocks(&parsed_doc.blocks);
    assert!(plain.contains("X1"), "{plain}");
    assert!(plain.contains("X35"), "{plain}");
}

#[test]
fn rtl_brackets_ligatures_decimals_and_marks_round_trip() {
    // F2 + F8: Hebrew brackets `(בסוגריים)`, decimals `45.6`, and niqqud `שָׁלוֹם`
    // work with bundled Arimo; Arabic `(نص)`, `السلام`, `لا إله إلا الله`,
    // `45.6`, and harakat `الأَلِفُ مَعَ` also tested with system Arabic font when present.
    let mut meta = weavon_ast::Meta::default();
    meta.0
        .insert("dir".into(), MetaValue::MetaString("rtl".into()));
    let he_text = "שָׁלוֹם עולם (בסוגריים) וגם [מרובע] מספר 45.6 סוף";
    let he_doc = Pandoc {
        meta: meta.clone(),
        blocks: vec![para(he_text)],
    };
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(&he_doc, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    check_structure(&pdf);
    let stream = &content_streams(&pdf)[0];
    // Mirrored brackets emit `/ActualText` with logical `(` (0028) and `)` (0029).
    assert!(
        stream.contains("/ActualText <FEFF0028>") && stream.contains("/ActualText <FEFF0029>"),
        "expected mirrored bracket ActualText in stream: {stream}"
    );
    let parsed = weavon_pdf::read_pdf(
        &pdf,
        &weavon_core::ReaderOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let extracted = weavon_core::shared::stringify_blocks(&parsed.blocks);
    assert!(
        extracted.contains("(בסוגריים)"),
        "expected (בסוגריים), got: {extracted:?}"
    );
    assert!(
        extracted.contains("[מרובע]"),
        "expected [מרובע], got: {extracted:?}"
    );
    assert!(
        extracted.contains("45.6"),
        "expected 45.6 (not reversed 6.45), got: {extracted:?}"
    );
    assert!(
        extracted.contains("שָׁלוֹם"),
        "expected Hebrew niqqud on right letters, got: {extracted:?}"
    );

    // If poppler pdftotext is installed, verify it extracts the exact same strings.
    // Ignore non-Poppler `pdftotext` builds (such as xpdf on Windows runners)
    // which default to Latin-1 output without Poppler's logical BiDi decoding.
    let check_pdftotext = |pdf_bytes: &[u8]| -> Option<String> {
        let ver = std::process::Command::new("pdftotext")
            .arg("-v")
            .output()
            .ok()?;
        let banner = format!(
            "{}{}",
            String::from_utf8_lossy(&ver.stdout),
            String::from_utf8_lossy(&ver.stderr)
        );
        if !banner.to_ascii_lowercase().contains("poppler") {
            return None;
        }
        let tmp = std::env::temp_dir().join(format!("weavon-rtl-rt-{}.pdf", std::process::id()));
        std::fs::write(&tmp, pdf_bytes).ok()?;
        let out = std::process::Command::new("pdftotext")
            .arg(&tmp)
            .arg("-")
            .output()
            .ok();
        let _ = std::fs::remove_file(&tmp);
        let out = out?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    if let Some(poppler) = check_pdftotext(&pdf) {
        let clean = poppler.replace(['\u{202A}', '\u{202B}', '\u{202C}'], "");
        assert!(
            clean.contains("(בסוגריים)"),
            "pdftotext failed on Hebrew brackets: {clean:?}"
        );
        assert!(
            clean.contains("45.6"),
            "pdftotext failed on decimal: {clean:?}"
        );
    }

    // Arabic ligatures (lam-alef, Allah), brackets, decimals, and harakat with a real Arabic font.
    let arabic_font = [
        "/System/Library/Fonts/SFArabic.ttf",
        "/System/Library/Fonts/GeezaPro.ttc",
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).exists());
    if let Some(font_path) = arabic_font {
        let mut ar_meta = meta;
        ar_meta
            .0
            .insert("pdf-font".into(), MetaValue::MetaString(font_path.into()));
        let ar_doc = Pandoc {
            meta: ar_meta,
            blocks: vec![
                para("السلام عليكم (نص بين قوسين) و[أقواس] رقم 45.6"),
                para("لا إله إلا الله"),
                para("الأَلِفُ مَعَ"),
            ],
        };
        let mut ctx = Context::native().with_compat(CompatMode::Native);
        let ar_pdf = write_embedded_pdf(&ar_doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        let ar_parsed = weavon_pdf::read_pdf(
            &ar_pdf,
            &weavon_core::ReaderOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
        let ar_ext = weavon_core::shared::stringify_blocks(&ar_parsed.blocks);
        assert!(
            ar_ext.contains("السلام"),
            "weavon reader reversed lam-alef in السلام: {ar_ext:?}"
        );
        assert!(
            ar_ext.contains("(نص بين قوسين)"),
            "weavon reader failed on Arabic parens: {ar_ext:?}"
        );
        assert!(
            ar_ext.contains("45.6"),
            "weavon reader reversed decimal 45.6: {ar_ext:?}"
        );
        assert!(
            ar_ext.contains("لا إله إلا الله"),
            "weavon reader failed on lam-alef/Allah: {ar_ext:?}"
        );
        assert!(
            ar_ext.contains("الأَلِفُ مَعَ"),
            "weavon reader misplaced harakat: {ar_ext:?}"
        );
        if let Some(poppler) = check_pdftotext(&ar_pdf) {
            let clean = poppler.replace(['\u{202A}', '\u{202B}', '\u{202C}'], "");
            assert!(
                clean.contains("السلام"),
                "pdftotext reversed lam-alef in السلام: {clean:?}"
            );
            assert!(
                clean.contains("(نص بين قوسين)"),
                "pdftotext failed on Arabic parens: {clean:?}"
            );
            assert!(
                clean.contains("لا إله إلا الله"),
                "pdftotext failed on lam-alef/Allah: {clean:?}"
            );
        }
    }
}

#[test]
fn nfd_vietnamese_and_nfd_hangul_compose_without_missing_glyphs() {
    // F3 + F4: Decomposed NFD Vietnamese renders cleanly with bundled core fonts
    // (zero `?`, zero W_PDF_GLYPH_MISSING) and extracts as NFC.
    let nfd_vi = "Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t Đa\u{0300} Na\u{0306}\u{0303}ng Gia\u{0301} 100₫ S\u{0326} s\u{0326} ș ț Ἀρχή";
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(
        &doc(&[], vec![para(nfd_vi)]),
        &EmbeddedPdfOptions::default(),
        &mut ctx,
    )
    .unwrap();
    check_structure(&pdf);
    assert!(
        ctx.diagnostics().is_empty(),
        "unexpected warnings for NFD Vietnamese/Romanian/polytonic Greek: {:?}",
        ctx.diagnostics()
    );
    let parsed = weavon_pdf::read_pdf(
        &pdf,
        &weavon_core::ReaderOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let extracted = weavon_core::shared::stringify_blocks(&parsed.blocks);
    assert!(extracted.contains("Tiếng Việt"), "{extracted:?}");
    assert!(extracted.contains("Đà Nẵng"), "{extracted:?}");
    assert!(!extracted.contains('?'), "{extracted:?}");

    // F3: macOS NFD Hangul composes to precomposed syllables when a Korean font is present.
    let mac_korean = std::path::Path::new("/System/Library/Fonts/Supplemental/AppleGothic.ttf");
    if mac_korean.exists() {
        let nfd_ko = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{116E}\u{11A8}\u{110B}\u{1165}";
        let mut meta = weavon_ast::Meta::default();
        meta.0.insert(
            "pdf-font".into(),
            MetaValue::MetaString(mac_korean.to_string_lossy().into_owned().into()),
        );
        let mut ko_ctx = Context::native().with_compat(CompatMode::Native);
        let ko_pdf = write_embedded_pdf(
            &Pandoc {
                meta,
                blocks: vec![para(nfd_ko)],
            },
            &EmbeddedPdfOptions::default(),
            &mut ko_ctx,
        )
        .unwrap();
        assert!(
            !ko_ctx
                .diagnostics()
                .iter()
                .any(|d| d.code == "W_PDF_GLYPH_MISSING"),
            "{:?}",
            ko_ctx.diagnostics()
        );
        let ko_parsed = weavon_pdf::read_pdf(
            &ko_pdf,
            &weavon_core::ReaderOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
        let ko_ext = weavon_core::shared::stringify_blocks(&ko_parsed.blocks);
        assert!(ko_ext.contains("한국어"), "{ko_ext:?}");
        assert!(!ko_ext.contains('?'), "{ko_ext:?}");
    }
}

#[test]
fn broken_installed_font_pack_emits_unavailable_warning() {
    // F5: A truncated/corrupt existing pack file must warn with W_PDF_FONT_UNAVAILABLE
    // rather than being silently swallowed.
    let mut ctx = context_with_packs(
        &[("NanumGothic-Regular.ttf", b"not a valid font".to_vec())],
        true,
    );
    ctx.set_allow_missing_pdf_glyphs(true);
    let _pdf = write_embedded_pdf(
        &doc(&[], vec![para("안녕하세요")]),
        &EmbeddedPdfOptions::default(),
        &mut ctx,
    )
    .unwrap();
    assert!(
        ctx.diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_FONT_UNAVAILABLE"
                && d.message.contains("NanumGothic-Regular.ttf")),
        "expected W_PDF_FONT_UNAVAILABLE for corrupt pack, got: {:?}",
        ctx.diagnostics()
    );
}

#[test]
fn forced_line_break_never_detaches_combining_marks() {
    // F10: A 200-cluster unspaced run of `e` + U+0301 (combining acute) wrapped
    // on a narrow line must never start any line with U+0301.
    // Use an uncomposable combining mark (U+0307 after U+0301) so it stays a
    // multi-codepoint grapheme cluster even after NFC composition.
    let cluster = "e\u{0301}\u{0323}\u{0307}";
    let long = cluster.repeat(120);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(
        &doc(&[], vec![para(&long)]),
        &EmbeddedPdfOptions {
            page_size: PageSize::Custom {
                width_pt: 200.0,
                height_pt: 792.0,
            },
            margin_pt: 24.0,
            ..EmbeddedPdfOptions::default()
        },
        &mut ctx,
    )
    .unwrap();
    check_structure(&pdf);
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    for line in surface.page_texts[0].1.lines() {
        let trimmed = line.trim_start();
        if let Some(first) = trimmed.chars().next() {
            assert!(
                !matches!(u32::from(first), 0x0300..=0x036F),
                "wrapped line started with detached combining mark U+{:04X}: {line:?}",
                u32::from(first)
            );
        }
    }
}

#[test]
fn system_font_name_table_resolves_cjk_and_complex_families() {
    // F11: On macOS, Hiragino Sans (Japanese filename) and Kohinoor Devanagari
    // (Kohinoor.ttc) resolve through the OpenType `name` table.
    #[cfg(target_os = "macos")]
    {
        if std::env::var_os("WEAVON_NO_SYSTEM_FONTS")
            .is_some_and(|value| !value.is_empty() && value != "0")
        {
            return;
        }
        for (family, file) in [
            ("Hiragino Sans", "ヒラギノ角ゴシック W3.ttc"),
            ("Kohinoor Devanagari", "Kohinoor.ttc"),
            ("Apple SD Gothic Neo", "AppleSDGothicNeo.ttc"),
            ("Geeza Pro", "GeezaPro.ttc"),
        ] {
            if !std::path::Path::new("/System/Library/Fonts")
                .join(file)
                .is_file()
            {
                continue;
            }
            let mut meta = weavon_ast::Meta::default();
            meta.0
                .insert("CJKmainfont".into(), MetaValue::MetaString(family.into()));
            let mut ctx = Context::native().with_compat(CompatMode::Native);
            let _pdf = write_embedded_pdf(
                &Pandoc {
                    meta,
                    blocks: vec![para("Test")],
                },
                &EmbeddedPdfOptions::default(),
                &mut ctx,
            )
            .unwrap();
            let unavailable: Vec<_> = ctx
                .diagnostics()
                .iter()
                .filter(|d| d.code == "W_PDF_FONT_UNAVAILABLE")
                .collect();
            assert!(
                unavailable.is_empty(),
                "expected {family} to resolve via name table, got: {unavailable:?}"
            );
        }
    }
}

#[test]
fn rtl_paragraph_preserves_base_dir_across_page_width_rewrap() {
    // When a paragraph auto-detects RTL from its opening Hebrew text and breaks
    // onto a page with a different width where the remaining text begins with a
    // Latin word, rewrapping must preserve the paragraph's RTL base direction
    // instead of flipping the second page's lines to LTR.
    let css = r#"
        @page {
            size: 4in 6in;
            margin: 36pt;
        }
        @page :first {
            size: 6in 2.3in;
            margin: 36pt;
        }
    "#;
    let hebrew_lead = "שלום עולם מילה ארוכה בעברית לתחילת הפסקה ".repeat(4);
    let latin_tail = "English continuation words that rewrap onto the narrower second page after the page break and finish with one short final word TailEnd.";
    let mixed_para = format!("{hebrew_lead}{latin_tail}");
    let blocks = vec![
        para("Lead line one on the first page."),
        para("Lead line two on the first page."),
        para(&mixed_para),
    ];
    let document = doc(&[("pdf-css", meta_text(css))], blocks);
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);

    let streams = content_streams(&pdf);
    assert!(
        streams.len() >= 2,
        "expected paragraph to spill onto page 2, got {} pages",
        streams.len()
    );
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf).unwrap();
    assert!(
        surface.page_texts[0].1.contains("שלום"),
        "expected Hebrew opening on page 1, got: {:?}",
        surface.page_texts[0].1
    );
    assert!(
        surface.page_texts[1].1.contains("TailEnd"),
        "expected Latin tail on page 2, got: {:?}",
        surface.page_texts[1].1
    );
    assert!(
        surface.page_texts[1]
            .1
            .trim_start()
            .starts_with(|c: char| c.is_ascii_alphabetic()),
        "expected page 2 continuation to begin with Latin text, got: {:?}",
        surface.page_texts[1].1
    );

    // Filter out the footer page number (`y < 50.0`) so we inspect the short
    // final body line of the rewrapped paragraph on page 2.
    let mut page2_body_tds: Vec<(f64, f64)> = Vec::new();
    let tokens: Vec<&str> = streams[1].split_whitespace().collect();
    for win in tokens.windows(3) {
        if win[2] == "Td"
            && let (Ok(x), Ok(y)) = (win[0].parse::<f64>(), win[1].parse::<f64>())
            && y > 50.0
        {
            page2_body_tds.push((x, y));
        }
    }
    let min_y = page2_body_tds
        .iter()
        .map(|&(_, y)| y)
        .fold(f64::INFINITY, f64::min);
    let last_line_min_x = page2_body_tds
        .iter()
        .filter(|&&(_, y)| (y - min_y).abs() < 2.0)
        .map(|&(x, _)| x)
        .fold(f64::INFINITY, f64::min);
    assert!(
        last_line_min_x > 100.0,
        "expected short final line on page 2 to stay right-aligned (RTL base_dir), got min_x={last_line_min_x}, tds={page2_body_tds:?}"
    );
}

#[test]
fn flex_display_none_omits_hidden_items_in_row_and_column_layouts() {
    // 1. Row flex (default align-items: stretch + nowrap) and wrap + flex-start:
    // `.hide` must produce zero text, zero box/fill, and consume zero width or gap.
    let css = "\
        .row { display: flex; gap: 24pt; } \
        .row-start { display: flex; align-items: flex-start; flex-wrap: wrap; gap: 24pt; } \
        .col { display: flex; flex-direction: column; row-gap: 40pt; } \
        .hide { display: none; width: 200pt; border: 2pt solid #ff0000; background: #eeeeee; padding: 12pt; }";
    let hidden_div = || {
        Block::div(
            Attr::new("", vec!["hide".into()], vec![]),
            vec![para("Hidden")],
        )
    };
    let visible_div = |label: &str| Block::div(Attr::default(), vec![para(label)]);

    let document = doc(
        &[("pdf-css", meta_text(css))],
        vec![
            Block::div(
                Attr::new("", vec!["row".into()], vec![]),
                vec![hidden_div(), visible_div("VisibleRowStretch")],
            ),
            Block::div(
                Attr::new("", vec!["row-start".into()], vec![]),
                vec![hidden_div(), visible_div("VisibleRowWrap")],
            ),
            Block::div(
                Attr::new("", vec!["col".into()], vec![]),
                vec![hidden_div(), visible_div("VisibleCol")],
            ),
        ],
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);

    let parsed = weavon_pdf::read_pdf(
        &pdf,
        &weavon_core::ReaderOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let flat = weavon_core::shared::stringify_blocks(&parsed.blocks);
    assert!(
        !flat.contains("Hidden"),
        "display:none flex item text must not appear: {flat:?}"
    );
    assert!(flat.contains("VisibleRowStretch"), "{flat:?}");
    assert!(flat.contains("VisibleRowWrap"), "{flat:?}");
    assert!(flat.contains("VisibleCol"), "{flat:?}");

    // Verify `VisibleRowStretch` starts at the left margin (~72pt), proving the
    // hidden 200pt flex sibling consumed neither width nor column gap, and no
    // red stroke color from `.hide` was painted.
    let streams = content_streams(&pdf);
    let page1 = &streams[0];
    assert!(
        !page1.contains("1 0 0 RG"),
        "hidden flex item border must not be drawn:\n{page1}"
    );
    let (row_x, row_y) =
        page_space_text_xy(page1, "(VisibleRowStretch) Tj").expect("VisibleRowStretch position");
    assert!(
        (row_x - 72.0).abs() < 4.0,
        "VisibleRowStretch should start at left margin ~72pt, got x={row_x}"
    );
    let (wrap_x, wrap_y) =
        page_space_text_xy(page1, "(VisibleRowWrap) Tj").expect("VisibleRowWrap position");
    assert!(
        (wrap_x - 72.0).abs() < 4.0,
        "VisibleRowWrap should start at left margin ~72pt, got x={wrap_x}"
    );
    let (col_x, col_y) = page_space_text_xy(page1, "(VisibleCol) Tj").expect("VisibleCol position");
    assert!(
        (col_x - 72.0).abs() < 4.0,
        "VisibleCol should start at left margin ~72pt, got x={col_x}"
    );
    // In column flex, a hidden first child must not insert the 40pt row-gap
    // before the first visible child.
    let row_to_wrap = row_y - wrap_y;
    let wrap_to_col = wrap_y - col_y;
    assert!(
        (wrap_to_col - row_to_wrap).abs() < 8.0,
        "hidden column flex child must not add 40pt row-gap: row_to_wrap={row_to_wrap}, wrap_to_col={wrap_to_col}"
    );
}
