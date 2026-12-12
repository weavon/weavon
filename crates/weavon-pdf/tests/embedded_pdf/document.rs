use super::*;

#[test]
fn writes_a_valid_pdf_file_structure() {
    let pdf = render(&doc(&[], vec![para("Hello, world.")]));
    let objects = check_structure(&pdf);
    assert!(objects > 10);
    assert_eq!(page_count(&pdf), 1);
    let body = text(&pdf);
    assert!(body.contains("(Hello, world.) Tj"));
    // One embedded TrueType subset as a CID font with a Unicode map; no
    // standard Type 1 font and no WinAnsi encoding.
    for entry in [
        "/Subtype /Type0",
        "/Encoding /Identity-H",
        "/Subtype /CIDFontType2",
        "/CIDToGIDMap /Identity",
        "/CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >>",
        "+Arimo",
        " /W [",
        "/FontFile2 ",
        "/ToUnicode ",
        " /Length1 ",
    ] {
        assert!(body.contains(entry), "{entry}");
    }
    assert_eq!(body.matches("/FontFile2 ").count(), 1, "only the used face");
    assert!(!body.contains("/Type1") && !body.contains("WinAnsi"));
    // PDF/A-2u with PDF/UA-1 by default.
    assert!(body.contains(
        "/OutputIntents [<< /Type /OutputIntent /S /GTS_PDFA1 /OutputConditionIdentifier (sRGB)"
    ));
    assert!(body.contains("<pdfaid:part>2</pdfaid:part>"));
    assert!(body.contains("<pdfaid:conformance>U</pdfaid:conformance>"));
    assert!(body.contains("<pdfuaid:part>1</pdfuaid:part>"));
    assert!(body.contains("/MediaBox [0 0 612 792]"));
    assert!(body.contains("/Lang (en)"));
    assert!(body.contains("/ViewerPreferences << /DisplayDocTitle true >>"));
    assert!(body.contains("/Creator (Weavon) /Producer (Weavon Embedded PDF Engine)"));
}

