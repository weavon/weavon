use super::*;

#[test]
fn writes_a_tagged_structure_tree_for_pdf_ua() {
    let file = png_rows(2, 6, &[vec![10, 20, 30, 0, 40, 50, 60, 128]], 0);
    let mut context = media_context(&[("logo.png", &file), ("photo.jpg", RGB_JPEG)]);
    let mut document = rich_document();
    document.blocks.push(Block::Para(vec![image(
        "photo.jpg",
        "A photo of a test card",
        &[("width", "2in")],
    )]));
    document.blocks.push(Block::figure(
        Attr::new("fig", vec![], vec![]),
        Caption {
            short: None,
            long: vec![Block::Plain(words("The logo."))],
        },
        vec![Block::Plain(vec![image("logo.png", "Company logo", &[])])],
    ));
    let pdf = render_with(&document, &mut context);
    let body = text(&pdf);
    for needle in [
        "/MarkInfo << /Marked true >>",
        "/Lang (de-DE)",
        "/ViewerPreferences << /DisplayDocTitle true >>",
        "/Type /StructTreeRoot",
        "/ParentTree ",
        "/ParentTreeNextKey ",
        "/StructParents 0 /Tabs /S",
        "/Type /Metadata /Subtype /XML",
        "<pdfuaid:part>1</pdfuaid:part>",
        "<dc:language><rdf:Bag><rdf:li>de-DE</rdf:li></rdf:Bag></dc:language>",
        "<xmp:CreateDate>2023-11-14T22:13:20Z</xmp:CreateDate>",
        "/S /Document",
        "/S /H1",
        "/S /H2",
        "/S /P",
        "/S /L ",
        "/S /LI",
        "/S /Lbl",
        "/S /LBody",
        "/S /Table",
        "/S /TR",
        "/S /TH",
        "/S /TD",
        "/S /BlockQuote",
        "/S /Code",
        "/S /Div",
        "/S /Note",
        "/S /Caption",
        "/S /Link",
        "/Type /OBJR",
        "/O /Table /Scope /Column",
        "/Artifact <</Type /Pagination /Subtype /Footer>> BDC",
        "/Artifact BMC",
    ] {
        assert!(body.contains(needle), "{needle}");
    }
    assert!(body.contains("/S /Figure /P "));
    for alt in ["A photo of a test card", "Company logo"] {
        assert!(body.contains(&format!("/Alt {}", utf16_hex(alt))), "{alt}");
    }
    assert!(body.contains("/O /Layout /Placement /Block /BBox ["));
    assert!(body.contains("/Metadata ") && body.contains("/StructTreeRoot "));
    assert!(!body.contains("/RoleMap"), "standard tags need no role map");

    // Each page has balanced marked content, and the parent tree has one
    // entry for each marked-content identifier of the page.
    let streams = content_streams(&pdf);
    let nums_start = body.find("/Nums [").unwrap();
    let nums = &body[nums_start..body[nums_start..].find(" ] >>").unwrap() + nums_start];
    for (page, stream) in streams.iter().enumerate() {
        let tagged = check_marked_content(stream);
        let entry = nums
            .split(&format!(" {page} ["))
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .unwrap();
        assert_eq!(entry.matches(" 0 R").count(), tagged, "page {page}");
    }
    // Each link annotation has a parent tree key and a description.
    let annots = body.matches("/Subtype /Link").count();
    assert_eq!(body.matches("/StructParent ").count(), annots);
    assert_eq!(body.matches("/Contents <FEFF").count(), annots);
}

#[test]
fn marks_repeated_table_headers_as_artifacts() {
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
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![row("Key", "Value")],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: (0..80)
                .map(|index| row(&format!("r{index}"), "v"))
                .collect(),
        }],
        foot: TableFoot::default(),
    };
    let pdf = render(&doc(&[], vec![Block::Table(Box::new(table))]));
    let body = text(&pdf);
    assert!(page_count(&pdf) >= 2);
    assert_eq!(
        body.matches("/S /TH").count(),
        2,
        "one header row in the tree"
    );
    assert_eq!(body.matches("/S /TR").count(), 81);
    for stream in content_streams(&pdf).iter().skip(1) {
        let key = stream.find("(Key) Tj").expect("the header repeats");
        let open = stream[..key].rfind("BMC").unwrap();
        let tagged = stream[..key].rfind("BDC").unwrap_or(0);
        assert!(open > tagged, "the repeated header is an artifact");
        check_marked_content(stream);
    }
}

