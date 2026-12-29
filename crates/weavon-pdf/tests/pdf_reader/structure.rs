use super::*;

#[test]
fn skipped_streams_name_the_filters_on_the_page_and_in_a_form() {
    let pdf = classic_pdf(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Fm 6 0 R >> >> /Contents [4 0 R 5 0 R] >>".to_vec(),
            stream("/Filter /BrotliDecode", b"x"),
            stream("", b"/Fm Do"),
            stream("/Subtype /Form /Filter /JBIG2Decode", b"y"),
        ],
        "/Root 1 0 R",
    );
    let (_, context) = read(&pdf);
    let warning = context
        .diagnostics()
        .iter()
        .find(|d| d.code == weavon_pdf::STREAM_SKIPPED_DIAGNOSTIC_CODE)
        .expect("a warning for the skipped streams");
    for part in [
        "page 1",
        "2 content stream",
        "/BrotliDecode",
        "/JBIG2Decode",
    ] {
        assert!(warning.message.contains(part), "{}", warning.message);
    }
}

#[test]
fn embedded_pdf_round_trip_keeps_structure() {
    let mut context = Context::pure();
    context.set_source_date_epoch(Some(1_700_000_000));
    context.media.insert(
        "square.png",
        MediaItem {
            mime_type: "image/png".into(),
            contents: tiny_png(),
        },
    );
    let pdf = write_embedded_pdf(
        &rich_document(),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    let (doc, context) = read(&pdf);
    assert!(
        context.diagnostics().is_empty(),
        "{:?}",
        context.diagnostics()
    );

    assert_eq!(
        doc.meta.0.get("title"),
        Some(&MetaValue::MetaInlines(words("Round Trip Report")))
    );
    assert_eq!(
        doc.meta.0.get("author"),
        Some(&MetaValue::MetaList(vec![MetaValue::MetaInlines(words(
            "Ada Lovelace"
        ))]))
    );

    let blocks = &doc.blocks;
    // The title block on the page repeats the metadata, so it goes.
    assert_eq!(
        blocks[0],
        Block::header(1, Attr::default(), words("Introduction")),
        "{blocks:#?}"
    );
    assert!(blocks.contains(&Block::header(2, Attr::default(), words("Details"))));

    let Some(Block::Para(paragraph)) = find_block(
        blocks,
        &|block| matches!(block, Block::Para(inlines) if inline_text(inlines).starts_with("This has")),
    ) else {
        panic!("no styled paragraph in {blocks:#?}");
    };
    assert_eq!(
        inline_text(paragraph),
        "This has emphasised words and strong words with inline_code inside."
    );
    assert!(has_inline(paragraph, &|inline| *inline
        == Inline::Emph(words("emphasised words"))));
    assert!(has_inline(paragraph, &|inline| *inline
        == Inline::Strong(words("strong words"))));
    assert!(has_inline(
        paragraph,
        &|inline| matches!(inline, Inline::Code(b) if (&b.1) == "inline_code")
    ));

    assert!(
        blocks.contains(&Block::BulletList(vec![
            vec![Block::Plain(words("First item"))],
            vec![Block::Plain(words("Second item"))],
        ])),
        "{blocks:#?}"
    );
    let Some(Block::OrderedList(b)) =
        find_block(blocks, &|block| matches!(block, Block::OrderedList(..)))
    else {
        panic!("no ordered list in {blocks:#?}");
    };
    let (attributes, items) = &**b;
    assert_eq!(attributes.start, 1);
    assert_eq!(
        items,
        &vec![
            vec![Block::Plain(words("Step one"))],
            vec![Block::Plain(words("Step two"))],
        ]
    );

    let Some(Block::Table(table)) = find_block(blocks, &|block| matches!(block, Block::Table(_)))
    else {
        panic!("no table in {blocks:#?}");
    };
    let head: Vec<String> = table.head.rows[0].cells.iter().map(cell_text).collect();
    assert_eq!(head, ["Name", "Value"]);
    let body: Vec<Vec<String>> = table.bodies[0]
        .body
        .iter()
        .map(|row| row.cells.iter().map(cell_text).collect())
        .collect();
    assert_eq!(body, [["Alpha", "10"], ["Beta", "20"]]);
    assert_eq!(table.col_specs.len(), 2);

    assert!(blocks.contains(&Block::BlockQuote(vec![Block::Para(words(
        "Quoted wisdom stays here."
    ))])));
    assert!(
        blocks.contains(&Block::code_block(
            Attr::default(),
            "fn main() {\n    println!(\"hi\");\n}".into()
        )),
        "{blocks:#?}"
    );
    let Some(Block::Para(figure)) = find_block(
        blocks,
        &|block| matches!(block, Block::Para(inlines) if inlines.iter().any(|inline| matches!(inline, Inline::Image(..)))),
    ) else {
        panic!("no figure in {blocks:#?}");
    };
    assert!(matches!(&figure[..], [Inline::Image(b)] if b.1 == words("A tiny square")));
    assert_eq!(
        blocks.last(),
        Some(&Block::Para(words("The final paragraph.")))
    );
    // Page numbers are artifacts.
    assert!(!block_text(blocks).lines().any(|line| line.trim() == "1"));
}

// Untagged layout recovery.

#[test]
fn untagged_pdf_recovers_headings_paragraphs_lists_and_tables() {
    let content = b"BT /F1 24 Tf 72 720 Td (Annual Report) Tj ET\n\
        BT /F1 12 Tf 72 690 Td (This is the first paragraph of body text that) Tj ET\n\
        BT /F1 12 Tf 72 676 Td (continues on a second line.) Tj ET\n\
        BT /F1 12 Tf 72 650 Td (A second paragraph starts after a gap.) Tj ET\n\
        BT /F1 12 Tf 72 624 Td (\\225 Apples) Tj ET\n\
        BT /F1 12 Tf 72 610 Td (\\225 Pears) Tj ET\n\
        BT /F2 12 Tf 72 584 Td (Fruit) Tj ET BT /F2 12 Tf 250 584 Td (Price) Tj ET\n\
        BT /F1 12 Tf 72 570 Td (Apple) Tj ET BT /F1 12 Tf 250 570 Td (1.20) Tj ET\n\
        BT /F1 12 Tf 72 556 Td (Pear) Tj ET BT /F1 12 Tf 250 556 Td (0.90) Tj ET\n\
        BT /F1 17 Tf 72 520 Td (Summary) Tj ET\n\
        BT /F1 12 Tf 72 500 Td [(Kerned) -40 ( text)] TJ ET\n\
        BT /F1 12 Tf 72 486 Td (1. First step) Tj 0 -14 Td (2. Second step) Tj ET\n";
    let (doc, context) = read(&page_pdf(content, "", &[]));
    assert!(context.diagnostics().is_empty());
    let blocks = doc.blocks;
    assert_eq!(
        blocks[0],
        Block::header(1, Attr::default(), words("Annual Report"))
    );
    assert_eq!(
        blocks[1],
        Block::Para(words(
            "This is the first paragraph of body text that continues on a second line."
        ))
    );
    assert_eq!(
        blocks[2],
        Block::Para(words("A second paragraph starts after a gap."))
    );
    assert_eq!(
        blocks[3],
        Block::BulletList(vec![
            vec![Block::Plain(words("Apples"))],
            vec![Block::Plain(words("Pears"))],
        ])
    );
    let Block::Table(table) = &blocks[4] else {
        panic!("no table in {blocks:#?}");
    };
    let head: Vec<String> = table.head.rows[0].cells.iter().map(cell_text).collect();
    assert_eq!(head, ["Fruit", "Price"]);
    let body: Vec<Vec<String>> = table.bodies[0]
        .body
        .iter()
        .map(|row| row.cells.iter().map(cell_text).collect())
        .collect();
    assert_eq!(body, [["Apple", "1.20"], ["Pear", "0.90"]]);
    assert_eq!(
        blocks[5],
        Block::header(2, Attr::default(), words("Summary"))
    );
    assert_eq!(blocks[6], Block::Para(words("Kerned text")));
    let Block::OrderedList(bx) = &blocks[7] else {
        panic!("no ordered list in {blocks:#?}");
    };
    let (attributes, items) = &**bx;
    assert_eq!(attributes.start, 1);
    assert_eq!(
        items,
        &vec![
            vec![Block::Plain(words("First step"))],
            vec![Block::Plain(words("Second step"))],
        ]
    );
    assert_eq!(blocks.len(), 8);
}

#[test]
fn reads_xref_streams_object_streams_to_unicode_and_differences() {
    let to_unicode = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
        1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
        3 beginbfchar <0001> <03B1> <0003> <D83DDE00> <0004> <00660069> endbfchar\n\
        1 beginbfrange <0002> <0002> [<00E9>] endbfrange\n\
        1 beginbfrange <0010> <0012> <03B2> endbfrange\n\
        endcmap CMapName currentdict /CMap defineresource pop end end";
    let content = b"BT /F1 12 Tf 72 700 Td <00010002000300040010001100 12> Tj ET\n\
        BT /F2 12 Tf 72 670 Td (AB\\200) Tj ET\n";
    // The objects in the object stream: 1, 2, 3, 4, 5 and 7.
    let packed: [(u32, &str); 6] = [
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        (
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >>",
        ),
        (
            4,
            "<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+NotoSans /Encoding /Identity-H /DescendantFonts [7 0 R] /ToUnicode 8 0 R >>",
        ),
        (
            5,
            "<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [65 /emdash /Euro 128 /quotedblleft] >> >>",
        ),
        (
            7,
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+NotoSans /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /W [1 [500 500 500 500] 16 18 500] /DW 1000 >>",
        ),
    ];
    let mut header = String::new();
    let mut body = String::new();
    for (id, text) in packed {
        header.push_str(&format!("{id} {} ", body.len()));
        body.push_str(text);
        body.push('\n');
    }
    let first = header.len();
    let object_stream = format!("{header}{body}");

    // A wrong index in the cross-reference stream finds the object
    // through the object number index of the object stream.
    for shift in [0u16, 100] {
        let mut out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = std::collections::BTreeMap::new();
        let mut add = |out: &mut Vec<u8>, id: u32, body: Vec<u8>| {
            offsets.insert(id, out.len());
            out.extend(format!("{id} 0 obj\n").bytes());
            out.extend(body);
            out.extend_from_slice(b"\nendobj\n");
        };
        add(&mut out, 6, stream("/Filter /FlateDecode", &zlib(content)));
        add(
            &mut out,
            8,
            stream("/Filter /ASCIIHexDecode", hex(to_unicode).as_bytes()),
        );
        add(
            &mut out,
            9,
            stream(
                &format!("/Type /ObjStm /N 6 /First {first} /Filter /FlateDecode"),
                &zlib(object_stream.as_bytes()),
            ),
        );
        let xref_offset = out.len();
        offsets.insert(10, xref_offset);
        // Rows of /W [1 4 2]: the type, the offset or stream, the index.
        let mut rows = Vec::new();
        let packed_index = |id: u32| [1u32, 2, 3, 4, 5, 7].iter().position(|&p| p == id);
        for id in 0..=10u32 {
            let (kind, second, third): (u8, u32, u16) = if id == 0 {
                (0, 0, 65535)
            } else if let Some(index) = packed_index(id) {
                (2, 9, index as u16 + shift)
            } else {
                (1, offsets[&id] as u32, 0)
            };
            rows.push(kind);
            rows.extend(second.to_be_bytes());
            rows.extend(third.to_be_bytes());
        }
        let xref_data = zlib(&png_up(&rows, 7));
        out.extend(b"10 0 obj\n");
        out.extend(stream(
            "/Type /XRef /Size 11 /W [1 4 2] /Root 1 0 R /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 7 >>",
            &xref_data,
        ));
        out.extend(format!("\nendobj\nstartxref\n{xref_offset}\n%%EOF\n").bytes());

        let (doc, context) = read(&out);
        assert!(context.diagnostics().is_empty());
        assert_eq!(
            doc.blocks,
            vec![
                Block::Para(vec![Inline::Str(
                    "\u{3B1}\u{E9}\u{1F600}fi\u{3B2}\u{3B3}\u{3B4}".into()
                )]),
                Block::Para(vec![Inline::Str("\u{2014}\u{20AC}\u{201C}".into())]),
            ]
        );
    }
}

#[test]
fn scanned_page_without_fallback_warns() {
    let (doc, context) = read(&scanned_pdf());
    assert!(doc.blocks.is_empty());
    let diagnostics = context.diagnostics();
    assert_eq!(diagnostics.len(), 1);
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.code, SCANNED_PAGE_DIAGNOSTIC_CODE);
    assert_eq!(diagnostic.code, "W_PDF_SCANNED_PAGE_NEEDS_OCR");
    assert_eq!(diagnostic.severity, Severity::Warning);
    assert!(diagnostic.message.contains("ScannedPageNeedsOcr"));
    assert!(diagnostic.message.contains("page 1"));
    assert!(diagnostic.help.is_some());
}

