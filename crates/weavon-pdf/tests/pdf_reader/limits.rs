use super::*;

#[test]
fn c1_inherited_resources_are_shared_across_many_kids() {
    // One /Pages node with a 20 KB inline /Resources and 50,000 kids that
    // are missing objects. Each kid used to copy the /Resources.
    let names = "/PDF ".repeat(4000);
    let kids = (0..50_000)
        .map(|id| format!("{} 0 R", 1000 + id))
        .collect::<Vec<_>>()
        .join(" ");
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Resources << /ProcSet [{names}] >> /Kids [{kids}] /Count 50000 >>"
        )
        .into_bytes(),
    ];
    let (result, elapsed) = timed_read(&classic_pdf(&objects, "/Root 1 0 R"), &mut Context::pure());
    assert!(result.unwrap().blocks.is_empty());
    assert_within(elapsed, Duration::from_secs(2));

    // A node with more kids than the node limit stops before its kids go
    // on the stack.
    let kids = "9 0 R ".repeat(100_001);
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count 1 >>").into_bytes(),
    ];
    let error = read_error(&classic_pdf(&objects, "/Root 1 0 R"));
    assert!(error.contains("more than 100000 nodes"), "{error}");
}

#[test]
fn c2_form_replay_stops_at_the_document_text_budget() {
    // One page runs form X 20,000 times. The form shows a 10 KB string.
    let text = "w".repeat(10_000);
    let form = format!("BT /F1 12 Tf 72 700 Td ({text}) Tj ET");
    let content = b"/X Do\n".repeat(20_000);
    let mut context = Context::pure();
    let (result, elapsed) = timed_read(&pages_pdf(&[content], form.as_bytes()), &mut context);
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(3));
    assert!(has_code(&context, PAGE_TRUNCATED_DIAGNOSTIC_CODE));
    let kept = block_text(&doc.blocks).len();
    assert!(kept > 0 && kept < 4 << 20, "{kept}");

    // Many pages that each run the form: the budget is for the document,
    // so the reader stops and skips the pages after the limit.
    let pages = vec![b"/X Do\n".repeat(100); 300];
    let mut context = Context::pure();
    let (result, elapsed) = timed_read(&pages_pdf(&pages, form.as_bytes()), &mut context);
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(3));
    assert!(block_text(&doc.blocks).len() < 4 << 20);
    let skipped = context
        .diagnostics()
        .iter()
        .find(|diagnostic| diagnostic.code == PAGE_TRUNCATED_DIAGNOSTIC_CODE)
        .unwrap();
    assert!(skipped.message.contains("skips the"), "{}", skipped.message);
}

#[test]
fn c2_form_runs_have_a_document_limit() {
    // Each form run shows no text, so only the form run count stops it.
    let pages = vec![b"/X Do\n".repeat(10_000); 10];
    let mut context = Context::pure();
    let (result, elapsed) = timed_read(&pages_pdf(&pages, b"q Q"), &mut context);
    result.unwrap();
    assert_within(elapsed, Duration::from_secs(3));
    assert!(has_code(&context, PAGE_TRUNCATED_DIAGNOSTIC_CODE));
}

#[test]
fn h1_a_shared_alt_string_counts_for_each_reference() {
    // 20,000 /Figure elements refer to one 20 KB /Alt string.
    let alt = format!("({})", "a".repeat(20_000));
    let kids = (0..20_000)
        .map(|_| "<< /S /Figure /Alt 6 0 R >>")
        .collect::<Vec<_>>()
        .join(" ");
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_vec(),
        stream("", b""),
        format!("<< /Type /StructTreeRoot /K << /S /Document /K [{kids}] >> >>").into_bytes(),
        alt.into_bytes(),
    ];
    let mut context = Context::pure();
    let (result, elapsed) = timed_read(&classic_pdf(&objects, "/Root 1 0 R"), &mut context);
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(2));
    assert!(has_code(&context, PAGE_TRUNCATED_DIAGNOSTIC_CODE));
    let kept = block_text(&doc.blocks).len();
    assert!(kept > 20_000 && kept < 4 << 20, "{kept}");
}