#[test]
fn an_untitled_pdf_ua_document_gets_a_title() {
    let info_title = |body: &str| -> Option<String> {
        let end = body.find(" /Creator (Weavon)")?;
        let start = body[..end].rfind("\n<< /Title ")? + "\n<< /Title ".len();
        let title = &body[start..end];
        (!title.contains("endobj")).then(|| title.to_owned())
    };
    let dc_title = |body: &str| -> Option<String> {
        let start = body.find("<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">")? + 48;
        let end = start + body[start..].find("</rdf:li>")?;
        Some(body[start..end].to_owned())
    };
    let cases = [
        (
            vec![para("Body first."), header(1, "a", "First heading")],
            "First heading",
            true,
        ),
        (
            vec![para("Body first."), header(2, "a", "First heading")],
            "First heading",
            false,
        ),
        (vec![para("No heading at all.")], "Untitled", true),
    ];
    for (blocks, expected, expect_ua) in cases {
        let pdf = render(&doc(&[], blocks));
        check_structure(&pdf);
        let body = text(&pdf);
        assert_eq!(info_title(&body), Some(utf16_hex(expected)), "{expected}");
        assert_eq!(dc_title(&body).as_deref(), Some(expected));
        assert_eq!(
            body.contains("<pdfuaid:part>1</pdfuaid:part>"),
            expect_ua,
            "PDF/UA-1 claim mismatch for {expected}"
        );
    }
    // Without PDF/UA-1 the engine does not invent a title.
    let options = EmbeddedPdfOptions {
        standards: Some(vec![PdfStandard::A2b]),
        ..EmbeddedPdfOptions::default()
    };
    let pdf =
        write_embedded_pdf(&doc(&[], vec![para("x")]), &options, &mut Context::pure()).unwrap();
    let body = text(&pdf);
    assert_eq!(info_title(&body), None);
    assert!(!body.contains("<dc:title>"));
}

#[test]
fn a_shared_glyph_keeps_both_characters_for_extraction() {
    let pdf = render(&doc(&[], vec![para("1\u{2044}2 and 3\u{2215}4")]));
    check_structure(&pdf);
    let raw = String::from_utf8_lossy(&inflate_streams(&pdf)).into_owned();
    assert_eq!(
        raw.matches("/Span << /ActualText <FEFF2215> >> BDC ")
            .count(),
        1
    );
    assert_eq!(raw.matches("BDC").count(), raw.matches("EMC").count());
    // `/ToUnicode` keeps the first character of the glyph.
    assert!(text(&pdf).contains("\u{2044}"));
}

#[test]
fn renders_a_rich_document_with_links_outlines_and_metadata() {
    let mut context = Context::pure();
    let pdf = write_embedded_pdf(
        &rich_document(),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    check_structure(&pdf);
    let body = text(&pdf);

    // Metadata in UTF-16BE, and the language.
    assert!(body.contains(&format!(
        "/Title {}",
        utf16_hex("Rich Report \u{2013} \u{dc}nic\u{f6}de")
    )));
    assert!(body.contains(&format!(
        "/Author {}",
        utf16_hex("Ada Lovelace, Grace Hopper")
    )));
    assert!(body.contains("/Lang (de-DE)"));

    // The outline has the three headings with the H3 under the H2.
    assert!(body.contains("/PageMode /UseOutlines"));
    for title in ["Introduction", "Details", "Deep dive"] {
        assert!(
            body.contains(&format!("/Title {}", utf16_hex(title))),
            "{title}"
        );
    }
    assert!(body.contains("/Type /Outlines"));
    assert!(body.contains("/Count 1 /Dest"), "the H2 has one child");

    // Links: one URI, the internal anchor and the footnote; no script.
    assert!(body.contains("/Subtype /Link"));
    assert!(body.contains("/A << /S /URI /URI (https://example.org/a%20b) >>"));
    let internal = body.matches("/Border [0 0 0] /Dest [").count();
    assert_eq!(internal, 2, "the #sec link and the footnote link");
    assert_eq!(body.matches("/S /URI").count(), 1);
    assert!(!body.to_ascii_lowercase().contains("javascript"));

    // Text and styles.
    for snippet in [
        "(Introduction) Tj",
        "(bold) Tj",
        "(let x = 1;) Tj",
        "(fn main\\(\\) {) Tj",
        "(    println!\\(\"hi\"\\);) Tj",
        "(Needs TeX) Tj",
        "(Warning) Tj",
        "(Back up your data first.) Tj",
        "(Hinweis) Tj",
        "(A footnote.) Tj",
        "(iii\\)) Tj",
        "(\u{2022}) Tj",
        "(Engine comparison) Tj",
    ] {
        assert!(body.contains(snippet), "{snippet}");
    }
    for color in [
        "0.08 0.34 0.68 rg", // link
        "0 0.47 0.2 rg",     // insertion
        "0.74 0.07 0.2 rg",  // deletion
        "0.95 0.96 0.97 rg", // code block fill
        "0.92 0.94 0.97 rg", // table header fill
        "0.86 0.58 0.08 rg", // warning callout accent
        "0.75 0.78 0.82 rg", // block quote bar
    ] {
        assert!(body.contains(color), "{color}");
    }
    assert!(body.contains("/F2 22 Tf"), "H1 size");
    assert!(body.contains("/F2 17 Tf"), "H2 size");
    assert!(body.contains("/F2 14 Tf"), "H3 size");
    assert!(body.contains("/F5 "), "code font");
    assert!(context.diagnostics().is_empty());
}

#[test]
fn writes_only_ascii_after_the_binary_header() {
    let pdf = render(&doc(
        &[("title", meta_text("\u{4E2D}\u{6587} title"))],
        vec![para(
            "na\u{ef}ve \u{2014} \u{201C}quoted\u{201D} \u{2192} \u{2264} \u{4E2D} \u{1F600} caf\u{e9}",
        )],
    ));
    check_structure(&pdf);
    // The file syntax and the content streams are ASCII. Only the XMP
    // metadata has UTF-8 text.
    let streams = raw_streams(&pdf);
    let mut outside = Vec::new();
    let mut copied = HEADER.len();
    for stream in &streams {
        outside.extend_from_slice(&pdf[copied..stream.data.start]);
        copied = stream.data.end;
        if stream.dict.contains("/Subtype /XML") {
            assert!(String::from_utf8(pdf[stream.data.clone()].to_vec()).is_ok());
        } else if stream.dict.contains(" /Length1 ") || stream.dict.contains(" /N 3") {
            // A font program or the ICC profile is binary data.
        } else {
            assert!(inflate(&pdf[stream.data.clone()]).iter().all(u8::is_ascii));
        }
    }
    outside.extend_from_slice(&pdf[copied..]);
    assert!(outside.iter().all(u8::is_ascii));
    let body = text(&pdf);
    // The core fonts have the Latin, punctuation and arrow glyphs; a glyph
    // that no font has becomes `?`.
    assert!(body.contains(
        "(na\u{ef}ve \u{2014} \u{201C}quoted\u{201D} \u{2192} \u{2264} ? ? caf\u{e9}) Tj"
    ));
    assert!(body.contains(&utf16_hex("\u{4E2D}\u{6587} title")));
}

#[test]
fn paginates_long_documents_with_page_numbers() {
    let sentence =
        "The quick brown fox jumps over the lazy dog and keeps running across the field.";
    let mut blocks = Vec::new();
    for section in 0..12 {
        blocks.push(header(1, &format!("s{section}"), "Section"));
        for _ in 0..12 {
            blocks.push(para(&format!("{sentence} {sentence} {sentence}")));
        }
    }
    let pdf = render(&doc(&[], blocks));
    check_structure(&pdf);
    let pages = page_count(&pdf);
    assert!(pages >= 5, "{pages} pages");
    let body = text(&pdf);
    assert!(body.contains(&format!("/Count {pages} >>")));
    for number in 1..=pages {
        assert!(
            body.contains(&format!("({number}) Tj ET")),
            "page number {number}"
        );
    }

    // No heading sits alone at the bottom of a page: each page that
    // contains a heading has body text after it.
    for content in body.split("stream\n").skip(1) {
        if let Some(position) = content.find("(Section) Tj") {
            assert!(content[position..].contains("(The quick"));
        }
    }

    let options = EmbeddedPdfOptions {
        page_numbers: false,
        ..EmbeddedPdfOptions::default()
    };
    let pdf =
        write_embedded_pdf(&doc(&[], vec![para("x")]), &options, &mut Context::pure()).unwrap();
    assert!(!text(&pdf).contains("(1) Tj"));
}

#[test]
fn source_date_epoch_gives_identical_bytes_on_different_clocks() {
    let run = |clock: i64, epoch: Option<i64>| {
        let host = PureHost {
            time: Timestamp {
                unix_seconds: clock,
                nanoseconds: 123,
                utc_offset_minutes: 0,
            },
            ..PureHost::default()
        };
        let mut context = Context::new(Box::new(host));
        if epoch.is_some() {
            context.set_source_date_epoch(epoch);
        }
        write_embedded_pdf(
            &rich_document(),
            &EmbeddedPdfOptions::default(),
            &mut context,
        )
        .unwrap()
    };
    let first = run(1, Some(1_700_000_000));
    let second = run(2_000_000_000, Some(1_700_000_000));
    assert_eq!(first, second);
    let body = text(&first);
    assert!(body.contains("/CreationDate (D:20231114221320Z) /ModDate (D:20231114221320Z)"));
    assert_ne!(
        first,
        run(1_700_000_000, Some(1_700_000_001)),
        "the epoch changes the bytes"
    );

    // With no epoch, the host clock gives the dates.
    let clocked = text(&run(0, None));
    assert!(clocked.contains("/CreationDate (D:19700101000000Z)"));

    // In native mode the host variable gives the epoch.
    let host = PureHost {
        environment: BTreeMap::from([("SOURCE_DATE_EPOCH".into(), "86400".into())]),
        ..PureHost::default()
    };
    let mut context = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    let pdf = write_embedded_pdf(
        &rich_document(),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    assert!(text(&pdf).contains("/CreationDate (D:19700102000000Z)"));
}

#[test]
fn warns_about_unsupported_raw_latex() {
    let mut context = Context::pure();
    let document = doc(
        &[],
        vec![
            para("Before."),
            Block::raw_block(
                Format::new("latex"),
                "\\usepackage{tikz}\n\\begin{tikzpicture}\\draw (0,0) -- (1,1);\\end{tikzpicture}"
                    .into(),
            ),
            Block::raw_block(Format::new("tex"), "\\newpage".into()),
            Block::raw_block(
                Format::new("html"),
                "<table><tr><td>skipped</td></tr></table>".into(),
            ),
            para("After."),
        ],
    );
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    // The package, the environment and the raw HTML each give a warning.
    let diagnostics = context.diagnostics();
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(
        codes,
        [
            "W_PDF_LATEX_PACKAGE_UNSUPPORTED",
            "W_PDF_UNSUPPORTED_RAW_LATEX",
            "W_PDF_RAW_HTML_IGNORED"
        ]
    );
    assert!(diagnostics[0].message.contains("tikz"));
    assert!(diagnostics[1].message.contains("\\begin{tikzpicture}"));
    assert!(
        diagnostics[1]
            .help
            .as_deref()
            .is_some_and(|help| help.contains("--pdf-fallback=fragment"))
    );
    assert!(diagnostics[2].message.contains("<table>"));
    assert_eq!(page_count(&pdf), 2, "\\newpage starts a new page");
    assert!(!text(&pdf).contains("skipped"));
}

#[test]
fn stops_at_the_page_limit() {
    let blocks = (0..400).map(|_| para("A line of text.")).collect();
    let options = EmbeddedPdfOptions {
        max_pages: 2,
        ..EmbeddedPdfOptions::default()
    };
    let error = write_embedded_pdf(&doc(&[], blocks), &options, &mut Context::pure()).unwrap_err();
    assert!(
        matches!(&error, Error::Pdf(message) if message.contains("more than 2 pages")),
        "{error:?}"
    );
}

#[test]
fn stops_at_the_output_size_limit() {
    let blocks = (0..30)
        .map(|_| para("Some words for the size limit."))
        .collect();
    let mut context = Context::pure();
    context.limits.max_output_size = 3000;
    let error = write_embedded_pdf(
        &doc(&[], blocks),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap_err();
    assert_eq!(
        error,
        Error::Pdf("The PDF output exceeds 3000 bytes.".into())
    );

    // A large document stops during layout, before the whole file exists.
    let blocks = (0..5000)
        .map(|_| para("Some words for the size limit."))
        .collect();
    let mut context = Context::pure();
    context.limits.max_output_size = 20_000;
    let error = write_embedded_pdf(
        &doc(&[], blocks),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap_err();
    assert_eq!(
        error,
        Error::Pdf("The PDF output exceeds 20000 bytes.".into())
    );
}

#[test]
fn stops_at_the_deadline() {
    let mut context = Context::pure();
    context.set_deadline(Some(Instant::now()));
    let error = write_embedded_pdf(
        &rich_document(),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap_err();
    assert_eq!(error, Error::Timeout);
}

#[test]
fn removes_unsafe_links() {
    let document = doc(
        &[],
        vec![Block::Para(vec![
            link("javascript:alert(1)", "a"),
            Inline::Space,
            link(" JavaScript:alert(2)", "b"),
            Inline::Space,
            link("java\tscript:alert(3)", "c"),
            Inline::Space,
            link("data:text/html,x", "d"),
            Inline::Space,
            link("#missing", "e"),
            Inline::Space,
            link("mailto:someone@example.org", "f"),
        ])],
    );
    let body = text(&render(&document));
    // The XMP packet has `rdf:Description`, so the check looks for the
    // scheme and the word `javascript`.
    let lower = body.to_ascii_lowercase();
    assert!(!lower.contains("script:") && !lower.contains("javascript"));
    assert!(!body.contains("data:"));
    assert_eq!(body.matches("/Subtype /Link").count(), 1);
    assert!(body.contains("/URI (mailto:someone@example.org)"));
    // The text of each removed link stays as plain text in one run. A link
    // to a missing anchor keeps the link color but gets no link area.
    assert!(body.contains("(a b c d ) Tj"));
}

#[test]
fn runs_in_process_on_a_sandboxed_host() {
    let mut context = Context::new(Box::new(PureHost::sandboxed()));
    assert!(context.host().is_sandboxed());
    let pdf = write_embedded_pdf(
        &rich_document(),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    check_structure(&pdf);
}

#[test]
fn survives_deeply_nested_documents() {
    let mut block = para("core");
    for _ in 0..20_000 {
        block = Block::BlockQuote(vec![block]);
    }
    let mut inline = Inline::Str("deep".into());
    for _ in 0..20_000 {
        inline = Inline::Emph(vec![inline]);
    }
    let document = doc(&[], vec![block, Block::Para(vec![inline])]);
    let pdf = render(&document);
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains("(core) Tj") && body.contains("(deep) Tj"));
    drop_deep(document);
}

#[test]
fn splits_overlong_words_and_code_lines() {
    let long = "x".repeat(2000);
    let document = doc(
        &[],
        vec![
            para(&long),
            Block::code_block(Attr::default(), "y".repeat(2000).into()),
        ],
    );
    let pdf = render(&document);
    check_structure(&pdf);
    // Each line fits in the 468 pt content width.
    let body = text(&pdf);
    let x_width = 500.0 * 11.0 / 1000.0;
    let per_line = (468.0 / x_width) as usize;
    assert!(body.contains(&format!("({}) Tj", "x".repeat(per_line))));
    assert!(!body.contains(&format!("({}", "x".repeat(per_line + 1))));
}

#[test]
fn repeats_table_headers_across_pages() {
    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(words(text))],
    };
    let row = |left: &str, right: &str| Row {
        attr: Attr::default(),
        cells: vec![cell(left), cell(right)],
    };
    let table = Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            };
            2
        ],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![row("Key", "Value")],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: (0..120)
                .map(|index| row(&format!("k{index}"), "v"))
                .collect(),
        }],
        foot: TableFoot::default(),
    };
    let pdf = render(&doc(&[], vec![Block::Table(Box::new(table))]));
    check_structure(&pdf);
    let pages = page_count(&pdf);
    assert!(pages >= 3);
    assert_eq!(text(&pdf).matches("(Key) Tj").count(), pages);
}

