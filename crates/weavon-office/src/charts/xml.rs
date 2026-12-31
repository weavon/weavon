use std::fmt::Write as _;

use weavon_archive::zip::{ArchiveError, ArchiveWriter};
use weavon_core::locator::{Cell, ColNo, RowNo};

use super::model::{ChartError, ChartFrame, ChartGrouping, ChartKind, ChartSpec, LegendPosition};
use crate::edit::CellValue;
use crate::edit::markup::{attr, number, text};
use crate::gather::Gather as _;

pub(crate) const CHART_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
pub(crate) const DRAWING_TYPE: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
pub(crate) const WORKBOOK_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub(crate) const REL_NS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const SHEET_DRAWING_NS: &str =
    "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";

/// The two axis ids. A chart part needs two distinct ids that are not zero.
const X_AXIS: u32 = 500_000_001;
const Y_AXIS: u32 = 500_000_002;
const ANCHOR_COLS: u32 = 8;
const ANCHOR_ROWS: u32 = 15;

pub(crate) fn top_left() -> Option<Cell> {
    Some(Cell {
        col: ColNo::new(1)?,
        row: RowNo::new(1)?,
    })
}

pub(crate) fn rel_type(kind: &str) -> String {
    weavon_ast::join_text!(REL_NS, "/", kind)
}

/// A formula names a sheet without quotes only when the name cannot read
/// as a cell, as an R1C1 reference, or as the boolean `TRUE` or `FALSE`.
#[cold]
#[inline(never)]
pub(crate) fn sheet_ref(name: &str) -> String {
    let mut chars = name.chars();
    let plain = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
        && !is_cell_like(name)
        && !is_r1c1_like(name)
        && !name.eq_ignore_ascii_case("true")
        && !name.eq_ignore_ascii_case("false");
    if plain {
        name.to_owned()
    } else {
        weavon_ast::join_text!("'", name.replace('\'', "''"), "'")
    }
}

fn is_cell_like(name: &str) -> bool {
    let letters = name.len()
        - name
            .trim_start_matches(|ch: char| ch.is_ascii_alphabetic())
            .len();
    let digits = name.get(letters..).unwrap_or_default();
    (1..=3).contains(&letters) && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

#[cold]
#[inline(never)]
fn is_r1c1_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let part = |text: &str, letter: char| -> Option<usize> {
        let rest = text.strip_prefix(letter)?;
        Some(
            rest.len()
                - rest
                    .trim_start_matches(|ch: char| ch.is_ascii_digit())
                    .len()
                + 1,
        )
    };
    let all = |text: &str, used: usize| text.len() == used;
    match (part(&lower, 'r'), part(&lower, 'c')) {
        (Some(row), _) => {
            let rest = lower.get(row..).unwrap_or_default();
            all(&lower, row) || part(rest, 'c').is_some_and(|col| all(rest, col))
        }
        (None, Some(col)) => all(&lower, col),
        (None, None) => false,
    }
}

struct Refs {
    name: String,
    category: String,
    x: String,
    values: String,
}

pub(crate) struct Placed {
    pub(crate) from: Cell,
    pub(crate) to: Cell,
    refs: Vec<Refs>,
}

impl Placed {
    pub(crate) fn anchor(&self) -> (u32, u32) {
        let col = (u32::from(self.to.col.get()) + 1).min(u32::from(ColNo::MAX) - 1 - ANCHOR_COLS);
        let row = (self.from.row.get() - 1).min(RowNo::MAX - 1 - ANCHOR_ROWS);
        (col, row)
    }
}

#[cold]
#[inline(never)]
pub(crate) fn place(spec: &ChartSpec, sheet: &str, at: Cell) -> Result<Placed, ChartError> {
    let (rows, cols) = spec.table_size();
    let (c0, r0) = (usize::from(at.col.get()), at.row.get() as usize);
    let last_col = u16::try_from(c0 + cols - 1).ok().and_then(ColNo::new);
    let last_row = u32::try_from(r0 + rows - 1).ok().and_then(RowNo::new);
    let (Some(col), Some(row)) = (last_col, last_row) else {
        return Err(chart_err!(
            InvalidValue,
            "The data table has {} rows of {} cells, so it does not fit on the sheet at {}",
            rows,
            cols,
            at
        ));
    };
    let layout = if spec.kind.is_categorical() {
        Layout::SharedFirstColumn
    } else {
        Layout::ColumnPairs
    };
    Ok(placed(spec, sheet, at, Cell { col, row }, layout))
}

