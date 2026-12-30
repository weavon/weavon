//! The `table` request, with one `row` line for each row and one `cell` line for each cell,
//! up to an `end` line.

use weavon_office_layout_rules::table_layout::{
    CellSpec, ContentWidth, FloatingPlace, PreferredWidth, RowSpec, Sides, TableAlignment,
    TableLayout, TableSpec,
};
use weavon_office_layout_rules::units::Twips;

use super::args::{compat_mode, int, twips, width};

struct Row {
    before: (usize, PreferredWidth),
    after: (usize, PreferredWidth),
    cells: Vec<CellSpec>,
}

/// `table id mode layout width indent alignment spacing available grid right-to-left place nested`.
/// The place is `-` for a table in the text, else the offset or the alignment of a floating
/// table. The answer has the left edge, the column widths, the content widths, and
/// `row,cell,left,right,text left,text right` for each cell.
pub(crate) fn table<'a>(fields: &[&str], lines: &mut impl Iterator<Item = &'a str>) -> String {
    let mut rows: Vec<Row> = Vec::new();
    for line in lines.take_while(|line| *line != "end") {
        let f: Vec<&str> = line.split('\t').collect();
        let count = |index| usize::try_from(int(f.get(index))).unwrap_or(0);
        if f.first() == Some(&"row") {
            rows.push(Row {
                before: (count(1), width(f.get(2))),
                after: (count(3), width(f.get(4))),
                cells: Vec::new(),
            });
        } else if let Some(row) = rows.last_mut() {
            row.cells.push(CellSpec {
                span: count(1),
                width: width(f.get(2)),
                margins: Sides {
                    left: twips(f.get(3)),
                    right: twips(f.get(4)),
                },
                borders: Sides {
                    left: int(f.get(5)),
                    right: int(f.get(6)),
                },
                content: ContentWidth {
                    min: Twips(int(f.get(7))),
                    max: Twips(int(f.get(8))),
                },
                no_wrap: int(f.get(9)) == 1,
                continues_merge: int(f.get(10)) == 1,
            });
        }
    }
    let specs: Vec<RowSpec> = rows
        .iter()
        .map(|row| RowSpec {
            skipped_before: row.before.0,
            width_before: row.before.1,
            skipped_after: row.after.0,
            width_after: row.after.1,
            cells: &row.cells,
        })
        .collect();
    let grid: Vec<Twips> = fields
        .get(9)
        .into_iter()
        .flat_map(|list| list.split(','))
        .filter_map(|text| text.parse().ok().map(Twips))
        .collect();
    let table = TableSpec {
        mode: compat_mode(fields.get(2)),
        layout: if fields.get(3) == Some(&"fixed") {
            TableLayout::Fixed
        } else {
            TableLayout::Autofit
        },
        width: width(fields.get(4)),
        indent: twips(fields.get(5)),
        alignment: alignment(fields.get(6)).unwrap_or_default(),
        right_to_left: fields.get(10) == Some(&"1"),
        cell_spacing: Twips(int(fields.get(7))),
        grid: &grid,
        rows: &specs,
    };
    let available = Twips(int(fields.get(8)));
    let widths = table.column_widths(available);
    let width = widths.iter().copied().sum();
    let place = alignment(fields.get(11))
        .map(FloatingPlace::Align)
        .or_else(|| twips(fields.get(11)).map(FloatingPlace::Offset));
    let left = if fields.get(12) == Some(&"nested") {
        table.nested_left_edge(available, width, place)
    } else {
        match place {
            Some(place) => table.floating_edge(available, width, place),
            None => table.left_edge(available, width),
        }
    };
    let content = table.content_width();
    let list: Vec<String> = widths.iter().map(|width| width.0.to_string()).collect();
    let mut answer = format!(
        "{}\t{}\t{}\t{},{}",
        fields.get(1).unwrap_or(&""),
        left.0,
        list.join(","),
        content.min.0,
        content.max.0
    );
    for (r, row) in specs.iter().enumerate() {
        for (c, frame) in table.cell_frames(row, &widths, left).enumerate() {
            let edges = [frame.left, frame.right, frame.text_left, frame.text_right];
            let edges: Vec<String> = edges.iter().map(|edge| edge.0.to_string()).collect();
            answer.push_str(&format!("\t{r},{c},{}", edges.join(",")));
        }
    }
    answer
}

fn alignment(field: Option<&&str>) -> Option<TableAlignment> {
    match *field? {
        "left" | "start" => Some(TableAlignment::Start),
        "center" => Some(TableAlignment::Center),
        "right" | "end" => Some(TableAlignment::End),
        _ => None,
    }
}