#[test]
fn scanned_page_uses_the_fallback_hook() {
    let mut hook = MockOcr { pages: Vec::new() };
    let mut context = Context::pure();
    let doc = read_pdf_with_fallback(
        &scanned_pdf(),
        &ReaderOptions::default(),
        &mut context,
        Some(&mut hook),
    )
    .unwrap();
    assert_eq!(doc.blocks, vec![Block::Para(words("Recognised text"))]);
    assert!(context.diagnostics().is_empty());
    assert_eq!(
        hook.pages,
        vec![PdfPageInfo {
            page_number: 1,
            width_pt: 612.0,
            height_pt: 792.0,
            image_count: 1,
            text_chars: 0,
        }]
    );
}

// Hostile input.

#[test]
fn rejects_input_that_is_not_pdf() {
    assert!(read_error(b"hello world").contains("not a PDF file"));
}

#[test]
fn rejects_an_encryption_dictionary_that_is_not_valid() {
    let pdf = classic_pdf(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
            b"<< /Filter /Standard /V 1 /R 2 /O (x) /U (y) /P -4 >>".to_vec(),
        ],
        "/Root 1 0 R /Encrypt 3 0 R",
    );
    let message = read_error(&pdf);
    assert!(
        message.contains("the encryption dictionary of the file is not valid"),
        "{message}"
    );
}