#[test]
fn reads_settings_from_writer_options_and_metadata() {
    let document = doc(
        &[
            ("title", meta_text("Meta title")),
            (
                "geometry",
                MetaValue::MetaList(vec![MetaValue::MetaString("margin=2cm".into())]),
            ),
        ],
        vec![para("Body.")],
    );
    let mut options = WriterOptions::default();
    options.variables.insert("papersize", "a4");
    options.variables.insert("title", "Variable title");
    options.variables.insert("fontsize", "12pt");
    options.variables.insert("pagestyle", "empty");
    let pdf =
        write_embedded_pdf_from_writer_options(&document, &options, &mut Context::pure()).unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert!(body.contains("/MediaBox [0 0 595.28 841.89]"));
    assert!(body.contains(&format!("/Title {}", utf16_hex("Variable title"))));
    assert!(body.contains("(Variable title) Tj"));
    assert!(body.contains("/F1 12 Tf"));
    assert!(!body.contains("(1) Tj"));
    // A 2 cm margin puts the body text at x = 56.69.
    assert!(body.contains("56.69 "));
}

#[test]
fn rejects_invalid_options() {
    let document = doc(&[], vec![para("x")]);
    for options in [
        EmbeddedPdfOptions {
            margin_pt: 300.0,
            ..EmbeddedPdfOptions::default()
        },
        EmbeddedPdfOptions {
            font_size_pt: f64::NAN,
            ..EmbeddedPdfOptions::default()
        },
        EmbeddedPdfOptions {
            page_size: PageSize::Custom {
                width_pt: 10.0,
                height_pt: 10.0,
            },
            ..EmbeddedPdfOptions::default()
        },
        EmbeddedPdfOptions {
            max_pages: 0,
            ..EmbeddedPdfOptions::default()
        },
    ] {
        let error = write_embedded_pdf(&document, &options, &mut Context::pure()).unwrap_err();
        assert!(matches!(error, Error::Pdf(_)), "{options:?}");
    }
}

