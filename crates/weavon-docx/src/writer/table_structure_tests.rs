#![allow(clippy::unwrap_used)]

use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Pandoc, Row, Table, TableBody,
};
use weavon_core::{BinaryWriter, CompatMode, Context, WriterOptions};

fn document(blocks: Vec<Block>, mode: CompatMode) -> String {
    let mut context = Context::pure();
    context.set_compat_mode(mode);
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap()
}

fn assert_each_table_has_a_row(label: &str, xml: &str) {
    for (start, _) in xml.match_indices("<w:tbl>") {
        let rest = &xml[start..];
        let row = rest.find("<w:tr>");
        let end = rest.find("</w:tbl>");
        assert!(
            matches!((row, end), (Some(row), Some(end)) if row < end),
            "{label}: table with no row in {xml}"
        );
    }
}

/// MS-OI29500 section 17.4.65 says that Word cannot open a file in which the
/// last block element of a `w:tc` is not a paragraph.
fn assert_each_cell_ends_with_a_paragraph(label: &str, xml: &str) {
    assert!(
        !xml.contains("</w:tbl></w:tc>"),
        "{label}: cell ends with a table in {xml}"
    );
}

fn text(value: &str) -> Block {
    Block::Plain(vec![Inline::Str(value.into())])
}

fn caption(value: &str) -> Caption {
    Caption {
        short: None,
        long: vec![text(value)],
    }
}

fn empty_figure() -> Block {
    Block::figure(Attr::default(), caption("Cap"), Vec::new())
}

fn table(columns: usize, rows: Vec<Vec<Block>>, title: &str) -> Block {
    Block::Table(Box::new(Table {
        caption: caption(title),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            };
            columns
        ],
        bodies: vec![TableBody {
            body: rows
                .into_iter()
                .map(|cells| Row {
                    cells: cells
                        .into_iter()
                        .map(|block| Cell {
                            content: vec![block],
                            ..Cell::default()
                        })
                        .collect(),
                    ..Row::default()
                })
                .collect(),
            ..TableBody::default()
        }],
        ..Table::default()
    }))
}

fn inputs() -> Vec<(&'static str, Vec<Block>)> {
    vec![
        ("figure with no content", vec![empty_figure()]),
        (
            "figure with an identifier and no content",
            vec![Block::figure(
                Attr::new("fig", Vec::new(), Vec::new()),
                caption("Cap"),
                Vec::new(),
            )],
        ),
        (
            "figure with no content in a list",
            vec![Block::BulletList(vec![vec![empty_figure()]])],
        ),
        (
            "figure with no content in a quote",
            vec![Block::BlockQuote(vec![empty_figure()])],
        ),
        (
            "figure with no content in a figure",
            vec![Block::figure(
                Attr::default(),
                caption("Outer"),
                vec![empty_figure()],
            )],
        ),
        ("table with no row", vec![table(1, Vec::new(), "Cap")]),
        ("table with no column", vec![table(0, vec![vec![]], "Cap")]),
        (
            "table with no row in a figure",
            vec![Block::figure(
                Attr::default(),
                caption("Outer"),
                vec![table(1, Vec::new(), "")],
            )],
        ),
        (
            "table with no row in a cell",
            vec![table(1, vec![vec![table(1, Vec::new(), "")]], "")],
        ),
        (
            "table in a cell",
            vec![table(
                1,
                vec![vec![table(1, vec![vec![text("x")]], "")]],
                "",
            )],
        ),
        (
            "text and a table in a cell",
            vec![table(
                1,
                vec![vec![Block::div(
                    Attr::default(),
                    vec![text("a"), table(1, vec![vec![text("x")]], "")],
                )]],
                "",
            )],
        ),
        (
            "table in a figure",
            vec![Block::figure(
                Attr::default(),
                caption("Outer"),
                vec![table(1, vec![vec![text("x")]], "")],
            )],
        ),
    ]
}

#[test]
fn native_mode_writes_no_table_without_a_row() {
    for (label, blocks) in inputs() {
        assert_each_table_has_a_row(label, &document(blocks, CompatMode::Native));
    }
}

#[test]
fn every_cell_ends_with_a_paragraph() {
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        for (label, blocks) in inputs() {
            assert_each_cell_ends_with_a_paragraph(label, &document(blocks, mode));
        }
    }
}