#[test]
fn h2_h3_repeated_cmap_and_width_ranges_stop_fast() {
    let mut cmap =
        b"begincmap 1 begincodespacerange <0000> <FFFF> endcodespacerange 200 beginbfrange "
            .to_vec();
    for _ in 0..200 {
        cmap.extend_from_slice(b"<0000> <FFFE> <0041> ");
    }
    cmap.extend_from_slice(b"endbfrange endcmap");
    let widths = "0 65534 500 ".repeat(200);
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream("", b"BT /F1 12 Tf 72 700 Td <0000> Tj ET"),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /X /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>".to_vec(),
        format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /X /W [{widths}] >>").into_bytes(),
        stream("", &cmap),
    ];
    let (result, elapsed) = timed_read(&classic_pdf(&objects, "/Root 1 0 R"), &mut Context::pure());
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(1));
    assert_eq!(block_text(&doc.blocks).trim(), "A");
}

#[test]
fn h4_a_refused_table_is_scanned_once() {
    // 20,000 aligned two-column lines, and a cell budget of 1,000 cells.
    // Each line used to start a new scan to the end of the page.
    let mut content = b"BT /F1 1 Tf 1 TL 72 30000 Td ".to_vec();
    for _ in 0..20_000 {
        content.extend_from_slice(b"[(a)-22800(b)]TJ T* ");
    }
    content.extend_from_slice(b"ET");
    let mut context = Context::pure();
    context.limits.max_table_cells = 1000;
    let (result, elapsed) = timed_read(&page_pdf(&content, "", &[]), &mut context);
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(3));
    assert!(!doc.blocks.is_empty());
    assert!(
        !doc.blocks
            .iter()
            .any(|block| matches!(block, Block::Table(_)))
    );
}

#[test]
fn h7_recovery_scans_each_byte_once() {
    // `trailer(` without `)`: each trailer used to parse a string to the
    // end of the file.
    let mut pdf = b"%PDF-1.4\n".to_vec();
    while pdf.len() < 100_000 {
        pdf.extend_from_slice(b"trailer(");
    }
    let (result, elapsed) = timed_read(&pdf, &mut Context::pure());
    assert!(result.is_err());
    assert_within(elapsed, Duration::from_millis(100));

    // A trailer dictionary with a string that does not end.
    let mut pdf = b"%PDF-1.4\n".to_vec();
    while pdf.len() < 100_000 {
        pdf.extend_from_slice(b"trailer<</A(");
    }
    let (result, elapsed) = timed_read(&pdf, &mut Context::pure());
    assert!(result.is_err());
    assert_within(elapsed, Duration::from_millis(100));

    // Objects with strings that do not end: each object parse used to
    // read to the end of the file.
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut id = 1;
    while pdf.len() < 100_000 {
        pdf.extend(format!("{id} 0 obj(").bytes());
        id += 1;
    }
    let (result, elapsed) = timed_read(&pdf, &mut Context::pure());
    assert!(result.is_err());
    assert_within(elapsed, Duration::from_millis(500));
}

#[test]
fn h7_comment_after_trailer_scans_each_byte_once() {
    // `trailer%` without a line end: each comment used to run to the end
    // of the file, and the next scan started before it.
    let mut pdf = b"%PDF-1.4\n".to_vec();
    while pdf.len() < 100_000 {
        pdf.extend_from_slice(b"trailer%");
    }
    let (result, elapsed) = timed_read(&pdf, &mut Context::pure());
    assert!(result.is_err());
    assert_within(elapsed, Duration::from_millis(100));
}