/// Writes `number` as a name of lowercase letters, for example `baa`.
fn letter_name(mut number: usize) -> String {
    let mut name = String::from("x");
    loop {
        name.push(char::from(b'a' + (number % 26) as u8));
        number /= 26;
        if number == 0 {
            return name;
        }
    }
}

#[test]
fn scans_large_raw_latex_in_linear_time() {
    let mut raw = String::new();
    let mut count = 0;
    while raw.len() < 200_000 {
        raw.push('\\');
        raw.push_str(&letter_name(count));
        raw.push(' ');
        count += 1;
    }
    assert!(count > 20_000, "{count} distinct commands");
    let document = doc(
        &[],
        vec![Block::raw_block(Format::new("latex"), raw.into())],
    );
    let mut context = Context::pure();
    let started = Instant::now();
    write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    let elapsed = started.elapsed();
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(elapsed.as_secs_f64() < 3.0, "{elapsed:?}");
    }
    let diagnostics = context.diagnostics();
    assert_eq!(diagnostics.len(), 1);
    let message = &diagnostics[0].message;
    assert_eq!(message.matches('\\').count(), 5, "{message}");
    assert!(message.ends_with(", ...."), "{message}");
}

#[test]
fn writes_many_flat_outline_items_in_linear_time() {
    let blocks = (0..10_000)
        .map(|index| header(6, &format!("h{index}"), "a"))
        .collect();
    let options = EmbeddedPdfOptions {
        page_size: PageSize::Custom {
            width_pt: 14_400.0,
            height_pt: 14_400.0,
        },
        font_size_pt: 4.0,
        ..EmbeddedPdfOptions::default()
    };
    let started = Instant::now();
    let pdf = write_embedded_pdf(&doc(&[], blocks), &options, &mut Context::pure()).unwrap();
    let elapsed = started.elapsed();
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(elapsed.as_secs_f64() < 5.0, "{elapsed:?}");
    }
    check_structure(&pdf);
    let body = text(&pdf);
    assert_eq!(body.matches(" /Prev ").count(), 9_999);
    assert_eq!(body.matches(" /Next ").count(), 9_999);
    assert!(body.contains("/Count 10000 >>"));
}