#[test]
fn compat_mode_writes_the_empty_tables_of_pandoc() {
    let look = r#"<w:tblLook w:firstRow="0" w:lastRow="0" w:firstColumn="0" w:lastColumn="0""#;
    let cases = [
        (
            empty_figure(),
            format!(
                r#"<w:tbl><w:tblPr><w:tblStyle w:val="FigureTable" /><w:tblW w:type="auto" w:w="0" /><w:jc w:val="center" />{look} /></w:tblPr><w:tblGrid /></w:tbl>"#
            ),
        ),
        (
            table(1, Vec::new(), "Cap"),
            format!(
                r#"<w:tbl><w:tblPr><w:tblStyle w:val="Table" /><w:tblW w:type="auto" w:w="0" />{look} w:noHBand="0" w:noVBand="0" w:val="0000" /><w:tblCaption w:val="Cap" /></w:tblPr><w:tblGrid><w:gridCol w:w="7920" /></w:tblGrid></w:tbl>"#
            ),
        ),
        (
            table(0, vec![vec![]], "Cap"),
            format!(
                r#"<w:tbl><w:tblPr><w:tblStyle w:val="Table" /><w:tblW w:type="pct" w:w="0" />{look} w:noHBand="0" w:noVBand="0" w:val="0000" /><w:tblCaption w:val="Cap" /></w:tblPr><w:tblGrid /></w:tbl>"#
            ),
        ),
    ];
    for (block, expected) in cases {
        let xml = document(vec![block], CompatMode::Pandoc3_14);
        assert!(xml.contains(&expected), "{xml}");
    }
}

#[test]
fn a_table_or_figure_with_no_content_keeps_its_caption() {
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        for blocks in [
            vec![empty_figure()],
            vec![table(1, Vec::new(), "Cap")],
            vec![table(0, vec![vec![]], "Cap")],
        ] {
            let xml = document(blocks, mode);
            assert!(xml.contains(">Cap</w:t>"), "{xml}");
        }
    }
}

#[test]
fn a_cell_that_ends_with_a_table_gets_an_empty_paragraph_after_it() {
    let inner = table(1, vec![vec![text("x")]], "");
    let xml = document(
        vec![table(1, vec![vec![inner]], "")],
        CompatMode::Pandoc3_14,
    );
    assert!(xml.contains("</w:tbl><w:p /></w:tc>"), "{xml}");
}

#[test]
fn compat_nested_table_cells_take_the_alignment_of_the_outer_cell() {
    const INNER_CELL: &str = r#"<w:pStyle w:val="Compact" /><w:jc w:val="center" /></w:pPr><w:r><w:t xml:space="preserve">x</w:t>"#;
    let inner = || table(1, vec![vec![text("x")]], "");
    let figure = Block::figure(Attr::default(), caption("Cap"), vec![inner()]);
    let xml = document(vec![figure], CompatMode::Pandoc3_14);
    assert!(xml.contains(INNER_CELL), "figure: {xml}");

    let Block::Table(mut outer) = table(1, vec![vec![inner()]], "") else {
        unreachable!()
    };
    outer.col_specs[0].align = Alignment::AlignCenter;
    let xml = document(vec![Block::Table(outer)], CompatMode::Pandoc3_14);
    assert!(xml.contains(INNER_CELL), "centred column: {xml}");

    let Block::Table(mut inner) = inner() else {
        unreachable!()
    };
    inner.col_specs[0].align = Alignment::AlignRight;
    let Block::Table(mut outer) = table(1, vec![vec![Block::Table(inner)]], "") else {
        unreachable!()
    };
    outer.col_specs[0].align = Alignment::AlignLeft;
    let xml = document(vec![Block::Table(outer)], CompatMode::Pandoc3_14);
    assert!(
        xml.contains(r#"<w:jc w:val="left" /><w:jc w:val="right" /></w:pPr>"#),
        "two alignments: {xml}"
    );
}

#[test]
fn two_adjacent_tables_get_an_empty_paragraph_between_them() {
    let t = || table(1, vec![vec![text("x")]], "");
    let cases = [
        (vec![t(), t()], 1),
        (vec![t(), t(), t()], 2),
        (vec![Block::div(Attr::default(), vec![t(), t()])], 1),
        (vec![Block::BulletList(vec![vec![t(), t()]])], 1),
        (vec![t(), text("y"), t()], 0),
        (vec![t(), Block::div(Attr::default(), vec![t()])], 0),
    ];
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        for (index, (blocks, want)) in cases.iter().enumerate() {
            let xml: String = document(blocks.clone(), mode)
                .lines()
                .map(str::trim)
                .collect();
            let got = xml.matches("</w:tbl><w:p />").count();
            assert_eq!(got, *want, "{mode:?} case {index}: {xml}");
        }
    }
}
