//! The grid of tables, merged cells, and the numbers of lists.

use crate::common::*;
use weavon_scene_docx::units::{ListLevel, Twips};
use weavon_scene_docx::*;

fn first_table(table: Table) -> Xml {
    document(&scene(vec![Block::Table(table)])).all("w:tbl")[0].clone()
}

/// Checks that each row covers the grid, and that each part of a merged cell has
/// the part above it. Returns the number of columns.
fn check_grid(table: &Xml) -> usize {
    let columns = table.at("w:tblGrid").children.len();
    let mut above: Vec<(usize, usize)> = Vec::new();
    for row in table.children.iter().filter(|child| child.name == "w:tr") {
        let (mut column, mut open) = (0, Vec::new());
        for cell in row.children.iter().filter(|child| child.name == "w:tc") {
            let props = cell.at("w:tcPr");
            let span = props
                .child("w:gridSpan")
                .map_or(1, |span| span.val().parse().unwrap());
            if let Some(merge) = props.child("w:vMerge") {
                if merge.val() == "continue" {
                    assert!(above.contains(&(column, span)), "the cell above is open");
                }
                open.push((column, span));
            }
            assert_eq!(
                cell.children.last().unwrap().name,
                "w:p",
                "a cell ends with a paragraph"
            );
            column += span;
        }
        assert_eq!(column, columns, "the row covers the grid");
        above = open;
    }
    columns
}

fn spanning(columns: u16, rows: u16) -> Cell {
    Cell {
        columns,
        rows,
        ..cell("x")
    }
}

#[test]
fn merged_cells_cover_their_rows_and_columns() {
    let table = document(&sample()).all("w:tbl")[0].clone();
    assert_eq!(check_grid(&table), 3);
    let rows = table.all("w:tr");
    let merges = |row: &Xml| -> Vec<String> {
        let merges = row.all("w:vMerge").into_iter();
        merges.map(|merge| merge.val().to_owned()).collect()
    };
    assert_eq!(merges(rows[1]), ["restart"]);
    assert_eq!(merges(rows[2]), ["continue"]);
    assert_eq!(rows[1].all("w:gridSpan")[0].val(), "2");
    assert_eq!(rows[2].all("w:gridSpan")[0].val(), "2");
    assert_eq!(rows[2].words(), "e");
    assert!(rows[0].at("w:trPr").child("w:tblHeader").is_some());
    assert!(rows[0].at("w:trPr").child("w:cantSplit").is_some());
    assert_eq!(table.at("w:tblPr/w:tblLook").attribute("w:firstRow"), "1");
}

#[test]
fn the_columns_fill_the_text_width() {
    let table = first_table(table(vec![row(vec![cell("a"), cell("b"), cell("c")])], 3));
    let widths = table.all("w:gridCol");
    let sum: u32 = widths
        .iter()
        .map(|column| column.attribute("w:w").parse::<u32>().unwrap())
        .sum();
    assert_eq!(sum, 12_240 - 2 * 1440);
    assert_eq!(table.at("w:tblPr/w:tblW").attribute("w:w"), "9360");
}

#[test]
fn a_table_with_widths_keeps_them() {
    let widths = vec![Twips::new(1000), Twips::new(2500)];
    let mut table = table(
        vec![row(vec![cell("a"), cell("b")]), row(vec![spanning(2, 1)])],
        0,
    );
    table.grid = Grid::Widths(widths);
    let table = first_table(table);
    let widths: Vec<&str> = table
        .all("w:gridCol")
        .iter()
        .map(|column| column.attribute("w:w"))
        .collect();
    assert_eq!(widths, ["1000", "2500"]);
    assert_eq!(table.at("w:tblPr/w:tblLayout").attribute("w:type"), "fixed");
    let cells: Vec<&str> = table
        .all("w:tcW")
        .iter()
        .map(|width| width.attribute("w:w"))
        .collect();
    assert_eq!(cells, ["1000", "2500", "3500"]);
}