#[test]
fn c1_h1_long_names_are_shared() {
    // A 50 KB name as the inherited /Resources and /MediaBox of 20,000
    // kids that are missing objects. Each kid used to copy the name.
    let name = format!("/{}", "N".repeat(50_000));
    let kids = (0..20_000)
        .map(|id| format!("{} 0 R", 1000 + id))
        .collect::<Vec<_>>()
        .join(" ");
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Resources {name} /MediaBox {name} /Kids [{kids}] /Count 20000 >>"
        )
        .into_bytes(),
    ];
    let (result, elapsed) = timed_read(&classic_pdf(&objects, "/Root 1 0 R"), &mut Context::pure());
    assert!(result.unwrap().blocks.is_empty());
    assert_within(elapsed, Duration::from_secs(1));

    // A /RoleMap that maps /X to a 50 KB name, and 20,000 /X elements.
    // Each element used to copy the name as its type.
    let kids = "<< /S /X >> ".repeat(20_000);
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_vec(),
        stream("", b""),
        format!(
            "<< /Type /StructTreeRoot /RoleMap << /X {name} >> /K << /S /Document /K [{kids}] >> >>"
        )
        .into_bytes(),
    ];
    let (result, elapsed) = timed_read(&classic_pdf(&objects, "/Root 1 0 R"), &mut Context::pure());
    assert!(result.unwrap().blocks.is_empty());
    assert_within(elapsed, Duration::from_secs(1));
}

#[test]
fn a_cut_cmap_gives_one_warning_for_the_document() {
    let cut_warnings = |context: &Context| {
        context
            .diagnostics()
            .iter()
            .filter(|diagnostic| {
                diagnostic.code == PAGE_TRUNCATED_DIAGNOSTIC_CODE
                    && diagnostic.message.contains("CMap")
            })
            .count()
    };
    let content = b"BT /F1 12 Tf 72 700 Td <01> Tj ET";
    let normal = filler_cmap("0100", "01FF", "0041");
    let (doc, context) = read(&cmap_fonts_pdf(content, &[normal]));
    assert_eq!(block_text(&doc.blocks).trim(), "Z");
    assert_eq!(cut_warnings(&context), 0);

    // Each CMap has 1.5 MiB of text and keeps 1 MiB, so each one is cut.
    let cut = filler_cmap("0000", "BFFF", &"0041".repeat(32));
    let mut content = b"BT 12 TL 72 700 Td ".to_vec();
    for font in 1..=10 {
        content.extend(format!("/F{font} 12 Tf <01> Tj T* ").bytes());
    }
    content.extend_from_slice(b"ET");
    let pdf = cmap_fonts_pdf(&content, &vec![cut; 10]);
    let (_, context) = read(&pdf);
    assert_eq!(cut_warnings(&context), 1);

    let context = Context::pure();
    for blocks in [false, true] {
        let mut pages = weavon_pdf::extract_pdf_pages(&pdf, &context).unwrap();
        if blocks {
            for page in pages.page_blocks() {
                page.unwrap();
            }
        } else {
            for page in pages.by_ref() {
                page.unwrap();
            }
        }
        let warnings = pages
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.message.contains("CMap"))
            .collect::<Vec<_>>();
        assert_eq!(warnings.len(), 1, "blocks {blocks}: {warnings:?}");
        assert_eq!(warnings[0].code, PAGE_TRUNCATED_DIAGNOSTIC_CODE);
    }
}

#[test]
fn h2_cmap_destinations_and_text_have_limits() {
    // One `bfrange` of 65,535 codes with a 4 KB destination. Each code
    // used to keep the whole destination.
    let cmap = filler_cmap("0000", "FFFE", &"0041".repeat(1024));
    let content = b"BT /F1 12 Tf 72 700 Td <01> Tj ET";
    let (result, elapsed) = timed_read(&cmap_fonts_pdf(content, &[cmap]), &mut Context::pure());
    result.unwrap();
    assert_within(elapsed, Duration::from_secs(1));

    // A range of 49,152 codes with 32 bytes of text each is 1.5 MiB. The
    // CMap keeps 1 MiB, so the parse stops and `<01>` gets no text.
    let cmap = filler_cmap("0000", "BFFF", &"0041".repeat(32));
    let content = b"BT /F1 12 Tf 72 700 Td <01> Tj ET";
    let (doc, _) = read(&cmap_fonts_pdf(content, &[cmap]));
    assert!(!block_text(&doc.blocks).contains('Z'));

    // Each CMap keeps 512 KiB and maps `<01>` to `Z`. All CMaps of the
    // document keep at most 4 MiB, so only the first 7 fonts map `<01>`.
    let cmap = filler_cmap("0100", "40FF", &"0041".repeat(32));
    let mut content = b"BT 12 TL 72 700 Td ".to_vec();
    for font in 1..=10 {
        content.extend(format!("/F{font} 12 Tf <01> Tj T* ").bytes());
    }
    content.extend_from_slice(b"ET");
    let (result, elapsed) = timed_read(
        &cmap_fonts_pdf(&content, &vec![cmap; 10]),
        &mut Context::pure(),
    );
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(1));
    let text = block_text(&doc.blocks);
    assert_eq!(text.matches('Z').count(), 7, "{text}");

    // The reader cuts a destination to 64 bytes: 32 UTF-16 code units.
    let cmap = format!(
        "begincmap 1 begincodespacerange <00> <FF> endcodespacerange \
         1 beginbfchar <01> <{}> endbfchar endcmap",
        "0042".repeat(100)
    )
    .into_bytes();
    let content = b"BT /F1 12 Tf 72 700 Td <01> Tj ET";
    let (doc, _) = read(&cmap_fonts_pdf(content, &[cmap]));
    assert_eq!(block_text(&doc.blocks).trim(), "B".repeat(32));
}