#[test]
fn frames_do_not_add_blank_pages() {
    let options = EmbeddedPdfOptions {
        page_size: PageSize::Custom {
            width_pt: 400.0,
            height_pt: 216.0,
        },
        font_size_pt: 30.0,
        page_numbers: false,
        ..EmbeddedPdfOptions::default()
    };
    // Two lines need more room than the page has, so each paragraph checks
    // for space and breaks the page.
    let paragraphs: Vec<Block> = ["One", "Two", "Three"]
        .map(|word| {
            Block::Para(vec![
                Inline::Str(word.into()),
                Inline::LineBreak,
                Inline::Str(word.into()),
            ])
        })
        .into();
    let plain = write_embedded_pdf(
        &doc(&[], paragraphs.clone()),
        &options,
        &mut Context::pure(),
    )
    .unwrap();
    let quoted = write_embedded_pdf(
        &doc(&[], vec![Block::BlockQuote(paragraphs)]),
        &options,
        &mut Context::pure(),
    )
    .unwrap();
    check_structure(&quoted);
    assert_eq!(page_count(&quoted), page_count(&plain));
    for stream in content_streams(&quoted) {
        assert!(stream.contains(" Tj"), "blank page: {stream:?}");
    }
}

#[test]
fn table_rows_stay_above_the_bottom_margin() {
    let cell = |content: Vec<Inline>| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(content)],
    };
    // A header of 47 lines leaves no room for a body line on a page.
    let mut tall = Vec::new();
    for index in 0..47 {
        if index > 0 {
            tall.push(Inline::LineBreak);
        }
        tall.push(Inline::Str(format!("h{index}").into()));
    }
    let table = Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![cell(tall)],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: (0..100)
                .map(|index| Row {
                    attr: Attr::default(),
                    cells: vec![cell(words(&format!("r{index}")))],
                })
                .collect(),
        }],
        foot: TableFoot::default(),
    };
    let options = EmbeddedPdfOptions {
        page_numbers: false,
        ..EmbeddedPdfOptions::default()
    };
    let pdf = write_embedded_pdf(
        &doc(&[], vec![Block::Table(Box::new(table))]),
        &options,
        &mut Context::pure(),
    )
    .unwrap();
    check_structure(&pdf);
    let body = text(&pdf);
    assert_eq!(body.matches("(h0) Tj").count(), 1, "the header draws once");
    for index in 0..100 {
        assert_eq!(body.matches(&format!("(r{index}) Tj")).count(), 1);
    }
    for y in text_positions(&pdf) {
        assert!(y > 72.0, "text at y = {y} is below the bottom margin");
    }
}
