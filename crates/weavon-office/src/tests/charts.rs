use super::*;

const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const SHEET_DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";

fn cache(kind: &str, points: &[&str]) -> String {
    let points: String = (points.iter().enumerate())
        .filter(|(_, text)| !text.is_empty())
        .map(|(index, text)| format!(r#"<c:pt idx="{index}"><c:v>{text}</c:v></c:pt>"#))
        .collect();
    format!("<c:{kind}Ref><c:{kind}Cache>{points}</c:{kind}Cache></c:{kind}Ref>")
}

fn series(name: &str, categories: &[&str], values: &[&str]) -> String {
    let name = if name.is_empty() {
        String::new()
    } else {
        format!("<c:tx>{}</c:tx>", cache("str", &[name]))
    };
    let (categories, values) = (cache("str", categories), cache("num", values));
    format!("<c:ser>{name}<c:cat>{categories}</c:cat><c:val>{values}</c:val></c:ser>")
}

fn chart(plots: &str) -> String {
    let title =
        "<c:title><c:tx><c:rich><a:p><a:r><a:t>Sales</a:t></a:r></a:p></c:rich></c:tx></c:title>";
    format!(
        r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart>{title}<c:plotArea>{plots}</c:plotArea></c:chart></c:chartSpace>"#
    )
}

fn relation(kind: &str, target: &str) -> String {
    format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="r1" Type="{R}/{kind}" Target="{target}"/></Relationships>"#
    )
}

fn deck(chart: &str) -> Vec<u8> {
    zipped(&[
        (
            "ppt/presentation.xml",
            &format!(
                r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId r:id="r1"/></p:sldIdLst></p:presentation>"#
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            &relation("slide", "slides/slide1.xml"),
        ),
        (
            "ppt/slides/slide1.xml",
            &format!(
                r#"<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"><p:cSld><p:spTree><p:graphicFrame><a:graphic><a:graphicData uri="{C}"><c:chart xmlns:c="{C}" r:id="r1"/></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>"#
            ),
        ),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            &relation("chart", "../charts/chart1.xml"),
        ),
        ("ppt/charts/chart1.xml", chart),
    ])
}

fn workbook(chart: &str) -> Vec<u8> {
    zipped(&[
        (
            "_rels/.rels",
            &relation("officeDocument", "xl/workbook.xml"),
        ),
        (
            "xl/workbook.xml",
            &format!(
                r#"<workbook xmlns="{S}" xmlns:r="{R}"><sheets><sheet name="One" r:id="r1"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            &relation("worksheet", "worksheets/sheet1.xml"),
        ),
        (
            "xl/worksheets/sheet1.xml",
            &format!(
                r#"<worksheet xmlns="{S}" xmlns:r="{R}"><sheetData/><drawing r:id="r1"/></worksheet>"#
            ),
        ),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            &relation("drawing", "../drawings/drawing1.xml"),
        ),
        (
            "xl/drawings/drawing1.xml",
            &format!(
                r#"<d:wsDr xmlns:d="{SHEET_DRAWING}" xmlns:a="{A}"><d:grpSp><a:graphicData><c:chart xmlns:c="{C}" xmlns:r="{R}" r:id="r1"/></a:graphicData></d:grpSp></d:wsDr>"#
            ),
        ),
        (
            "xl/drawings/_rels/drawing1.xml.rels",
            &relation("chart", "../charts/chart1.xml"),
        ),
        ("xl/charts/chart1.xml", chart),
    ])
}

/// Returns the chart type and the text of each table: the header row, then the body rows.
fn tables(block: &Block) -> (String, Vec<Vec<Vec<String>>>) {
    let Block::Div(div) = block else {
        panic!("expected a chart: {block:?}");
    };
    assert!(div.0.has_class("chart"));
    let tables = div.1.iter().map(|block| {
        let Block::Table(table) = block else {
            panic!("expected a table");
        };
        assert_eq!(table.caption.long, [Block::Plain(words("Sales"))]);
        let rows = table.head.rows.iter().chain(&table.bodies[0].body);
        rows.map(|row| {
            row.cells
                .iter()
                .map(|cell| cell_words(&cell.content))
                .collect()
        })
        .collect()
    });
    (div.0.attributes[0].1.to_string(), tables.collect())
}

fn cell_words(content: &[Block]) -> String {
    let [Block::Plain(inlines)] = content else {
        panic!("expected one plain block");
    };
    let text = |inline: &Inline| match inline {
        Inline::Str(text) => text.to_string(),
        _ => " ".to_owned(),
    };
    inlines.iter().map(text).collect()
}

#[test]
fn both_readers_show_the_series_of_a_chart_in_tables() {
    let quarters = ["Q1", "Q2"];
    let first = series("North", &quarters, &["1", "2.5"]);
    let same_categories = series("", &quarters, &["", "4"]);
    let more_values = series("West", &quarters, &["5", "6", "7"]);
    let part = chart(&format!(
        "<c:barChart>{first}{same_categories}</c:barChart><c:lineChart>{more_values}</c:lineChart>"
    ));
    let expected: Vec<Vec<Vec<String>>> = [
        &[
            &["", "North", "Series2"][..],
            &["Q1", "1", ""],
            &["Q2", "2.5", "4"],
        ][..],
        &[&["", "West"], &["Q1", "5"], &["Q2", "6"], &["3", "7"]],
    ]
    .iter()
    .map(|table| {
        let row = |row: &&[&str]| row.iter().map(|text| (*text).to_owned()).collect();
        table.iter().map(row).collect()
    })
    .collect();
    for (format, bytes) in [("pptx", deck(&part)), ("xlsx", workbook(&part))] {
        for mut context in [Context::pure(), native()] {
            let doc = read(format, &bytes, &mut context).unwrap();
            assert_eq!(doc.blocks.len(), 2, "{format}");
            assert_eq!(
                tables(&doc.blocks[1]),
                ("bar line".to_owned(), expected.clone())
            );
        }
    }
}

#[test]
fn a_chart_without_values_gives_a_note_only_in_a_compat_slide() {
    let note = format!("[Graphic: other: {C}]");
    for part in [chart(""), "<c:chartSpace".to_owned()] {
        let slide = read("pptx", &deck(&part), &mut Context::pure()).unwrap();
        assert_eq!(
            slide.blocks[1..],
            [Block::Para(vec![Inline::Str(note.as_str().into())])]
        );
        let slide = read("pptx", &deck(&part), &mut native()).unwrap();
        assert_eq!(slide.blocks.len(), 1);
        let sheet = read("xlsx", &workbook(&part), &mut Context::pure()).unwrap();
        assert_eq!(sheet.blocks.len(), 1);
    }
}

#[test]
fn the_tables_of_a_chart_count_against_the_cell_limit() {
    let part = r#"<c:ser><c:val><c:numRef><c:numCache><c:ptCount val="4000000000"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>"#;
    let part = chart(&format!("<c:barChart>{part}</c:barChart>"));
    for (format, bytes) in [("pptx", deck(&part)), ("xlsx", workbook(&part))] {
        let error = read(format, &bytes, &mut Context::pure()).unwrap_err();
        assert!(error.to_string().contains("Table exceeds the cell limit"));
    }
}