#[test]
fn rejects_a_cyclic_prev_chain() {
    let mut pdf = classic_pdf(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
        ],
        "/Root 1 0 R /Prev 0000000000",
    );
    // Point /Prev at the table itself. The new value has the same length,
    // so the offsets stay valid.
    let start = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap() + 10;
    let end = start + pdf[start..].iter().position(|&b| b == b'\n').unwrap();
    let offset = String::from_utf8(pdf[start..end].to_vec()).unwrap();
    let at = pdf
        .windows(16)
        .position(|w| w == b"/Prev 0000000000")
        .unwrap();
    pdf[at + 6..at + 16].copy_from_slice(format!("{offset:0>10}").as_bytes());
    assert!(read_error(&pdf).contains("cycle"));
}

#[test]
fn rejects_a_cyclic_page_tree() {
    let pdf = classic_pdf(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Pages /Kids [2 0 R] /Count 1 >>".to_vec(),
        ],
        "/Root 1 0 R",
    );
    assert!(read_error(&pdf).contains("/Pages tree has a cycle"));
}

#[test]
fn ignores_a_cyclic_structure_tree() {
    let content = b"/P <</MCID 0>> BDC BT /F1 12 Tf 72 700 Td (Hello cycle) Tj ET EMC\n";
    // Element 7 has itself as a kid.
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R /StructParents 0 >>".to_vec(),
        stream("", content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /StructTreeRoot /K 7 0 R >>".to_vec(),
        b"<< /Type /StructElem /S /P /K [0 7 0 R] /Pg 3 0 R >>".to_vec(),
    ];
    let (doc, context) = read(&classic_pdf(&objects, "/Root 1 0 R"));
    assert_eq!(doc.blocks, vec![Block::Para(words("Hello cycle"))]);
    assert_eq!(context.diagnostics().len(), 1);
    assert_eq!(
        context.diagnostics()[0].code,
        STRUCTURE_TREE_DIAGNOSTIC_CODE
    );
}