pub(crate) fn place_columns(spec: &ChartSpec, sheet: &str, from: Cell, to: Cell) -> Placed {
    placed(spec, sheet, from, to, Layout::SharedFirstColumn)
}

#[derive(Clone, Copy)]
enum Layout {
    SharedFirstColumn,
    ColumnPairs,
}

#[cold]
#[inline(never)]
fn placed(spec: &ChartSpec, sheet: &str, from: Cell, to: Cell, layout: Layout) -> Placed {
    let (c0, r0) = (usize::from(from.col.get()), from.row.get() as usize);
    let letters = |offset: usize| {
        u16::try_from(c0 + offset)
            .ok()
            .and_then(ColNo::new)
            .map(|col| col.to_string())
            .unwrap_or_default()
    };
    let sheet = sheet_ref(sheet);
    let span = |col: &str, count: usize| format!("{sheet}!${col}${}:${col}${}", r0 + 1, r0 + count);
    let categorical = spec.kind.is_categorical();
    let refs = spec
        .series
        .iter()
        .enumerate()
        .map(|(idx, series)| {
            let (first, value) = match layout {
                Layout::SharedFirstColumn => (0, idx + 1),
                Layout::ColumnPairs => (2 * idx, 2 * idx + 1),
            };
            let (first, value) = (letters(first), letters(value));
            let count = if categorical {
                spec.categories.len()
            } else {
                series.values.len()
            };
            let first = span(&first, count);
            let (category, x) = if categorical {
                (first, String::new())
            } else {
                (String::new(), first)
            };
            Refs {
                name: format!("{sheet}!${value}${r0}"),
                category,
                x,
                values: span(&value, count),
            }
        })
        .gather();
    Placed { from, to, refs }
}

#[cold]
#[inline(never)]
pub(crate) fn table(spec: &ChartSpec) -> Vec<Vec<CellValue>> {
    let label = |text: &Option<String>| text.clone().map_or(CellValue::Empty, CellValue::Text);
    if spec.kind.is_categorical() {
        let header = std::iter::once(label(&spec.x_title)).chain(
            spec.series
                .iter()
                .map(|series| CellValue::Text(series.name.clone())),
        );
        let body = spec.categories.iter().enumerate().map(|(at, category)| {
            std::iter::once(CellValue::Text(category.clone()))
                .chain(spec.series.iter().map(|series| {
                    series
                        .values
                        .get(at)
                        .map_or(CellValue::Empty, |v| CellValue::Number(*v))
                }))
                .gather()
        });
        return std::iter::once(header.gather()).chain(body).gather();
    }
    let (rows, _) = spec.table_size();
    let x_label = spec.x_title.clone().unwrap_or_else(|| "X".to_owned());
    let mut table = vec![Vec::new(); rows];
    for series in &spec.series {
        let xs = series.x_values.as_deref().unwrap_or_default();
        for (at, line) in table.iter_mut().enumerate() {
            let pair = match at.checked_sub(1) {
                None => [
                    CellValue::Text(x_label.clone()),
                    CellValue::Text(series.name.clone()),
                ],
                Some(point) => match (xs.get(point), series.values.get(point)) {
                    (Some(x), Some(y)) => [CellValue::Number(*x), CellValue::Number(*y)],
                    _ => [CellValue::Empty, CellValue::Empty],
                },
            };
            line.extend(pair);
        }
    }
    table
}