/// Writes sample files for external validators when
/// `WEAVON_PDF_SAMPLE_DIR` names a directory.
#[test]
fn writes_sample_files_for_external_validators() {
    let Ok(directory) = std::env::var("WEAVON_PDF_SAMPLE_DIR") else {
        return;
    };
    let file = png_rows(
        3,
        6,
        &[
            vec![255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0],
            vec![9, 9, 9, 255, 90, 90, 90, 255, 200, 200, 200, 64],
        ],
        4,
    );
    let mut context = media_context(&[("rgba.png", &file), ("photo.jpg", RGB_JPEG)]);
    let mut document = rich_document();
    document.blocks.push(Block::Para(vec![image(
        "photo.jpg",
        "A JPEG photo",
        &[("width", "2in")],
    )]));
    document.blocks.push(Block::Para(vec![image(
        "rgba.png",
        "An RGBA PNG",
        &[("width", "1in")],
    )]));
    let pdf = render_with(&document, &mut context);
    std::fs::write(format!("{directory}/sample.pdf"), pdf).unwrap();
    std::fs::write(format!("{directory}/notes.pdf"), render(&two_notes())).unwrap();
}

#[test]
fn extreme_image_sizes_keep_every_number_finite() {
    let file = png_rows(10, 0, &vec![vec![0u8; 10]; 20], 0);
    let mut context = media_context(&[("tall.png", &file)]);
    let sized = |alt: &str, attributes: &[(&str, &str)]| {
        Block::Para(vec![image("tall.png", alt, attributes)])
    };
    let cell_image = |attributes: &[(&str, &str)]| {
        vec![Block::Plain(vec![
            image("tall.png", "cell", attributes),
            image("tall.png", "cell", attributes),
        ])]
    };
    let huge = [("width", "1e308"), ("height", "10")];
    let document = doc(
        &[],
        vec![
            sized("huge width", &[("width", "1e308")]),
            sized("huge height", &[("height", "1e308")]),
            sized("infinite width", &[("width", "inf")]),
            sized("zero height", &[("height", "0")]),
            sized("both huge", &[("width", "1e308"), ("height", "1e308")]),
            table_of(
                vec![cell_image(&huge), cell_image(&huge)],
                vec![vec![cell_image(&huge), vec![Block::Plain(words("text"))]]],
            ),
            para("After the images."),
        ],
    );
    let pdf = render_with(&document, &mut context);
    let body = text(&pdf);
    assert_eq!(non_finite_tokens(&body), Vec::<String>::new());
    assert!(
        body.contains("(After the images.) Tj"),
        "the text after the images"
    );
    // `inf` and `0` are not valid lengths, so these images keep their
    // natural size of 10 x 20 points.
    assert!(body.contains("q 10 0 0 20 "), "natural size");
    assert!(fallback_codes(&context).is_empty());
}

/// Builds a PNG file that has only a header and a cut zlib stream.
fn cut_png(width: u32, height: u32, color_type: u8, tag: u32) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = width.to_be_bytes().to_vec();
    header.extend(height.to_be_bytes());
    header.extend([8, color_type, 0, 0, 0]);
    out.extend(png_chunk(b"IHDR", &header));
    // A different ancillary chunk for each file gives different bytes.
    out.extend(png_chunk(b"tEXt", &tag.to_be_bytes()));
    out.extend(png_chunk(b"IDAT", &[0x78, 0x9C]));
    out.extend(png_chunk(b"IEND", b""));
    out
}

#[test]
fn many_broken_pngs_fall_back_quickly_within_the_decode_budget() {
    let first = cut_png(4096, 4096, 0, 0);
    assert!(first.len() < 80, "the file has {} bytes", first.len());
    let broken: Vec<Vec<u8>> = (0..300).map(|tag| cut_png(4096, 4096, 0, tag)).collect();
    let names: Vec<String> = (0..300).map(|index| format!("cut{index}.png")).collect();
    let files: Vec<(&str, &[u8])> = names
        .iter()
        .map(String::as_str)
        .zip(broken.iter().map(Vec::as_slice))
        .collect();
    let mut context = media_context(&files);
    let images: Vec<Inline> = names
        .iter()
        .map(|name| image(name, &format!("alt {name}"), &[]))
        .collect();
    let started = Instant::now();
    let pdf = render_with(&doc(&[], vec![Block::Para(images)]), &mut context);
    let elapsed = started.elapsed();
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(elapsed.as_secs() < 10, "{elapsed:?}");
    }
    assert!(image_objects(&pdf).is_empty());
    assert!(text(&pdf).contains("cut299.png]) Tj"), "the last alt text");
    let messages: Vec<String> = context
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    assert_eq!(messages.len(), 300);
    assert!(messages[0].contains("data is corrupt"), "{}", messages[0]);
    // Each file asks for 32 MiB of decoded bytes, so after a few files the
    // decode budget of the document is used and the rest stop at once.
    assert!(
        messages[299].contains("tried to decode more than"),
        "{}",
        messages[299]
    );
}

