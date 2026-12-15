use weavon_archive::opc::resolve_target;
use weavon_archive::xml::{XmlElement, XmlLimits, XmlOptions, parse};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_core::{Context, Limits};

use crate::{SheetValue, extract_sheet_values};

mod cases;
mod embed;
mod errors;
mod scale;

/// One series of a chart part, as a program reads it back.
#[derive(Debug)]
struct ReadSeries {
    name: String,
    name_ref: String,
    categories: Vec<String>,
    category_ref: Option<String>,
    values: Vec<f64>,
    value_ref: String,
    xs: Vec<f64>,
    x_ref: Option<String>,
}

/// A chart part, as a program reads it back.
#[derive(Debug)]
struct ReadChart {
    plot: String,
    bar_dir: Option<String>,
    grouping: Option<String>,
    title: Option<String>,
    legend: Option<String>,
    series: Vec<ReadSeries>,
}

fn entry(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    archive.read(name).unwrap()
}

fn entry_text(bytes: &[u8], name: &str) -> String {
    String::from_utf8(entry(bytes, name).unwrap_or_else(|| panic!("no part {name}"))).unwrap()
}

fn names(bytes: &[u8]) -> Vec<String> {
    Archive::open(bytes, ArchiveLimits::default())
        .unwrap()
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn xml(text: &str) -> XmlElement {
    parse(
        text,
        &XmlLimits::from_limits(&Limits::default()),
        XmlOptions::default(),
    )
    .unwrap()
    .root
}

fn child<'a>(el: &'a XmlElement, path: &[&str]) -> Option<&'a XmlElement> {
    path.iter().try_fold(el, |el, local| el.child_local(local))
}

fn val(el: &XmlElement, path: &[&str]) -> Option<String> {
    child(el, path)?.attr_unqualified("val").map(str::to_owned)
}

fn texts(el: Option<&XmlElement>, cache: &str) -> (Option<String>, Vec<String>) {
    let Some(reference) = el else {
        return (None, Vec::new());
    };
    let formula = child(reference, &["f"]).map(|f| f.text().to_string());
    let points = child(reference, &[cache])
        .map(|cache| {
            cache
                .children_local("pt")
                .map(|pt| child(pt, &["v"]).map_or_else(String::new, |v| v.text().to_string()))
                .collect()
        })
        .unwrap_or_default();
    (formula, points)
}

fn read_chart(part: &str) -> ReadChart {
    let root = xml(part);
    assert_eq!(root.name.local.as_str(), "chartSpace");
    let chart = child(&root, &["chart"]).unwrap();
    let plot_area = child(chart, &["plotArea"]).unwrap();
    let plot = plot_area
        .elements()
        .find(|el| el.name.local.ends_with("Chart"))
        .unwrap();
    let title = child(chart, &["title"]).map(|title| title.all_text().to_string());
    if title.is_none() {
        assert_eq!(val(chart, &["autoTitleDeleted"]).as_deref(), Some("1"));
    }
    let series = plot
        .children_local("ser")
        .map(|ser| {
            let (name_ref, name) = texts(child(ser, &["tx", "strRef"]), "strCache");
            let (category_ref, categories) = texts(child(ser, &["cat", "strRef"]), "strCache");
            let numbers = |path: &[&str]| {
                let (formula, values) = texts(child(ser, path), "numCache");
                let values = values.iter().map(|v| v.parse::<f64>().unwrap()).collect();
                (formula, values)
            };
            let (value_ref, values) = if plot.name.local.as_str() == "scatterChart" {
                numbers(&["yVal", "numRef"])
            } else {
                numbers(&["val", "numRef"])
            };
            let (x_ref, xs) = numbers(&["xVal", "numRef"]);
            ReadSeries {
                name: name.concat(),
                name_ref: name_ref.unwrap(),
                categories,
                category_ref,
                values,
                value_ref: value_ref.unwrap(),
                xs,
                x_ref,
            }
        })
        .collect();
    ReadChart {
        plot: plot.name.local.to_string(),
        bar_dir: val(plot, &["barDir"]),
        grouping: val(plot, &["grouping"]),
        title,
        legend: val(chart, &["legend", "legendPos"]),
        series,
    }
}