#[test]
fn c2_show_stops_at_the_text_budget() {
    // Code `<01>` maps to a long destination, and one `Tj` shows it
    // 100,000 times. The string used to grow to its full size before
    // the budget check, and then the reader dropped all of it.
    let cmap = format!(
        "begincmap 1 begincodespacerange <00> <FF> endcodespacerange \
         1 beginbfchar <01> <{}> endbfchar endcmap",
        "0041".repeat(64)
    )
    .into_bytes();
    let glyphs = [1u8; 100_000];
    let mut content = b"BT /F1 12 Tf 72 700 Td (".to_vec();
    content.extend_from_slice(&glyphs);
    content.extend_from_slice(b") Tj ET");
    let mut context = Context::pure();
    let (result, elapsed) = timed_read(
        &cmap_fonts_pdf(&content, std::slice::from_ref(&cmap)),
        &mut context,
    );
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(3));
    assert!(has_code(&context, PAGE_TRUNCATED_DIAGNOSTIC_CODE));
    let kept = block_text(&doc.blocks).len();
    assert!(kept > 512 << 10 && kept < 4 << 20, "{kept}");

    // A `TJ` array of 50 such strings. The 5 MB content stream permits
    // about 11 MB of text: 3 strings of 3.2 MB and a part of the fourth
    // string. The array stops at that string.
    let mut content = b"BT /F1 12 Tf 72 700 Td [".to_vec();
    for _ in 0..50 {
        content.push(b'(');
        content.extend_from_slice(&glyphs);
        content.extend_from_slice(b") -10 ");
    }
    content.extend_from_slice(b"] TJ ET");
    let mut context = Context::pure();
    let (result, elapsed) = timed_read(&cmap_fonts_pdf(&content, &[cmap]), &mut context);
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(3));
    assert!(has_code(&context, PAGE_TRUNCATED_DIAGNOSTIC_CODE));
    let kept = block_text(&doc.blocks).len();
    assert!(kept > 10 << 20 && kept < 12 << 20, "{kept}");
}

#[test]
fn h7_every_content_token_counts() {
    // Operands without operators: the operand tokens count too.
    let content = b"1 ".repeat(1_100_000);
    let mut context = Context::pure();
    let (result, elapsed) = timed_read(&page_pdf(&content, "", &[]), &mut context);
    result.unwrap();
    assert_within(elapsed, Duration::from_secs(5));
    assert!(has_code(&context, PAGE_TRUNCATED_DIAGNOSTIC_CODE));

    // The tokens inside one large array count, so the array stops at the
    // limit.
    let mut content = b"BT /F1 12 Tf 72 700 Td (Before) Tj ET [".to_vec();
    content.extend(b"1 ".repeat(1_100_000));
    content.extend(b"] TJ");
    let mut context = Context::pure();
    let (result, elapsed) = timed_read(&page_pdf(&content, "", &[]), &mut context);
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(5));
    assert!(has_code(&context, PAGE_TRUNCATED_DIAGNOSTIC_CODE));
    assert_eq!(doc.blocks, vec![Block::Para(words("Before"))]);
}

