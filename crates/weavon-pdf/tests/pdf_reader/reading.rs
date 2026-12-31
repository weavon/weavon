use super::*;
use weavon_pages::PageItem;
use weavon_pdf::extract_pdf_pages;

#[test]
fn tex_extension_delimiters_fill_only_missing_unicode_mappings() {
    let pdf = classic_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream("", b"BT /F1 10 Tf 72 700 Td <0001101112130C50525253> Tj ET"),
        b"<< /Type /Font /Subtype /Type1 /BaseFont 7 0 R /ToUnicode 6 0 R /Encoding << /Differences [0 /Y 82 /parenleftbigg /summationdisplay] >> >>".to_vec(),
        stream("", b"begincmap 1 beginbfchar <00> <0058> endbfchar endcmap"),
        b"/ABCDEF+CMEX10".to_vec(),
    ], "/Root 1 0 R");
    let (doc, ctx) = read(&pdf);
    let expected = "X)()()∣∑((∑";
    assert_eq!(block_text(&doc.blocks).trim(), expected);
    let page = extract_pdf_pages(&pdf, &ctx)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert!(
        page.items
            .iter()
            .any(|item| matches!(item, PageItem::GlyphRun(run) if run.text == expected))
    );
}

#[test]
fn raised_and_lowered_digits_keep_their_baselines() {
    let pdf = page_pdf(
        b"BT /F1 12 Tf 72 650 Td (a) Tj /F1 8 Tf 4 Ts (2) Tj
        0 Ts /F1 12 Tf ( H) Tj /F1 8 Tf -3 Ts (2) Tj 0 Ts /F1 12 Tf (O) Tj ET
        BT /F1 12 Tf 72 610 Td (next line) Tj ET",
        "",
        &[],
    );
    let (doc, _) = read(&pdf);
    assert_eq!(
        doc.blocks,
        [
            Block::Para(vec![
                Inline::Str("a".into()),
                Inline::Superscript(words("2")),
                Inline::Space,
                Inline::Str("H".into()),
                Inline::Subscript(words("2")),
                Inline::Str("O".into())
            ]),
            Block::Para(words("next line")),
        ]
    );
}

#[test]
fn sparse_status_stays_in_its_own_row_and_column() {
    let mut page = String::new();
    for (y, fields) in [
        (
            700,
            [
                "Product code",
                "Storage area",
                "Expected",
                "Actual",
                "Variance",
                "Status",
            ],
        ),
        (684, ["Part A", "North", "23", "22", "", ""]),
        (668, ["Part B", "West", "19", "19", "", "OK"]),
        (652, ["Part C", "South", "32", "14", "18", "CRITICAL"]),
        (636, ["Part D", "East", "14", "15", "1", "OK"]),
    ] {
        for (x, value) in [50, 160, 260, 350, 420, 510].into_iter().zip(fields) {
            page.push_str(&format!("BT /F1 10 Tf {x} {y} Td ({value}) Tj ET\n"));
        }
    }
    let (doc, _) = read(&page_pdf(page.as_bytes(), "", &[]));
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("{:?}", doc.blocks)
    };
    let rows: Vec<_> = table
        .head
        .rows
        .iter()
        .chain(&table.bodies[0].body)
        .map(|row| row.cells.iter().map(cell_text).collect::<Vec<_>>())
        .collect();
    assert_eq!(rows[3], ["Part C", "South", "32", "14", "18", "CRITICAL"]);
    assert_eq!(rows[2], ["Part B", "West", "19", "19", "", "OK"]);
}

#[test]
fn overlapping_text_has_a_page_warning() {
    let pdf = page_pdf(
        b"BT /F1 12 Tf 80 650 Td (The original line) Tj ET
        BT /F1 12 Tf 104 650 Td (Different text) Tj ET",
        "",
        &[],
    );
    let (doc, ctx) = read(&pdf);
    assert!(block_text(&doc.blocks).contains("Different text"));
    assert!(
        has_code(&ctx, "W_PDF_LAYOUT_UNCERTAIN"),
        "{:?}",
        ctx.diagnostics()
    );
}

#[test]
fn a_spanning_heading_and_page_number_leave_the_columns_in_order() {
    let mut page = String::from(
        "BT /F2 18 Tf 210 712 Td (Title of this document) Tj ET\n\
        BT /F1 10 Tf 110 685 Td (Abstract with a summary spanning the gutter between the columns of the body.) Tj ET\n",
    );
    for (n, tag) in ["First", "Next", "Last"].iter().enumerate() {
        let y = 620 - 14 * n;
        page.push_str(&format!("BT /F1 10 Tf 65 {y} Td ({tag} left sentence describes the same historical event.) Tj ET\n\
            BT /F1 10 Tf 318 {y} Td ({tag} right sentence presents the opposing view.) Tj ET\n"));
    }
    page.push_str("BT /F1 10 Tf 303 48 Td (7) Tj ET");
    let (doc, ctx) = read(&page_pdf(page.as_bytes(), "", &[]));
    let text = block_text(&doc.blocks);
    let positions = [
        "Title",
        "Abstract",
        "First left",
        "Next left",
        "Last left",
        "First right",
        "Next right",
        "Last right",
        "7",
    ]
    .map(|s| text.find(s).unwrap_or_else(|| panic!("{s} in {text}")));
    assert!(positions.is_sorted(), "{text}");
    assert!(!has_code(&ctx, "W_PDF_LAYOUT_UNCERTAIN"));
}

#[test]
fn tagged_text_keeps_scripts_but_a_smaller_next_line_is_plain() {
    let content = b"/P <</MCID 0>> BDC BT /F1 12 Tf 72 700 Td (a) Tj
        /F1 8 Tf 4 Ts (2) Tj 0 Ts /F1 12 Tf ( H) Tj /F1 8 Tf -3 Ts (2) Tj
        0 Ts /F1 12 Tf (O) Tj 0 -14 Td /F1 8 Tf (next line) Tj ET EMC";
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R /StructParents 0 >>".to_vec(),
        stream("", content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /StructTreeRoot /K 7 0 R >>".to_vec(),
        b"<< /Type /StructElem /S /P /K 0 /Pg 3 0 R >>".to_vec(),
    ];
    let (doc, _) = read(&classic_pdf(&objects, "/Root 1 0 R"));
    let [Block::Para(items)] = doc.blocks.as_slice() else {
        panic!("{:?}", doc.blocks)
    };
    assert!(
        items.contains(&Inline::Superscript(words("2"))),
        "{items:?}"
    );
    assert!(items.contains(&Inline::Subscript(words("2"))), "{items:?}");
    assert!(items.ends_with(&words("next line")), "{items:?}");
}

#[test]
fn long_cells_on_each_side_of_a_gap_are_still_in_the_same_table() {
    let mut page = String::new();
    for (y, product, place, status) in [
        (700, "Item description", "Storage location", "Status"),
        (684, "Mechanical parts", "Southern building", "OK"),
        (668, "Electronic parts", "Northern building", "CRITICAL"),
    ] {
        for (x, value) in [(70, product), (260, place), (450, status)] {
            page.push_str(&format!("BT /F1 10 Tf {x} {y} Td ({value}) Tj ET\n"));
        }
    }
    let (doc, _) = read(&page_pdf(page.as_bytes(), "", &[]));
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("{:?}", doc.blocks)
    };
    let last = table.bodies[0].body.last().unwrap();
    let cells: Vec<_> = last.cells.iter().map(cell_text).collect();
    assert_eq!(cells, ["Electronic parts", "Northern building", "CRITICAL"]);
}