fn rich(out: &mut String, title: &str, vertical: bool) {
    let body = if vertical {
        xml!(r#"<a:bodyPr rot="-5400000" vert="horz"/>"#)
    } else {
        "<a:bodyPr/>"
    };
    fill!(
        out,
        r#"<c:title><c:tx><c:rich>{}<a:lstStyle/><a:p><a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title>"#,
        body,
        text(title)
    );
}

#[cold]
#[inline(never)]
fn str_ref<'a>(out: &mut String, formula: &str, texts: impl ExactSizeIterator<Item = &'a str>) {
    fill!(
        out,
        r#"<c:strRef><c:f>{}</c:f><c:strCache><c:ptCount val="{}"/>"#,
        text(formula),
        texts.len()
    );
    for (idx, value) in texts.enumerate() {
        fill!(
            out,
            r#"<c:pt idx="{}"><c:v>{}</c:v></c:pt>"#,
            idx,
            text(value)
        );
    }
    out.push_str(xml!("</c:strCache></c:strRef>"));
}

#[cold]
#[inline(never)]
fn num_ref(out: &mut String, formula: &str, values: &[f64]) {
    fill!(
        out,
        r#"<c:numRef><c:f>{}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>"#,
        text(formula),
        values.len()
    );
    for (idx, value) in values.iter().enumerate() {
        fill!(
            out,
            r#"<c:pt idx="{}"><c:v>{}</c:v></c:pt>"#,
            idx,
            number(*value)
        );
    }
    out.push_str(xml!("</c:numCache></c:numRef>"));
}