/// The cells of a sheet from `A1`, row by row.
fn sheet_cells(xlsx: &[u8], sheet: &str) -> Vec<Vec<SheetValue>> {
    extract_sheet_values(
        xlsx,
        Some(sheet),
        Some((1, 1, 1_048_576, 16_384)),
        None,
        None,
        &mut Context::pure(),
    )
    .unwrap()
    .rows
}

fn column_number(letters: &str) -> usize {
    letters
        .bytes()
        .fold(0, |col, letter| col * 26 + usize::from(letter - b'A' + 1))
}

/// Splits a formula such as `'O''Brien'!$B$2:$B$5` into the sheet name and
/// the cells, as one-based rows and columns.
fn resolve(formula: &str) -> (String, Vec<(usize, usize)>) {
    let (sheet, range) = formula.rsplit_once('!').unwrap();
    let sheet = match sheet.strip_prefix('\'') {
        Some(quoted) => quoted.strip_suffix('\'').unwrap().replace("''", "'"),
        None => sheet.to_owned(),
    };
    let cell = |text: &str| {
        let text = text.trim_start_matches('$');
        let (letters, row) = text.split_once('$').unwrap();
        (row.parse::<usize>().unwrap(), column_number(letters))
    };
    let (from, to) = range.split_once(':').map_or_else(
        || (cell(range), cell(range)),
        |(from, to)| (cell(from), cell(to)),
    );
    assert_eq!(from.1, to.1, "a series range spans one column");
    (sheet, (from.0..=to.0).map(|row| (row, from.1)).collect())
}

fn cell(cells: &[Vec<SheetValue>], (row, col): (usize, usize)) -> SheetValue {
    cells
        .get(row - 1)
        .and_then(|line| line.get(col - 1))
        .cloned()
        .unwrap_or(SheetValue::Empty)
}

fn text_cells(cells: &[Vec<SheetValue>], formula: &str) -> Vec<String> {
    resolve(formula)
        .1
        .into_iter()
        .map(|at| match cell(cells, at) {
            SheetValue::String(text) => text,
            other => panic!("the cell {at:?} of {formula} holds {other:?}, not a text"),
        })
        .collect()
}

fn number_cells(cells: &[Vec<SheetValue>], formula: &str) -> Vec<f64> {
    resolve(formula)
        .1
        .into_iter()
        .map(|at| match cell(cells, at) {
            SheetValue::Number(text) => text.parse().unwrap(),
            other => panic!("the cell {at:?} of {formula} holds {other:?}, not a number"),
        })
        .collect()
}

/// Checks that each formula of the chart names the cells of the sheet
/// `sheet` of `workbook` that hold the cached values.
fn check_formulas(chart: &ReadChart, workbook: &[u8], sheet: &str) {
    let cells = sheet_cells(workbook, sheet);
    for series in &chart.series {
        for formula in [&series.name_ref, &series.value_ref]
            .into_iter()
            .chain(&series.category_ref)
            .chain(&series.x_ref)
        {
            assert_eq!(resolve(formula).0, sheet, "the formula {formula}");
        }
        assert_eq!(
            text_cells(&cells, &series.name_ref),
            std::slice::from_ref(&series.name)
        );
        assert_eq!(number_cells(&cells, &series.value_ref), series.values);
        if let Some(formula) = &series.category_ref {
            assert_eq!(text_cells(&cells, formula), series.categories);
        }
        if let Some(formula) = &series.x_ref {
            assert_eq!(number_cells(&cells, formula), series.xs);
        }
    }
}

/// The embedded workbook of a chart part of a presentation.
fn embedded_workbook(pptx: &[u8], chart: &str) -> Vec<u8> {
    let rels = xml(&entry_text(
        pptx,
        &weavon_archive::opc::rels_part_for(chart),
    ));
    let target = rels
        .children_local("Relationship")
        .find(|rel| {
            rel.attr_unqualified("Type")
                .is_some_and(|kind| kind.ends_with("/package"))
        })
        .and_then(|rel| rel.attr_unqualified("Target"))
        .unwrap()
        .to_owned();
    entry(pptx, &resolve_target(chart, &target).unwrap()).unwrap()
}