#[test]
fn a_table_with_wrong_spans_still_has_a_whole_grid() {
    let tables = [
        table(vec![row(vec![spanning(9, 9)]), row(vec![cell("a")])], 2),
        table(vec![row(vec![spanning(0, 0), cell("a"), cell("b")])], 1),
        table(vec![row(vec![]), row(vec![cell("a")]), row(vec![])], 3),
        table(
            vec![
                row(vec![cell("a"), spanning(1, 3), cell("b")]),
                row(vec![spanning(3, 1)]),
                row(vec![cell("c"), cell("d"), cell("e")]),
            ],
            3,
        ),
        table(
            vec![
                row(vec![spanning(1, 2), cell("a")]),
                row(vec![cell("b"), cell("c")]),
            ],
            2,
        ),
    ];
    for table in tables {
        let words: usize = table.rows.iter().map(|row| row.cells.len()).sum();
        let xml = first_table(table);
        check_grid(&xml);
        assert_eq!(xml.words().len(), words, "each cell keeps its text");
    }
}

#[test]
fn a_table_that_word_cannot_open_is_an_error() {
    let try_columns = |count: usize| {
        let cells = (0..count).map(|_| cell("x")).collect();
        let scene = scene(vec![Block::Table(table(vec![row(cells)], 0))]);
        let Route::Scene(job) = route(WriteMode::NativeScene, Some(&scene), false) else {
            panic!("the native mode writes a scene");
        };
        job.write(&EmitOptions::default()).map(|_| ())
    };
    assert_eq!(try_columns(63), Ok(()));
    let error = try_columns(64).unwrap_err();
    assert_eq!(error, EmitError::TableTooWide { columns: 64 });
    assert!(error.to_string().contains("64 columns"));
}

#[test]
fn two_tables_in_a_row_stay_two_tables() {
    let table = || Block::Table(table(vec![row(vec![cell("a")])], 1));
    let document = document(&scene(vec![table(), table()]));
    assert_eq!(
        document.at("w:body").names(),
        ["w:tbl", "w:p", "w:tbl", "w:p", "w:sectPr"]
    );
}

#[test]
fn a_table_with_no_cells_is_not_in_the_file() {
    let document = document(&scene(vec![Block::Table(Table::default()), body("text")]));
    assert!(!document.has("w:tbl"));
    assert_eq!(document.words(), "text");
}

#[test]
fn a_table_in_a_cell_fits_the_cell() {
    let inner = table(vec![row(vec![cell("in")])], 1);
    let outer = table(
        vec![row(vec![Cell::new(vec![Block::Table(inner)]), cell("b")])],
        2,
    );
    let outer = first_table(outer);
    let inner = outer.all("w:tbl")[1];
    let width =
        |table: &Xml| -> u32 { table.at("w:tblPr/w:tblW").attribute("w:w").parse().unwrap() };
    assert!(width(inner) < width(&outer) / 2);
}

fn numbering(scene: &SceneDoc) -> Xml {
    part(scene, "word/numbering.xml")
}

#[test]
fn list_items_name_their_list_and_level() {
    let document = document(&sample());
    let items: Vec<(String, String)> = document
        .all("w:numPr")
        .iter()
        .map(|item| {
            (
                item.at("w:ilvl").val().to_owned(),
                item.at("w:numId").val().to_owned(),
            )
        })
        .collect();
    let items: Vec<(&str, &str)> = items
        .iter()
        .map(|(level, list)| (level.as_str(), list.as_str()))
        .collect();
    assert_eq!(items, [("0", "1"), ("1", "1"), ("0", "2")]);
    let numbering = numbering(&sample());
    let formats: Vec<&str> = numbering
        .children
        .iter()
        .filter_map(|def| Some(def.child("w:lvl")?.at("w:numFmt").val()))
        .collect();
    assert_eq!(formats, ["bullet", "decimal"]);
    let texts: Vec<&str> = numbering.children[1]
        .all("w:lvlText")
        .iter()
        .map(|text| text.val())
        .collect();
    assert_eq!(texts[..3], ["%1.", "%2.", "%3."]);
    assert_eq!(texts.len(), 9);
}