#[test]
fn a_repeated_marked_content_reference_gives_its_text_once() {
    let content = b"/P <</MCID 0>> BDC BT /F1 12 Tf 72 700 Td (Only once) Tj ET EMC\n";
    let kids = "0 ".repeat(200_000);
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream("", content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /StructTreeRoot /K 7 0 R >>".to_vec(),
        format!("<< /Type /StructElem /S /P /Pg 3 0 R /K [{kids}] >>").into_bytes(),
    ];
    let (doc, context) = read(&classic_pdf(&objects, "/Root 1 0 R"));
    assert!(context.diagnostics().is_empty());
    assert_eq!(doc.blocks, vec![Block::Para(words("Only once"))]);
}

#[test]
fn stops_a_cyclic_form_xobject() {
    let content = b"/Fm1 Do\n";
    let form = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> /XObject << /Fm1 7 0 R >> >>",
        b"BT /F1 12 Tf 72 700 Td (Inside form) Tj ET /Fm1 Do",
    );
    let pdf = page_pdf(content, "/XObject << /Fm1 7 0 R >>", &[form]);
    let (doc, _) = read(&pdf);
    assert_eq!(doc.blocks, vec![Block::Para(words("Inside form"))]);
}

#[test]
fn rejects_a_flate_bomb_without_large_memory() {
    let bomb = zlib(&vec![b' '; 40 << 20]);
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_vec(),
        stream("/Filter /FlateDecode", &bomb),
    ];
    let error = read_error(&classic_pdf(&objects, "/Root 1 0 R"));
    assert!(error.contains("decodes to more than"), "{error}");
}