fn two_slide_deck() -> Vec<u8> {
    use weavon_ast::{Attr, Block, Inline, Pandoc};
    use weavon_core::{BinaryWriter, PureHost, WriterOptions};
    let words = |text: &str| vec![Inline::Str(text.into())];
    let doc = Pandoc {
        blocks: vec![
            Block::header(2, Attr::default(), words("One")),
            Block::Para(words("First")),
            Block::header(2, Attr::default(), words("Two")),
            Block::Para(words("Second")),
        ],
        ..Pandoc::default()
    };
    let mut context = Context::new(Box::new(PureHost::default()));
    crate::pptx::PptxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap()
}

/// A workbook with the sheets `Summary` and `Data`, shared strings and
/// styles. `strict` gives it the namespaces of Strict OOXML.
fn two_sheet_workbook(strict: bool) -> Vec<u8> {
    let (main, rel) = if strict {
        (
            "http://purl.oclc.org/ooxml/spreadsheetml/main",
            "http://purl.oclc.org/ooxml/officeDocument/relationships",
        )
    } else {
        (
            "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
        )
    };
    let declaration = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
    let sml = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let rels = |list: &[(&str, &str, &str)]| {
        let items: String = list
            .iter()
            .map(|(id, kind, target)| {
                format!(r#"<Relationship Id="{id}" Type="{rel}/{kind}" Target="{target}"/>"#)
            })
            .collect();
        format!(
            r#"{declaration}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{items}</Relationships>"#
        )
    };
    let margins = r#"<pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/>"#;
    let entries = [
        (
            "[Content_Types].xml",
            format!(
                r#"{declaration}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{sml}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{sml}.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="{sml}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="{sml}.styles+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="{sml}.sharedStrings+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            rels(&[("rId1", "officeDocument", "xl/workbook.xml")]),
        ),
        (
            "xl/workbook.xml",
            format!(
                r#"{declaration}<workbook xmlns="{main}" xmlns:r="{rel}"><bookViews><workbookView/></bookViews><sheets><sheet name="Summary" sheetId="1" r:id="rId1"/><sheet name="Data" sheetId="2" r:id="rId2"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            rels(&[
                ("rId1", "worksheet", "worksheets/sheet1.xml"),
                ("rId2", "worksheet", "worksheets/sheet2.xml"),
                ("rId3", "styles", "styles.xml"),
                ("rId4", "sharedStrings", "sharedStrings.xml"),
            ]),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!(
                r#"{declaration}<worksheet xmlns="{main}" xmlns:r="{rel}"><dimension ref="A1:B2"/><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" s="1"><v>42</v></c></row><row r="2"><c r="A2" t="s"><v>1</v></c></row></sheetData>{margins}</worksheet>"#
            ),
        ),
        (
            "xl/worksheets/sheet2.xml",
            format!(
                r#"{declaration}<worksheet xmlns="{main}" xmlns:r="{rel}"><dimension ref="A1"/><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData>{margins}<extLst><ext uri="{{00000000-0000-0000-0000-000000000001}}"/></extLst></worksheet>"#
            ),
        ),
        (
            "xl/styles.xml",
            format!(
                r#"{declaration}<styleSheet xmlns="{main}"><fonts count="1"><font><sz val="11"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf numFmtId="3" applyNumberFormat="1"/></cellXfs></styleSheet>"#
            ),
        ),
        (
            "xl/sharedStrings.xml",
            format!(
                r#"{declaration}<sst xmlns="{main}" count="2" uniqueCount="2"><si><t>Title</t></si><si><t>Note</t></si></sst>"#
            ),
        ),
    ];
    let mut writer = weavon_archive::zip::ArchiveWriter::new();
    for (name, text) in &entries {
        writer.write_deflated(name, text.as_bytes()).unwrap();
    }
    writer.finish().unwrap()
}

/// The `Sales` chart, with two series over three quarters.
fn sales_spec() -> crate::charts::ChartSpec {
    use crate::charts::{ChartKind, ChartSeries, ChartSpec};
    let mut spec = ChartSpec::new(ChartKind::Column);
    spec.title = Some("Sales".to_owned());
    spec.categories = vec!["Q1".to_owned(), "Q2".to_owned(), "Q3".to_owned()];
    spec.series = vec![
        ChartSeries::new("North", vec![10.0, 20.0, 30.0]),
        ChartSeries::new("South", vec![5.0, 15.0, 25.0]),
    ];
    spec
}