#[test]
fn two_lists_with_one_definition_count_from_the_start() {
    let mut scene = SceneDoc::default();
    scene.add_list(ListDef::numbered(NumberFormat::Decimal, "(", ")"));
    let again = scene.lists[0].clone();
    scene.lists.push(again);
    scene.lists.push(List {
        def: 0,
        starts: [(ListLevel::MIN, 5)].into(),
    });
    let numbering = numbering(&scene);
    let lists: Vec<&Xml> = numbering
        .children
        .iter()
        .filter(|child| child.name == "w:num")
        .collect();
    assert!(lists[0].child("w:lvlOverride").is_none());
    let start = |list: &Xml| list.at("w:lvlOverride/w:startOverride").val().to_owned();
    assert_eq!(start(lists[1]), "1");
    assert_eq!(start(lists[2]), "5");
}

#[test]
fn a_numbered_heading_style_is_linked_to_its_level() {
    let mut scene = scene(vec![heading(1, "One"), heading(2, "Two")]);
    let mut def = ListDef::numbered(NumberFormat::Decimal, "", "");
    def.levels[1].text = "%1.%2".to_owned();
    let list = scene.add_list(def);
    for style in &mut scene.styles.styles {
        let level = match style.id.as_str() {
            "Heading1" => 0,
            "Heading2" => 1,
            _ => continue,
        };
        style.kind = StyleKind::Paragraph {
            list: Some(ListRef {
                list,
                level: ListLevel::new(level),
            }),
        };
    }
    let numbering = numbering(&scene);
    let levels = numbering.all("w:lvl");
    assert_eq!(levels[0].at("w:pStyle").val(), "Heading1");
    assert_eq!(levels[1].at("w:pStyle").val(), "Heading2");
    assert!(levels[2].child("w:pStyle").is_none());
    let styles = part(&scene, "word/styles.xml");
    let style = styles
        .all("w:style")
        .into_iter()
        .find(|style| style.attribute("w:styleId") == "Heading2")
        .unwrap();
    assert_eq!(style.at("w:pPr/w:numPr/w:numId").val(), "1");
}

#[test]
fn an_inferred_grid_keeps_horizontal_and_vertical_spans() {
    let xml = first_table(table(
        vec![row(vec![spanning(2, 2), cell("a")]), row(vec![cell("b")])],
        0,
    ));
    assert_eq!(check_grid(&xml), 3);
    assert_eq!(
        xml.all("w:gridSpan")
            .iter()
            .map(|s| s.val())
            .collect::<Vec<_>>(),
        ["2", "2"]
    );
}

#[test]
fn fixed_widths_stay_positive_and_sum_to_the_table_width() {
    let mut input = table(vec![row(vec![spanning(3, 1)])], 3);
    input.grid = Grid::Widths(vec![Twips::MAX, Twips::MIN, Twips::MAX]);
    let xml = first_table(input);
    let widths = xml
        .all("w:gridCol")
        .iter()
        .map(|c| c.attribute("w:w").parse::<u32>().unwrap())
        .collect::<Vec<_>>();
    assert!(widths.iter().all(|&w| w > 0), "{widths:?}");
    assert_eq!(widths.iter().sum::<u32>(), Twips::MAX.get());
    assert_eq!(
        xml.at("w:tblPr/w:tblW").attribute("w:w"),
        xml.all("w:tcW")[0].attribute("w:w")
    );
}

#[test]
fn deep_tables_in_a_header_return_an_error() {
    let mut block = body("text");
    for _ in 0..80 {
        block = Block::Table(table(vec![row(vec![Cell::new(vec![block])])], 1));
    }
    let mut input = scene(vec![]);
    input.sections[0].props.headers.default = Some(vec![block]);
    let Route::Scene(job) = route(WriteMode::NativeScene, Some(&input), false) else {
        unreachable!()
    };
    assert!(matches!(
        job.write(&EmitOptions::default()),
        Err(EmitError::NestedTooDeep { .. })
    ));
}

#[test]
fn list_overrides_use_the_same_range_as_list_definitions() {
    let mut doc = sample();
    doc.lists[0].starts.insert(ListLevel::MIN, u32::MAX);
    let numbering = part(&doc, "word/numbering.xml");
    assert_eq!(numbering.all("w:startOverride")[0].val(), "2147483647");
}