#[test]
fn rejects_deeply_nested_objects() {
    let deep = format!(
        "<< /Type /Catalog /Pages 2 0 R /Deep {}1{} >>",
        "[".repeat(5000),
        "]".repeat(5000)
    );
    let objects = vec![
        deep.into_bytes(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
    ];
    let error = read_error(&classic_pdf(&objects, "/Root 1 0 R"));
    assert!(error.contains("nest deeper"), "{error}");
}

#[test]
fn malformed_and_truncated_input_never_panics() {
    let mut context = Context::pure();
    context.set_source_date_epoch(Some(1_700_000_000));
    let pdf = write_embedded_pdf(
        &rich_document(),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    let options = ReaderOptions::default();
    let step = (pdf.len() / 97).max(1);
    for end in (0..pdf.len()).step_by(step) {
        let _ = read_pdf(&pdf[..end], &options, &mut Context::pure());
    }
    // Flip bytes with a fixed pseudo-random sequence.
    let mut seed = 0x2545_F491u32;
    for _ in 0..150 {
        let mut copy = pdf.clone();
        for _ in 0..8 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let index = seed as usize % copy.len();
            copy[index] = (seed >> 24) as u8;
        }
        let _ = read_pdf(&copy, &options, &mut Context::pure());
    }
    // Damaged structure: the cross-reference offsets point nowhere, but
    // the reader scans the file for objects.
    let content = b"BT /F1 12 Tf 72 700 Td (Recovered text) Tj ET\n";
    let mut damaged = page_pdf(content, "", &[]);
    let start = damaged
        .windows(4)
        .position(|window| window == b"xref")
        .unwrap();
    damaged.truncate(start);
    damaged.extend(b"trailer\n<< /Root 1 0 R >>\nstartxref\n999999\n%%EOF\n");
    let (doc, _) = read(&damaged);
    assert_eq!(doc.blocks, vec![Block::Para(words("Recovered text"))]);
}

#[test]
fn a_differences_name_of_uni_components_gives_their_text() {
    let content = b"BT /F1 12 Tf 72 700 Td (\\200x) Tj ET\n";
    let pdf = classic_pdf(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
            stream("", content),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding << /BaseEncoding /WinAnsiEncoding /Differences [128 /uni0066_uni0069] >> >>".to_vec(),
        ],
        "/Root 1 0 R",
    );
    let (doc, _) = read(&pdf);
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("fix".into())])]
    );
}

