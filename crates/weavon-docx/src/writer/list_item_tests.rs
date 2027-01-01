use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Pandoc, Row, Table, TableBody,
};
use weavon_core::{BinaryWriter, Context, WriterOptions};

fn compat_document(blocks: Vec<Block>) -> String {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut Context::pure())
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap()
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn table() -> Block {
    Block::Table(Box::new(Table {
        col_specs: vec![ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }]
        .into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![Cell {
                    content: vec![Block::Plain(vec![Inline::Str("x".into())])],
                    ..Cell::default()
                }],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    }))
}

fn figure() -> Block {
    Block::figure(
        Attr::default(),
        Caption {
            short: None,
            long: vec![Block::Plain(vec![Inline::Str("Cap".into())])],
        },
        vec![para("a"), para("b")],
    )
}

fn item(blocks: Vec<Block>) -> Block {
    Block::BulletList(vec![blocks])
}

const NUMBER: &str = r#"<w:numPr><w:ilvl w:val="0" /><w:numId w:val="1001" /></w:numPr>"#;

#[test]
fn compat_list_items_place_the_number_as_pandoc_does() {
    let cases = [
        ("table first", vec![item(vec![table()])], 0),
        ("figure first", vec![item(vec![figure()])], 0),
        (
            "table, then text",
            vec![item(vec![table(), para("after")])],
            0,
        ),
        ("rule first", vec![item(vec![Block::HorizontalRule])], 0),
        (
            "rule, then text",
            vec![item(vec![Block::HorizontalRule, para("after")])],
            1,
        ),
        (
            "quote, then text",
            vec![item(vec![
                Block::BlockQuote(vec![para("q")]),
                para("after"),
            ])],
            1,
        ),
        (
            "quote first",
            vec![item(vec![Block::BlockQuote(vec![para("q")])])],
            1,
        ),
        (
            "heading first",
            vec![item(vec![Block::header(
                2,
                Attr::default(),
                vec![Inline::Str("h".into())],
            )])],
            1,
        ),
        (
            "div first",
            vec![item(vec![Block::div(
                Attr::new("d", Vec::new(), Vec::new()),
                vec![para("x")],
            )])],
            1,
        ),
        (
            "nested list first",
            vec![item(vec![item(vec![table()])])],
            1,
        ),
    ];
    for (label, blocks, numbers) in cases {
        let xml = compat_document(blocks);
        assert_eq!(xml.matches(NUMBER).count(), numbers, "{label}: {xml}");
    }
}

#[test]
fn compat_quote_and_heading_take_the_number_of_their_item() {
    let xml = compat_document(vec![item(vec![Block::BlockQuote(vec![para("q")])])]);
    assert!(
        xml.contains(&format!(r#"<w:pStyle w:val="BlockText" />{NUMBER}"#)),
        "{xml}"
    );
    let xml = compat_document(vec![item(vec![Block::header(
        2,
        Attr::default(),
        vec![Inline::Str("h".into())],
    )])]);
    assert!(
        xml.contains(&format!(r#"<w:pStyle w:val="Heading2" />{NUMBER}"#)),
        "{xml}"
    );
}

#[test]
fn compat_tables_in_list_items_are_indented_to_the_level() {
    let xml = compat_document(vec![item(vec![table()])]);
    assert!(
        xml.contains(r#"<w:tblW w:type="auto" w:w="0" /><w:jc w:val="left" /><w:tblInd w:w="720" w:type="dxa" /><w:tblLook "#),
        "{xml}"
    );
    let xml = compat_document(vec![item(vec![item(vec![table()])])]);
    assert!(
        xml.contains(r#"<w:tblInd w:w="1440" w:type="dxa" />"#),
        "{xml}"
    );
    let xml = compat_document(vec![Block::BlockQuote(vec![table()])]);
    assert!(!xml.contains("<w:tblInd "), "{xml}");
}