#[test]
fn h7_failed_filter_output_takes_from_the_decode_budget() {
    // Each stream inflates 4 MB and then fails at its predictor. The
    // failed output counts, so the 17th stream passes the 64 MiB budget.
    let bomb = zlib(&vec![0u8; 4 << 20]);
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
    ];
    let refs: Vec<String> = (0..20).map(|index| format!("{} 0 R", 4 + index)).collect();
    objects.push(
        format!(
            "<< /Type /Page /Parent 2 0 R /Contents [{}] >>",
            refs.join(" ")
        )
        .into_bytes(),
    );
    for _ in 0..20 {
        objects.push(stream(
            "/Filter /FlateDecode /DecodeParms << /Predictor 99 >>",
            &bomb,
        ));
    }
    let error = read_error(&classic_pdf(&objects, "/Root 1 0 R"));
    assert!(error.contains("decodes to more than"), "{error}");
}

#[test]
fn h7_failed_lookups_are_cached() {
    // 3,000 streams have /Length 9000 0 R. Object 9000 is a stream with
    // no endstream before 1 MB of other bytes. Each stream used to parse
    // object 9000 again and search the 1 MB.
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
    ];
    let count = 3000;
    let refs: Vec<String> = (0..count)
        .map(|index| format!("{} 0 R", 5 + index))
        .collect();
    objects.push(
        format!(
            "<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents [{}] >>",
            refs.join(" ")
        )
        .into_bytes(),
    );
    objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    for index in 0..count {
        let data = if index == 0 {
            "BT /F1 12 Tf 72 700 Td (Cached) Tj ET"
        } else {
            ""
        };
        objects.push(format!("<< /Length 9000 0 R >>\nstream\n{data}\nendstream").into_bytes());
    }
    let mut pdf = classic_pdf(&objects, "/Root 1 0 R");
    let at = pdf.windows(4).position(|window| window == b"xref").unwrap();
    let mut tail = pdf.split_off(at);
    pdf.extend(b"9000 0 obj\n<< >>\nstream\n");
    pdf.extend(vec![b'x'; 1 << 20]);
    pdf.push(b'\n');
    // The cross-reference table moves after the new bytes, so the reader
    // uses the scan of the file.
    tail.splice(0..0, b"\n".iter().copied());
    pdf.extend(tail);
    let (result, elapsed) = timed_read(&pdf, &mut Context::pure());
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(3));
    assert_eq!(doc.blocks, vec![Block::Para(words("Cached"))]);
}

#[test]
fn m1_title_block_removal_is_linear() {
    let count = 40_000;
    let mut content = b"BT /F1 10 Tf 72 2000000 Td (T) Tj 0 -30 Td ".to_vec();
    for _ in 0..count {
        content.extend_from_slice(b"(a) Tj 0 -30 Td ");
    }
    content.extend_from_slice(b"ET");
    let info = format!("<< /Title (T) /Author ({}) >>", "a;".repeat(count));
    let mut pdf = page_pdf(&content, "", &[info.into_bytes()]);
    let at = pdf
        .windows(11)
        .position(|window| window == b"/Root 1 0 R")
        .unwrap();
    pdf.splice(at..at, b"/Info 7 0 R ".iter().copied());
    let (result, elapsed) = timed_read(&pdf, &mut Context::pure());
    let doc = result.unwrap();
    assert_within(elapsed, Duration::from_secs(3));
    assert!(doc.blocks.is_empty(), "{:?}", doc.blocks.first());
}