#[test]
fn stops_trying_image_sources_after_the_attempt_limit() {
    let names: Vec<String> = (0..1100).map(|index| format!("bad{index}.png")).collect();
    let files: Vec<(&str, &[u8])> = names
        .iter()
        .map(|name| (name.as_str(), &b"not an image"[..]))
        .collect();
    let mut context = media_context(&files);
    let images: Vec<Inline> = names.iter().map(|name| image(name, "x", &[])).collect();
    render_with(&doc(&[], vec![Block::Para(images)]), &mut context);
    let messages: Vec<String> = context
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    assert_eq!(messages.len(), 1025, "1024 sources and one summary");
    assert!(messages[1024].contains("more than 1024 image sources"));
}

#[test]
fn png_limits_apply_before_the_image_data_is_copied() {
    // The header asks for 16000 x 16000 16-bit RGBA pixels: 1.9 GiB, more
    // than the decode work limit of 1 GiB.
    let mut huge = b"\x89PNG\r\n\x1a\n".to_vec();
    huge.extend(png_chunk(
        b"IHDR",
        &[0, 0, 0x3E, 0x80, 0, 0, 0x3E, 0x80, 16, 6, 0, 0, 0],
    ));
    huge.extend(png_chunk(b"IDAT", &vec![0u8; 1 << 20]));
    huge.extend(png_chunk(b"IEND", b""));
    // A 4 x 4 RGB image needs 52 bytes, so 64 KiB of image data is too long.
    let mut long = b"\x89PNG\r\n\x1a\n".to_vec();
    long.extend(png_chunk(b"IHDR", &[0, 0, 0, 4, 0, 0, 0, 4, 8, 2, 0, 0, 0]));
    long.extend(png_chunk(b"IDAT", &vec![0u8; 64 << 10]));
    long.extend(png_chunk(b"IEND", b""));
    // The transparency chunk must come before the image data.
    let rows = vec![vec![0u8; 12]; 4];
    let good = png_rows(4, 2, &rows, 0);
    let mut late = good[..good.len() - 12].to_vec();
    late.extend(png_chunk(b"tRNS", &[0, 0, 0, 0, 0, 0]));
    late.extend(png_chunk(b"IEND", b""));
    let mut no_header = b"\x89PNG\r\n\x1a\n".to_vec();
    no_header.extend(png_chunk(b"IDAT", &zlib(&[0u8; 13])));
    no_header.extend(png_chunk(b"IEND", b""));
    let cases: [(&str, &[u8], &str); 4] = [
        ("huge.png", &huge, "tried to decode more than 1024 MiB"),
        ("long.png", &long, "longer than the header allows"),
        ("late.png", &late, "after the image data"),
        (
            "noheader.png",
            &no_header,
            "does not start with a header chunk",
        ),
    ];
    let files: Vec<(&str, &[u8])> = cases
        .iter()
        .map(|(name, bytes, _)| (*name, *bytes))
        .collect();
    let mut context = media_context(&files);
    let blocks = cases
        .iter()
        .map(|(name, _, _)| Block::Para(vec![image(name, "alt", &[])]))
        .collect();
    let pdf = render_with(&doc(&[], blocks), &mut context);
    assert!(image_objects(&pdf).is_empty());
    let messages: Vec<String> = context
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    for (name, _, needle) in cases {
        assert!(
            messages
                .iter()
                .any(|message| message.contains(name) && message.contains(needle)),
            "{name}: {messages:?}"
        );
    }
}

#[test]
fn unresolved_internal_links_make_no_link_element() {
    let document = doc(
        &[],
        vec![
            header(1, "here", "Here"),
            Block::Para(vec![link("#does-not-exist", "broken")]),
            Block::Para(vec![link("#here", "working")]),
        ],
    );
    let pdf = render(&document);
    let body = text(&pdf);
    assert_eq!(body.matches("/S /Link").count(), 1, "only the working link");
    assert_eq!(body.matches("/Type /OBJR").count(), 1);
    assert_eq!(body.matches("/Subtype /Link").count(), 1);
    assert!(body.contains("/S /Span"), "the broken link is a span");
}

