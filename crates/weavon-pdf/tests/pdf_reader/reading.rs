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

fn grid<const N: usize>(xs: [usize; N], rows: &[[&str; N]], pitch: usize) -> Vec<Vec<String>> {
    let mut page = String::new();
    for (i, fields) in rows.iter().enumerate() {
        let y = 700 - i * pitch;
        for (x, field) in xs.into_iter().zip(fields) {
            if !field.is_empty() {
                page.push_str(&format!("BT /F1 10 Tf {x} {y} Td ({field}) Tj ET\n"));
            }
        }
    }
    let (doc, _) = read(&page_pdf(page.as_bytes(), "", &[]));
    let [Block::Table(table)] = doc.blocks.as_slice() else {
        panic!("{:?}", doc.blocks)
    };
    table
        .head
        .rows
        .iter()
        .chain(&table.bodies[0].body)
        .map(|row| row.cells.iter().map(cell_text).collect())
        .collect()
}

#[test]
fn sparse_rows_use_the_full_header_even_when_no_body_row_is_complete() {
    let rows = [
        ["Product", "Location", "Planned", "Count", "Delta", "Status"],
        ["Bolt", "East", "20", "", "", ""],
        ["", "West", "", "14", "-6", ""],
        ["Nut", "", "30", "31", "", "OK"],
        ["", "South", "", "", "+5", ""],
        ["Spring", "North", "", "9", "", "CRITICAL"],
        ["", "", "21", "", "-12", ""],
    ];
    assert_eq!(grid([48, 151, 235, 320, 390, 470], &rows, 26), rows);
}

#[test]
fn two_wide_columns_of_labels_remain_rows() {
    let rows = [
        ["Product description", "Audit status note"],
        ["Industrial motor unit", "Passed inspection"],
        ["Power supply unit", "CRITICAL fault found"],
    ];
    assert_eq!(grid([40, 300], &rows, 16), rows);
}

#[test]
fn wide_cells_with_five_words_stay_in_their_rows() {
    let rows = [
        [
            "Product name for warehouse use",
            "Storage building",
            "Audit status note",
        ],
        [
            "Industrial motor unit type one",
            "Northern building",
            "Passed inspection",
        ],
        [
            "High voltage power supply two",
            "Southern building",
            "CRITICAL fault found",
        ],
    ];
    assert_eq!(grid([40, 250, 420], &rows, 16), rows);
}

#[test]
fn small_margin_notes_do_not_form_a_table_with_prose() {
    let (doc, _) = read(&page_pdf(
        b"BT /F1 10 Tf 125 700 Td (Here is the opening of a paragraph about a local river.) Tj
    0 -14 Td (Its water flows into the valley below the bridge and past the village.) Tj
    0 -14 Td (The river meets a stream before it reaches the sea.) Tj ET
    BT /F1 8 Tf 25 686 Td (Note) Tj 0 -14 Td (on left side) Tj ET",
        "",
        &[],
    ));
    assert!(
        !doc.blocks.iter().any(|b| matches!(b, Block::Table(_))),
        "{:?}",
        doc.blocks
    );
    assert!(block_text(&doc.blocks).contains("on left side"));
}

fn collision(content: &[u8]) -> bool {
    let (doc, ctx) = read(&page_pdf(content, "", &[]));
    assert!(!doc.blocks.is_empty());
    has_code(&ctx, "W_PDF_LAYOUT_UNCERTAIN")
}

#[test]
fn late_overlay_warns_even_after_an_unrelated_line() {
    assert!(collision(
        b"BT /F1 12 Tf 72 700 Td (Original text) Tj 0 -30 Td (Other line) Tj
        12 30 Td (Overlay text) Tj ET"
    ));
}

#[test]
fn overlapping_numeric_cells_warn() {
    assert!(collision(
        b"BT /F1 12 Tf 72 700 Td (123456.78) Tj 6 0 Td (987654.32) Tj ET"
    ));
}

#[test]
fn a_vertical_offset_does_not_hide_a_collision() {
    assert!(collision(
        b"BT /F1 12 Tf 72 700 Td (First sentence) Tj 12 -2 Td (Second sentence) Tj ET"
    ));
}

#[test]
fn double_striking_a_label_is_not_a_collision() {
    assert!(!collision(
        b"BT /F1 12 Tf 72 700 Td (Total) Tj 0.2 0 Td (Total ) Tj ET"
    ));
}

fn type_one_text(font: &str, codes: &str) -> String {
    let pdf = classic_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream("", format!("BT /F1 10 Tf 72 700 Td <{codes}> Tj ET").as_bytes()),
        format!("<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+{font} >>").into_bytes(),
    ], "/Root 1 0 R");
    block_text(&read(&pdf).0.blocks).trim().to_owned()
}

#[test]
fn explicit_unknown_glyphs_clear_the_base_slot() {
    assert_eq!(
        type_one_text(
            "CMEX10 /Encoding << /Differences [0 /.notdef /unknownGlyph] >>",
            "000102"
        ),
        "��["
    );
    assert_eq!(
        type_one_text(
            "Helvetica /Encoding << /Differences [65 /.notdef] >>",
            "4142"
        ),
        "�B"
    );
}

#[test]
fn type_one_math_fonts_use_their_native_slots() {
    assert_eq!(type_one_text("CMEX10", "3F7778797E7F"), "⏐‖↑↓⇑⇓");
    assert_eq!(type_one_text("CMSY10", "00010218193233"), "−·×∼≈∈∋");
    assert_eq!(type_one_text("CMMI10", "0B0C0D0E"), "αβγδ");
}

#[test]
fn rotated_stamp_never_sets_the_baseline_of_body_text() {
    let (doc, _) = read(&page_pdf(
        b"BT /F1 20 Tf 0 1 -1 0 30 694 Tm (Vertical publication stamp) Tj ET
        BT /F1 10 Tf 72 700 Td (Ordinary words above the stamp origin) Tj
        0 -13 Td (Ordinary words below the stamp origin) Tj ET",
        "",
        &[],
    ));
    for block in &doc.blocks {
        if let Block::Para(items) = block {
            assert!(
                !has_inline(items, &|i| matches!(
                    i,
                    Inline::Superscript(_) | Inline::Subscript(_)
                )),
                "{items:?}"
            );
        }
    }
    assert!(block_text(&doc.blocks).contains("Ordinary words"));
}