#[test]
fn a_predefined_unicode_cmap_without_to_unicode_gives_its_text() {
    let hex_of = |text: &str, unit: fn(char) -> Vec<u8>| {
        hex(&text.chars().flat_map(unit).collect::<Vec<_>>())
    };
    let ucs2 = hex_of("PDF 公开机密文件", |c| {
        (c as u16).to_be_bytes().to_vec()
    });
    let utf16 = hex_of("日本語テスト𠀋", |c| {
        c.encode_utf16(&mut [0; 2])
            .iter()
            .flat_map(|u| u.to_be_bytes())
            .collect()
    });
    let utf32 = hex_of("한국어", |c| u32::from(c).to_be_bytes().to_vec());
    let content = format!(
        "BT /F3 12 Tf 72 700 Td <{ucs2} Tj ET\nBT /F4 12 Tf 72 670 Td <{utf16} Tj ET\n\
         BT /F5 12 Tf 72 640 Td <{utf32} Tj ET\n"
    );
    let font = |encoding: &str| {
        format!("<< /Type /Font /Subtype /Type0 /BaseFont /CJK /Encoding /{encoding} /DescendantFonts [8 0 R] >>")
            .into_bytes()
    };
    let pdf = classic_pdf(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F3 5 0 R /F4 6 0 R /F5 7 0 R >> >> /Contents 4 0 R >>".to_vec(),
            stream("", content.as_bytes()),
            font("UniGB-UCS2-H"),
            font("UniJIS-UTF16-H"),
            font("UniKS-UTF32-H"),
            b"<< /Type /Font /Subtype /CIDFontType0 /BaseFont /CJK /CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 2 >> /DW 1000 >>".to_vec(),
        ],
        "/Root 1 0 R",
    );
    let (doc, _) = read(&pdf);
    let text = block_text(&doc.blocks);
    for line in ["PDF 公开机密文件", "日本語テスト𠀋", "한국어"] {
        assert!(text.contains(line), "{line:?} is not in {text:?}");
    }
    assert!(!text.contains('\u{FFFD}'), "{text:?}");
}

#[test]
fn a_visible_widget_shows_its_appearance_or_its_value_once() {
    let value = |text: &str| {
        let mut bytes = vec![0xFE, 0xFF];
        bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        hex(&bytes)
    };
    let pdf = classic_pdf(
        &[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R 8 0 R] >> >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 10 0 R >> >> /Contents 4 0 R /Annots [5 0 R 6 0 R 7 0 R 8 0 R 11 0 R] >>".to_vec(),
            stream("", b"BT /F1 12 Tf 72 740 Td (Client form) Tj ET"),
            b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (client) /V (Beforeone) /Rect [72 700 272 720] /AP << /N 9 0 R >> >>".to_vec(),
            format!("<< /Type /Annot /Subtype /Widget /FT /Tx /T (city) /V <{} /DA (/Helv 10 Tf 0 g) /Rect [72 660 272 680] >>", value("Kyoto 京都")).into_bytes(),
            b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (secret) /V (HiddenValue) /F 2 /Rect [72 620 272 640] >>".to_vec(),
            b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (draft) /V (NoViewValue) /F 32 /Rect [72 580 272 600] /AP << /N 9 0 R >> >>".to_vec(),
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 200 20] /Resources << /Font << /Helv 10 0 R >> >>",
                b"/Tx BMC BT /Helv 12 Tf 2 5 Td (Beforeone) Tj ET EMC",
            ),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
            b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (orphan) /V (OrphanValue) /Rect [72 540 272 560] >>".to_vec(),
        ],
        "/Root 1 0 R",
    );
    let (doc, _) = read(&pdf);
    let text = block_text(&doc.blocks);
    assert_eq!(text.matches("Beforeone").count(), 1, "{text:?}");
    assert!(
        !text.contains("OrphanValue"),
        "a widget outside the form: {text:?}"
    );
    assert!(text.contains("Kyoto 京都"), "{text:?}");
    assert!(
        !text.contains("HiddenValue") && !text.contains("NoViewValue"),
        "{text:?}"
    );
    let order = ["Client form", "Beforeone", "Kyoto"].map(|part| text.find(part));
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{text:?}");
}