#[test]
fn repeated_table_headers_make_no_extra_figure_elements() {
    let file = png_rows(2, 0, &[vec![0u8, 255]], 0);
    let mut context = media_context(&[("logo.png", &file)]);
    let head = vec![
        vec![Block::Plain(vec![image("logo.png", "Logo", &[])])],
        vec![Block::Plain(words("Value"))],
    ];
    let body_rows = (0..120)
        .map(|index| {
            vec![
                vec![Block::Plain(words(&format!("r{index}")))],
                vec![Block::Plain(words("v"))],
            ]
        })
        .collect();
    let pdf = render_with(&doc(&[], vec![table_of(head, body_rows)]), &mut context);
    assert!(page_count(&pdf) >= 3);
    let body = text(&pdf);
    assert_eq!(
        body.matches("/S /Figure").count(),
        1,
        "one figure in the tree"
    );
}

#[test]
fn draws_each_list_marker_and_note_number_before_its_text() {
    let list = |items: &[&str]| -> Vec<Vec<Block>> {
        items
            .iter()
            .map(|item| vec![Block::Plain(words(item))])
            .collect()
    };
    let document = doc(
        &[],
        vec![
            Block::BulletList(list(&["first item", "second item"])),
            Block::ordered_list(
                ListAttributes {
                    start: 1,
                    style: ListNumberStyle::Decimal,
                    delim: ListNumberDelim::Period,
                },
                list(&["one", "two"]),
            ),
            Block::Para(vec![
                Inline::Str("Body".into()),
                Inline::Note(vec![Block::Para(words("note text"))]),
            ]),
        ],
    );
    let mut native = Context::pure().with_compat(CompatMode::Native);
    let footnotes =
        write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut native).unwrap();
    for pdf in [render(&document), footnotes] {
        let page = &content_streams(&pdf)[0];
        let mut from = 0;
        for (marker, item) in [
            ("•", "first"),
            ("•", "second"),
            ("1.", "one"),
            ("2.", "two"),
            ("1.", "note"),
        ] {
            let at = |needle: &str| {
                page[from..]
                    .find(&format!("({needle}"))
                    .map(|offset| from + offset)
                    .unwrap_or_else(|| panic!("{needle} after byte {from}"))
            };
            let (marker_at, item_at) = (at(marker), at(item));
            assert!(marker_at < item_at, "{marker} is drawn after {item}");
            from = item_at;
        }
    }
}

fn two_notes() -> Pandoc {
    let note = |text: &str| Inline::Note(vec![Block::Para(words(text))]);
    doc(
        &[
            ("title", meta_text("Two notes")),
            ("pdf-standard", meta_text("pdfua-1")),
        ],
        vec![
            Block::Para(vec![Inline::Str("One".into()), note("first note")]),
            Block::Para(vec![Inline::Str("Two".into()), note("second note")]),
        ],
    )
}

#[test]
fn gives_each_note_a_unique_id_in_the_id_tree() {
    let mut native = Context::pure().with_compat(CompatMode::Native);
    let footnotes =
        write_embedded_pdf(&two_notes(), &EmbeddedPdfOptions::default(), &mut native).unwrap();
    for pdf in [render(&two_notes()), footnotes] {
        note_ids_are_unique(&pdf);
    }
}

fn note_ids_are_unique(pdf: &[u8]) {
    let body = text(pdf);
    let notes: Vec<&str> = body
        .split(" 0 obj\n")
        .filter(|object| object.contains("/S /Note "))
        .collect();
    assert_eq!(notes.len(), 2, "{body}");
    for (n, object) in notes.iter().enumerate() {
        assert!(
            object.contains(&format!("/ID (note-{}) ", n + 1)),
            "{object}"
        );
    }
    let id_tree = body
        .split("/IDTree << /Names [")
        .nth(1)
        .and_then(|rest| rest.split("] >>").next())
        .expect("an ID tree");
    let names: Vec<&str> = id_tree.split(" 0 R").map(str::trim).collect();
    assert_eq!(names.len(), 3, "{id_tree}");
    assert!(names[0].starts_with("(note-1) ") && names[1].starts_with("(note-2) "));
    for name in &names[..2] {
        let id = name.rsplit(' ').next().unwrap();
        let object = object_body(&body, id).unwrap();
        assert!(object.contains("/S /Note "), "{object}");
    }
    let report = weavon_pdf::check_pdf_compliance(pdf, weavon_pdf::ComplianceStandard::PdfUa1);
    assert!(report.passed, "{}", report.format_human());
}

#[test]
fn a_document_without_notes_has_no_note_ids() {
    let body = text(&render(&doc(&[], vec![para("No notes here.")])));
    assert!(body.contains("/Type /StructTreeRoot"));
    assert!(
        !body.contains("/IDTree") && !body.contains(" /ID ("),
        "{body}"
    );
}