#[test]
fn m2_tagged_table_spans_take_from_the_cell_budget() {
    let content = b"/TD <</MCID 0>> BDC BT /F1 12 Tf 72 700 Td (One) Tj ET EMC\n\
        /TD <</MCID 1>> BDC BT /F1 12 Tf 300 700 Td (Two) Tj ET EMC\n";
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream("", content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /StructTreeRoot /K << /S /Table /K << /S /TR /K [<< /S /TD /Pg 3 0 R /K 0 /A << /ColSpan 1000 >> >> << /S /TD /Pg 3 0 R /K 1 /A << /ColSpan 1000 >> >>] >> >> >>".to_vec(),
    ];
    let pdf = classic_pdf(&objects, "/Root 1 0 R");
    let mut context = Context::pure();
    context.limits.max_table_cells = 100;
    let doc = read_pdf(&pdf, &ReaderOptions::default(), &mut context).unwrap();
    let columns: usize = doc
        .blocks
        .iter()
        .map(|block| match block {
            Block::Table(table) => table.col_specs.len(),
            _ => 0,
        })
        .sum();
    assert!(columns <= 100, "{columns}");
    // With a budget for the spans, the row stays.
    let mut context = Context::pure();
    context.limits.max_table_cells = 2000;
    let doc = read_pdf(&pdf, &ReaderOptions::default(), &mut context).unwrap();
    let Some(Block::Table(table)) = doc.blocks.first() else {
        panic!("{:?}", doc.blocks);
    };
    assert_eq!(table.col_specs.len(), 2000);
}

#[test]
fn a_compliance_check_that_meets_a_limit_is_not_complete() {
    let limits = |catalog: &str, page: &str, more: Vec<Vec<u8>>| {
        let mut objects = vec![
            format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>").into_bytes(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R {page} >>").into_bytes(),
        ];
        objects.extend(more);
        let pdf = classic_pdf(&objects, "/Root 1 0 R");
        [ComplianceStandard::PdfA2u, ComplianceStandard::PdfUa1].map(|standard| {
            let report = check_pdf_compliance(&pdf, standard);
            let check = report.checks.iter().find(|check| check.id == "pdf.limits");
            if let Some(check) = check {
                assert!(!report.passed && !check.passed);
                assert!(check.message.contains("not complete"), "{}", check.message);
            }
            check.is_some()
        })
    };

    let small = b"<< /S /GoTo >>".to_vec();
    assert_eq!(limits("/OpenAction 4 0 R", "", vec![small]), [false, false]);
    let large = format!("[ {} ]", "() ".repeat(2 << 20)).into_bytes();
    let catalog = "/OpenAction 4 0 R /StructTreeRoot << /K 4 0 R >>";
    assert_eq!(limits(catalog, "", vec![large]), [true, true]);
    let many = format!("[ {} ]", "null ".repeat(200_000)).into_bytes();
    assert_eq!(limits(catalog, "", vec![many.clone()]), [true, true]);
    let catalog = "/StructTreeRoot << /K 4 0 R >>";
    assert_eq!(limits(catalog, "", vec![many]), [false, true]);

    let forms = (0..10_001).map(|_| stream("/Subtype /Form /Resources << >>", b""));
    let names = (0..10_001).fold(String::new(), |names, form| {
        format!("{names}/X{form} {} 0 R ", 4 + form)
    });
    let page = format!("/Resources << /XObject << {names} >> >>");
    assert_eq!(limits("", &page, forms.collect()), [true, true]);

    let mut icc = vec![0; 128];
    icc[3] = 128;
    icc[16..20].copy_from_slice(b"RGB ");
    icc[36..40].copy_from_slice(b"acsp");
    let catalog = "/StructTreeRoot << /K [] >> \
        /OutputIntents [<< /S /GTS_PDFA1 /DestOutputProfile 4 0 R >>]";
    let tokens = stream("", &b"1 ".repeat(2_000_001));
    let more = vec![stream("", &icc), tokens];
    assert_eq!(limits(catalog, "/Contents 5 0 R", more), [true, true]);
    let forms = (7..27).map(|next| {
        let resources = format!("/Resources << /XObject << /X {next} 0 R >> >>");
        stream(&format!("/Subtype /Form {resources}"), b"/X Do")
    });
    let mut more = vec![stream("", &icc), stream("", b"/X Do")];
    more.extend(forms);
    let page = "/Resources << /XObject << /X 6 0 R >> >> /Contents 5 0 R";
    assert_eq!(limits(catalog, page, more), [true, true]);
}