/// Returns a file whose newest section has no page objects, so the reader
/// needs the rows of the older section `older`.
fn updated_pdf(older: &dyn Fn(&[usize]) -> Vec<u8>) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    let mut add = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", offsets.len()).bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    add(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    add(&mut out, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    add(&mut out, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>");
    add(
        &mut out,
        &stream("", b"BT /F1 12 Tf 72 700 Td (Older text) Tj ET"),
    );
    add(
        &mut out,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    );
    let prev = out.len();
    out.extend(older(&offsets));
    let update = out.len();
    out.extend(
        format!(
            "\n6 0 obj\n<< /Dummy 1 >>\nendobj\nxref\n6 1\n{:010} 00000 n \ntrailer\n<< /Size 7 /Root 1 0 R /Prev {prev} >>\nstartxref\n{}\n%%EOF\n",
            update + 1,
            update + 31,
        )
        .bytes(),
    );
    out
}

#[test]
fn an_older_table_that_declares_too_many_rows_still_gives_its_rows() {
    let file = |count: usize| {
        updated_pdf(&|offsets| {
            let mut table = format!("xref\n0 1\n0000000000 65535 f \n1 {count:010}\n");
            for offset in offsets {
                table.push_str(&format!("{offset:010} 00000 n \n"));
            }
            table.push_str("trailer\n<< /Size 6 /Root 1 0 R >>");
            table.into_bytes()
        })
    };
    let file = file(file(0).len() / 6);
    let (doc, _) = read(&file);
    assert_eq!(doc.blocks, vec![Block::Para(words("Older text"))]);
}

#[test]
fn a_table_row_that_is_not_n_or_f_starts_a_scan_of_the_file() {
    let mut whole = updated_pdf(&|offsets| {
        let mut table = "xref\n0 6\n0000000000 65535 f \n".to_owned();
        for offset in offsets {
            table.push_str(&format!("{offset:010} 00000 n \n"));
        }
        table.push_str("trailer\n<< /Size 6 /Root 1 0 R >>");
        table.into_bytes()
    });
    let find = |text: &[u8]| whole.windows(text.len()).position(|part| part == text);
    let (table, row) = (find(b"xref\n0 6").unwrap(), find(b" 00000 n").unwrap());
    whole.truncate(find(b"\n6 0 obj").unwrap());
    whole.extend(format!("\nstartxref\n{table}\n%%EOF\n").bytes());
    for text in [" 00000 n", " 00000nn", " 00000 x", " +     n"] {
        let mut file = whole.clone();
        file[row..row + text.len()].copy_from_slice(text.as_bytes());
        let (doc, _) = read(&file);
        assert_eq!(doc.blocks, vec![Block::Para(words("Older text"))], "{text}");
    }
}

#[test]
fn a_stream_subsection_past_the_last_object_number_takes_no_more_rows() {
    let file = updated_pdf(&|offsets| {
        let mut rows = [0u8; 7].to_vec();
        for offset in offsets {
            rows.push(1);
            rows.extend((*offset as u32).to_be_bytes());
            rows.extend([0, 0]);
        }
        let mut out = b"7 0 obj\n".to_vec();
        out.extend(stream(
            "/Type /XRef /Root 1 0 R /Size 8 /W [1 4 2] /Index [4294967295 4 1 5]",
            &rows,
        ));
        out.extend_from_slice(b"\nendobj");
        out
    });
    let (doc, _) = read(&file);
    assert_eq!(doc.blocks, vec![Block::Para(words("Older text"))]);
}

#[test]
fn a_damaged_previous_section_keeps_the_pages_and_ordered_stream_warnings() {
    let mut pdf = classic_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents [4 0 R 5 0 R 6 0 R] /Resources << /Font << /F1 7 0 R >> >> >>".to_vec(),
        stream("/Filter /BadA", b"x"),
        stream("", b"BT /F1 12 Tf 72 720 Td (Kept) Tj ET"),
        stream("/Filter /BadB", b"y"),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ], "/Root 1 0 R /Prev 1");
    pdf.splice(..0, *b"preamble\n");
    let (doc, context) = read(&pdf);
    assert_eq!(
        doc,
        Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(words("Kept"))]
        }
    );
    let warnings = context.diagnostics();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, weavon_pdf::STREAM_SKIPPED_DIAGNOSTIC_CODE);
    let message = &warnings[0].message;
    assert!(message.contains("page 1: the reader skipped 2 content stream"));
    let (_, rest) = message.split_once("/BadA").expect("first skipped stream");
    assert!(rest.contains("/BadB"), "{message}");
}