fn rgb(color: [u8; 3]) -> String {
    let [r, g, b] = color;
    format!(r#"<a:srgbClr val="{r:02X}{g:02X}{b:02X}"/>"#)
}

#[cold]
#[inline(never)]
fn series(out: &mut String, spec: &ChartSpec, placed: &Placed) {
    for (idx, (series, refs)) in spec.series.iter().zip(&placed.refs).enumerate() {
        fill!(
            out,
            r#"<c:ser><c:idx val="{}"/><c:order val="{0}"/><c:tx>"#,
            idx
        );
        str_ref(out, &refs.name, std::iter::once(series.name.as_str()));
        out.push_str("</c:tx>");
        let color = series.color_rgb.map(rgb);
        let fill = |out: &mut String| {
            if let Some(color) = &color {
                fill!(out, "<c:spPr><a:solidFill>{}</a:solidFill></c:spPr>", color);
            }
        };
        let categories = |out: &mut String| {
            out.push_str("<c:cat>");
            str_ref(
                out,
                &refs.category,
                spec.categories.iter().map(String::as_str),
            );
            out.push_str(xml!("</c:cat><c:val>"));
            num_ref(out, &refs.values, &series.values);
            out.push_str("</c:val>");
        };
        match spec.kind {
            ChartKind::Bar | ChartKind::Column => {
                fill(out);
                out.push_str(xml!(r#"<c:invertIfNegative val="0"/>"#));
                categories(out);
            }
            ChartKind::Line => {
                if let Some(color) = &color {
                    fill!(
                        out,
                        r#"<c:spPr><a:ln w="28575" cap="rnd"><a:solidFill>{}</a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:spPr><a:solidFill>{0}</a:solidFill><a:ln><a:solidFill>{0}</a:solidFill></a:ln></c:spPr></c:marker>"#,
                        color
                    );
                }
                categories(out);
                out.push_str(xml!(r#"<c:smooth val="0"/>"#));
            }
            ChartKind::Area => {
                fill(out);
                categories(out);
            }
            ChartKind::Pie => categories(out),
            ChartKind::Scatter => {
                out.push_str(xml!(r#"<c:spPr><a:ln w="19050"><a:noFill/></a:ln></c:spPr><c:marker><c:symbol val="circle"/><c:size val="5"/>"#));
                if let Some(color) = &color {
                    fill!(
                        out,
                        "<c:spPr><a:solidFill>{}</a:solidFill><a:ln><a:solidFill>{0}</a:solidFill></a:ln></c:spPr>",
                        color
                    );
                }
                out.push_str(xml!("</c:marker><c:xVal>"));
                num_ref(out, &refs.x, series.x_values.as_deref().unwrap_or_default());
                out.push_str(xml!("</c:xVal><c:yVal>"));
                num_ref(out, &refs.values, &series.values);
                out.push_str(xml!(r#"</c:yVal><c:smooth val="0"/>"#));
            }
        }
        out.push_str("</c:ser>");
    }
}

fn grouping(spec: &ChartSpec) -> &'static str {
    match (spec.grouping, spec.kind) {
        (ChartGrouping::Stacked, _) => "stacked",
        (ChartGrouping::PercentStacked, _) => "percentStacked",
        (_, ChartKind::Bar | ChartKind::Column) => "clustered",
        _ => "standard",
    }
}

fn axis_ids(out: &mut String) {
    out.push_str(xml!(
        r#"<c:axId val="500000001"/><c:axId val="500000002"/>"#
    ));
}

#[cold]
#[inline(never)]
fn plot(out: &mut String, spec: &ChartSpec, placed: &Placed) {
    let group = grouping(spec);
    match spec.kind {
        ChartKind::Bar | ChartKind::Column => {
            let dir = if spec.kind == ChartKind::Bar {
                "bar"
            } else {
                "col"
            };
            fill!(
                out,
                r#"<c:barChart><c:barDir val="{}"/><c:grouping val="{}"/><c:varyColors val="0"/>"#,
                dir,
                group
            );
            series(out, spec, placed);
            out.push_str(xml!(r#"<c:gapWidth val="150"/>"#));
            if spec.grouping.is_stacked() {
                out.push_str(xml!(r#"<c:overlap val="100"/>"#));
            }
            axis_ids(out);
            out.push_str("</c:barChart>");
        }
        ChartKind::Line => {
            fill!(
                out,
                r#"<c:lineChart><c:grouping val="{}"/><c:varyColors val="0"/>"#,
                group
            );
            series(out, spec, placed);
            out.push_str(xml!(r#"<c:marker val="1"/>"#));
            axis_ids(out);
            out.push_str(xml!("</c:lineChart>"));
        }
        ChartKind::Area => {
            fill!(
                out,
                r#"<c:areaChart><c:grouping val="{}"/><c:varyColors val="0"/>"#,
                group
            );
            series(out, spec, placed);
            axis_ids(out);
            out.push_str(xml!("</c:areaChart>"));
        }
        ChartKind::Pie => {
            out.push_str(xml!(r#"<c:pieChart><c:varyColors val="1"/>"#));
            series(out, spec, placed);
            out.push_str(xml!(r#"<c:firstSliceAng val="0"/></c:pieChart>"#));
        }
        ChartKind::Scatter => {
            out.push_str(xml!(
                r#"<c:scatterChart><c:scatterStyle val="lineMarker"/><c:varyColors val="0"/>"#
            ));
            series(out, spec, placed);
            axis_ids(out);
            out.push_str(xml!("</c:scatterChart>"));
        }
    }
}

fn axis_start(out: &mut String, id: u32, position: &str, gridlines: bool, title: Option<&str>) {
    fill!(
        out,
        r#"<c:axId val="{}"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="{}"/>"#,
        id,
        position
    );
    if gridlines {
        out.push_str(xml!("<c:majorGridlines/>"));
    }
    if let Some(title) = title {
        rich(out, title, position == "l");
    }
}

fn category_axis(out: &mut String, position: &str, title: Option<&str>) {
    out.push_str("<c:catAx>");
    axis_start(out, X_AXIS, position, false, title);
    out.push_str(xml!(r#"<c:numFmt formatCode="General" sourceLinked="1"/><c:majorTickMark val="out"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/><c:crossAx val="500000002"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/><c:noMultiLvlLbl val="0"/></c:catAx>"#));
}

struct ValueAxis<'a> {
    id: u32,
    cross: u32,
    position: &'a str,
    gridlines: bool,
    title: Option<&'a str>,
    percent: bool,
    between: &'a str,
}

#[cold]
#[inline(never)]
fn value_axis(out: &mut String, axis: &ValueAxis<'_>) {
    out.push_str("<c:valAx>");
    axis_start(out, axis.id, axis.position, axis.gridlines, axis.title);
    let format = if axis.percent {
        xml!(r#"<c:numFmt formatCode="0%" sourceLinked="0"/>"#)
    } else {
        xml!(r#"<c:numFmt formatCode="General" sourceLinked="1"/>"#)
    };
    fill!(
        out,
        r#"{}<c:majorTickMark val="out"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/><c:crossAx val="{}"/><c:crosses val="autoZero"/><c:crossBetween val="{}"/></c:valAx>"#,
        format,
        axis.cross,
        axis.between
    );
}

#[cold]
#[inline(never)]
fn axes(out: &mut String, spec: &ChartSpec) {
    let (x_title, y_title) = (spec.x_title.as_deref(), spec.y_title.as_deref());
    let percent = spec.grouping == ChartGrouping::PercentStacked;
    let values = |position, between| ValueAxis {
        id: Y_AXIS,
        cross: X_AXIS,
        position,
        gridlines: true,
        title: y_title,
        percent,
        between,
    };
    match spec.kind {
        ChartKind::Pie => {}
        ChartKind::Bar => {
            category_axis(out, "l", x_title);
            value_axis(out, &values("b", "between"));
        }
        ChartKind::Column | ChartKind::Line => {
            category_axis(out, "b", x_title);
            value_axis(out, &values("l", "between"));
        }
        ChartKind::Area => {
            category_axis(out, "b", x_title);
            value_axis(out, &values("l", "midCat"));
        }
        ChartKind::Scatter => {
            value_axis(
                out,
                &ValueAxis {
                    id: X_AXIS,
                    cross: Y_AXIS,
                    position: "b",
                    gridlines: false,
                    title: x_title,
                    percent: false,
                    between: "midCat",
                },
            );
            value_axis(out, &values("l", "midCat"));
        }
    }
}

#[cold]
#[inline(never)]
pub(crate) fn chart_space(spec: &ChartSpec, placed: &Placed, workbook_rel: Option<&str>) -> String {
    let mut out = xml!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><c:date1904 val="0"/><c:roundedCorners val="0"/><c:chart>"#).to_owned();
    if let Some(title) = &spec.title {
        rich(&mut out, title, false);
    }
    let deleted = u8::from(spec.title.is_none());
    fill!(
        &mut out,
        r#"<c:autoTitleDeleted val="{}"/><c:plotArea><c:layout/>"#,
        deleted
    );
    plot(&mut out, spec, placed);
    axes(&mut out, spec);
    out.push_str("</c:plotArea>");
    let position = match spec.legend {
        LegendPosition::None => None,
        LegendPosition::Right => Some("r"),
        LegendPosition::Bottom => Some("b"),
        LegendPosition::Top => Some("t"),
        LegendPosition::Left => Some("l"),
    };
    if let Some(position) = position {
        fill!(
            &mut out,
            r#"<c:legend><c:legendPos val="{}"/><c:overlay val="0"/></c:legend>"#,
            position
        );
    }
    out.push_str(xml!(
        r#"<c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart>"#
    ));
    if let Some(id) = workbook_rel {
        fill!(
            &mut out,
            r#"<c:externalData r:id="{}"><c:autoUpdate val="0"/></c:externalData>"#,
            attr(id)
        );
    }
    out.push_str(xml!("</c:chartSpace>"));
    out
}

fn chart_reference(rel_id: &str) -> String {
    filled!(
        r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="{}"/></a:graphicData></a:graphic>"#,
        attr(rel_id)
    )
}

pub(crate) fn anchor(prefix: &str, (col, row): (u32, u32), id: u32, rel_id: &str) -> String {
    let (to_col, to_row) = (col + ANCHOR_COLS, row + ANCHOR_ROWS);
    filled!(
        r#"<{}twoCellAnchor xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><{0}from><{0}col>{}</{0}col><{0}colOff>0</{0}colOff><{0}row>{}</{0}row><{0}rowOff>0</{0}rowOff></{0}from><{0}to><{0}col>{}</{0}col><{0}colOff>0</{0}colOff><{0}row>{}</{0}row><{0}rowOff>0</{0}rowOff></{0}to><{0}graphicFrame macro=""><{0}nvGraphicFramePr><{0}cNvPr id="{}" name="Chart {}"/><{0}cNvGraphicFramePr/></{0}nvGraphicFramePr><{0}xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></{0}xfrm>{}</{0}graphicFrame><{0}clientData/></{0}twoCellAnchor>"#,
        prefix,
        col,
        row,
        to_col,
        to_row,
        id,
        id,
        chart_reference(rel_id)
    )
}

pub(crate) fn drawing(at: (u32, u32), id: u32, rel_id: &str) -> String {
    filled!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">{}</xdr:wsDr>"#,
        anchor("xdr:", at, id, rel_id)
    )
}

pub(crate) fn graphic_frame(prefix: &str, id: u32, frame: ChartFrame, rel_id: &str) -> String {
    filled!(
        r#"<{}graphicFrame xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><{0}nvGraphicFramePr><{0}cNvPr id="{}" name="Chart {}"/><{0}cNvGraphicFramePr/><{0}nvPr/></{0}nvGraphicFramePr><{0}xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></{0}xfrm>{}</{0}graphicFrame>"#,
        prefix,
        id,
        id,
        frame.x,
        frame.y,
        frame.width,
        frame.height,
        chart_reference(rel_id)
    )
}

pub(crate) fn rels(list: &[(&str, &str, &str)]) -> String {
    let mut out = xml!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#).to_owned();
    for (id, kind, target) in list {
        fill!(
            &mut out,
            r#"<Relationship Id="{}" Type="{}" Target="{}"/>"#,
            attr(id),
            attr(kind),
            attr(target)
        );
    }
    out.push_str(xml!("</Relationships>"));
    out
}

fn cell_name(col: usize, row: usize) -> String {
    let col = u16::try_from(col)
        .ok()
        .and_then(ColNo::new)
        .map(|col| col.to_string())
        .unwrap_or_default();
    weavon_ast::join_text!(col, row)
}

#[cold]
#[inline(never)]
fn worksheet(rows: &[Vec<CellValue>]) -> String {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let dimension = if rows.is_empty() || width == 0 {
        "A1".to_owned()
    } else {
        weavon_ast::join_text!("A1:", cell_name(width, rows.len()))
    };
    let mut data = String::new();
    for (idx, row) in rows.iter().enumerate() {
        let number_of_row = idx + 1;
        let _ = write!(data, r#"<row r="{number_of_row}">"#);
        for (col, value) in row.iter().enumerate() {
            let name = cell_name(col + 1, number_of_row);
            match value {
                CellValue::Text(value) => {
                    fill!(
                        &mut data,
                        r#"<c r="{}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
                        name,
                        text(value)
                    );
                }
                CellValue::Number(value) => {
                    fill!(
                        &mut data,
                        r#"<c r="{}"><v>{}</v></c>"#,
                        name,
                        number(*value)
                    );
                }
                _ => {}
            }
        }
        data.push_str("</row>");
    }
    filled!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="{}"/><sheetData>{}</sheetData><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>"#,
        dimension,
        data
    )
}

#[cold]
#[inline(never)]
pub(crate) fn workbook(sheet: &str, rows: &[Vec<CellValue>]) -> Result<Vec<u8>, ArchiveError> {
    let types = xml!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#).to_owned();
    let book = filled!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><bookViews><workbookView/></bookViews><sheets><sheet name="{}" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        attr(sheet)
    );
    let entries = [
        ("[Content_Types].xml", types),
        (
            "_rels/.rels",
            rels(&[("rId1", &rel_type("officeDocument"), "xl/workbook.xml")]),
        ),
        ("xl/workbook.xml", book),
        (
            "xl/_rels/workbook.xml.rels",
            rels(&[
                ("rId1", &rel_type("worksheet"), "worksheets/sheet1.xml"),
                ("rId2", &rel_type("styles"), "styles.xml"),
            ]),
        ),
        ("xl/worksheets/sheet1.xml", worksheet(rows)),
        (
            "xl/styles.xml",
            xml!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#).to_owned(),
        ),
    ];
    let mut writer = ArchiveWriter::new();
    for (name, content) in &entries {
        writer.write_deflated(name, content.as_bytes())?;
    }
    writer.finish()
}
