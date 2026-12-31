use std::borrow::Cow;

use weavon_archive::xml::{XmlBudget, XmlElement, decode_utf8};

use super::stream::{NeedsTree, Stream};
use super::*;
use crate::package::PartXml;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CellKind {
    Number,
    Shared,
    Inline,
    Bool,
    Formula,
    Error,
    Other,
}

impl CellKind {
    fn of(name: Option<&str>) -> Self {
        match name {
            None | Some("n") => Self::Number,
            Some("s") => Self::Shared,
            Some("inlineStr") => Self::Inline,
            Some("b") => Self::Bool,
            Some("str") => Self::Formula,
            Some("e") => Self::Error,
            Some(_) => Self::Other,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FormulaKind {
    Normal,
    Shared,
    Array,
    DataTable,
    Other,
}

impl FormulaKind {
    fn of(name: Option<&str>) -> Self {
        match name {
            None | Some("normal") => Self::Normal,
            Some("shared") => Self::Shared,
            Some("array") => Self::Array,
            Some("dataTable") => Self::DataTable,
            Some(_) => Self::Other,
        }
    }
}

pub(super) struct CellFormula<'a> {
    pub(super) text: Cow<'a, str>,
    pub(super) kind: FormulaKind,
    pub(super) shared_index: Option<u32>,
    pub(super) range_ref: Option<Cow<'a, str>>,
    pub(super) r1: Option<Cow<'a, str>>,
    pub(super) r2: Option<Cow<'a, str>>,
    pub(super) dt2d: bool,
    pub(super) dtr: bool,
}

pub(super) struct SheetCell<'a> {
    pub(super) place: CellPos,
    pub(super) kind: CellKind,
    pub(super) style: Option<usize>,
    pub(super) value: Cow<'a, str>,
    pub(super) has_value: bool,
    pub(super) formula: Option<Box<CellFormula<'a>>>,
    pub(super) item: Option<Box<StringItem<'a>>>,
}

/// A string item is `si` in the shared strings, or `is` in an inline string
/// cell. It ignores the phonetic runs `rPh`.
#[derive(Default)]
pub(super) struct StringItem<'a> {
    pub(super) plain: Option<Cow<'a, str>>,
    pub(super) runs: Vec<TextRun<'a>>,
}

pub(super) struct TextRun<'a> {
    pub(super) text: Cow<'a, str>,
    pub(super) struck: bool,
}

impl StringItem<'_> {
    pub(super) fn text(&self) -> String {
        match &self.plain {
            Some(text) => text.clone().into_owned(),
            None => self.runs.iter().map(|run| &*run.text).collect(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        match &self.plain {
            Some(text) => text.is_empty(),
            None => self.runs.iter().all(|run| run.text.is_empty()),
        }
    }
}

fn next_row_num(explicit: Option<&str>, last_row: &mut usize) -> Option<usize> {
    let num = match explicit {
        Some(raw) => weavon_data::parse_u32(raw.trim())? as usize,
        None => last_row.checked_add(1)?,
    };
    (num > 0 && num <= calc::MAX_ROW).then(|| {
        *last_row = num;
        num
    })
}

#[cold]
#[inline(never)]
pub(super) fn read_sheet<'a>(
    book: &Book<'_>,
    bytes: &'a [u8],
    keep_rows: bool,
) -> Result<(PartXml, Option<Vec<SheetCell<'a>>>)> {
    let ns = &book.ns;
    let native = book.native;
    let place = |reference: &str| coordinate_in(reference, native);
    if !keep_rows
        && let Some((part, cells)) =
            plain_part(&book.package.xml_budget, bytes, "sheetData", 1, |stream| {
                plain_rows(stream, native, place)
            })
    {
        let has_data = part.root.child(ns, "sheetData").is_some();
        return Ok((part, has_data.then_some(cells)));
    }
    let part = book.package.parse(bytes)?;
    let Some(data) = part.root.child(ns, "sheetData") else {
        return Ok((part, None));
    };
    let mut cells = Vec::new();
    let mut last_row = 0usize;
    for row in data.children_ns(ns, "row") {
        let row_num = if native {
            let Some(num) = next_row_num(row.attr_unqualified("r"), &mut last_row) else {
                continue;
            };
            num
        } else {
            0
        };
        let mut col_num = 0usize;
        for cell in row.children_ns(ns, "c") {
            match cell.attr_unqualified("r") {
                Some(raw) => {
                    if let Some(pos) = place(raw) {
                        col_num = pos.1;
                        cells.push(tree_cell(cell, ns, pos));
                    }
                }
                None if native => {
                    let next_col = col_num.saturating_add(1);
                    if next_col <= calc::MAX_COL {
                        col_num = next_col;
                        let parsed = tree_cell(cell, ns, (row_num, col_num));
                        if parsed.has_value || parsed.formula.is_some() || parsed.item.is_some() {
                            cells.push(parsed);
                        }
                    }
                }
                None => {}
            }
        }
    }
    Ok((part, Some(cells)))
}

#[cold]
#[inline(never)]
pub(super) fn read_strings<T>(
    package: &Package<'_>,
    bytes: &[u8],
    ns: &str,
    keep_tree: bool,
    each: impl Fn(StringItem<'_>) -> T,
) -> Result<(PartXml, Vec<T>)> {
    let read = |stream: &mut Stream<'_>| {
        let mut items = Vec::new();
        while let Some(name) = stream.next_child()? {
            if name == "si" {
                items.push(each(plain_item(stream)?));
            } else {
                stream.skip()?;
            }
        }
        Ok(items)
    };
    if !keep_tree
        && let Some((part, mut items)) = plain_part(&package.xml_budget, bytes, "sst", 0, read)
    {
        if part.root.name.ns.as_deref() != Some(ns) {
            items.clear();
        }
        return Ok((part, items));
    }
    let part = package.parse(bytes)?;
    let mut items = Vec::new();
    for item in part.root.children_ns(ns, "si") {
        items.push(each(tree_item(item, ns)));
    }
    Ok((part, items))
}

fn plain_part<'a, T>(
    budget: &XmlBudget,
    bytes: &'a [u8],
    container: &'static str,
    depth: usize,
    read: impl FnOnce(&mut Stream<'a>) -> std::result::Result<T, NeedsTree>,
) -> Option<(PartXml, T)> {
    if weavon_archive::xml::encoding::needs_transcoding(bytes) {
        return None;
    }
    let mut stream = Stream::open(decode_utf8(bytes).ok()?, container, budget)?;
    let content = read(&mut stream).ok()?;
    Some((stream.finish(container, depth)?, content))
}

#[cold]
#[inline(never)]
fn plain_rows<'a>(
    stream: &mut Stream<'a>,
    native: bool,
    place: impl Fn(&str) -> Option<CellPos>,
) -> std::result::Result<Vec<SheetCell<'a>>, NeedsTree> {
    let mut cells = Vec::new();
    let mut last_row = 0usize;
    while let Some(name) = stream.next_child()? {
        if name != "row" {
            stream.skip()?;
            continue;
        }
        let row_num = if native {
            let Some(num) = next_row_num(stream.attr("r"), &mut last_row) else {
                stream.skip()?;
                continue;
            };
            num
        } else {
            0
        };
        let mut col_num = 0usize;
        while let Some(name) = stream.next_child()? {
            if name != "c" {
                stream.skip()?;
                continue;
            }
            match stream.attr("r") {
                Some(raw) => {
                    if let Some(pos) = place(raw) {
                        col_num = pos.1;
                        cells.push(plain_cell(stream, pos)?);
                    } else {
                        stream.skip()?;
                    }
                }
                None if native => {
                    let next_col = col_num.saturating_add(1);
                    if next_col <= calc::MAX_COL {
                        col_num = next_col;
                        let parsed = plain_cell(stream, (row_num, col_num))?;
                        if parsed.has_value || parsed.formula.is_some() || parsed.item.is_some() {
                            cells.push(parsed);
                        }
                    } else {
                        stream.skip()?;
                    }
                }
                None => stream.skip()?,
            }
        }
    }
    Ok(cells)
}

#[cold]
#[inline(never)]
fn plain_cell<'a>(
    stream: &mut Stream<'a>,
    place: CellPos,
) -> std::result::Result<SheetCell<'a>, NeedsTree> {
    let kind = CellKind::of(stream.attr("t"));
    let style = stream.attr("s").and_then(weavon_data::parse_usize);
    let mut value = None;
    let mut formula = None;
    let mut item = None;
    while let Some(name) = stream.next_child()? {
        match name {
            "v" if value.is_none() => value = Some(stream.text()?),
            "f" if formula.is_none() => {
                let f_kind = FormulaKind::of(stream.attr("t"));
                let shared_index = stream.attr("si").and_then(weavon_data::parse_u32);
                let range_ref = stream.attr("ref").map(Cow::Borrowed);
                let (r1, r2, dt2d, dtr) = if f_kind == FormulaKind::DataTable {
                    (
                        stream.attr("r1").map(Cow::Borrowed),
                        stream.attr("r2").map(Cow::Borrowed),
                        stream
                            .attr("dt2D")
                            .is_some_and(|v| parse_excel_bool(v) == Some(true)),
                        stream
                            .attr("dtr")
                            .is_some_and(|v| parse_excel_bool(v) == Some(true)),
                    )
                } else {
                    (None, None, false, false)
                };
                let text = stream.text()?;
                formula = Some(Box::new(CellFormula {
                    text,
                    kind: f_kind,
                    shared_index,
                    range_ref,
                    r1,
                    r2,
                    dt2d,
                    dtr,
                }));
            }
            "is" if kind == CellKind::Inline && item.is_none() => {
                item = Some(Box::new(plain_item(stream)?));
            }
            _ => stream.skip()?,
        }
    }
    let has_value = value.is_some();
    Ok(SheetCell {
        place,
        kind,
        style,
        value: value.unwrap_or_default(),
        has_value,
        formula,
        item,
    })
}

#[cold]
#[inline(never)]
fn plain_item<'a>(stream: &mut Stream<'a>) -> std::result::Result<StringItem<'a>, NeedsTree> {
    let mut item = StringItem::default();
    while let Some(name) = stream.next_child()? {
        match name {
            "t" if item.plain.is_none() => item.plain = Some(stream.text()?),
            "r" => {
                let mut text = None;
                let mut struck = None;
                while let Some(name) = stream.next_child()? {
                    match name {
                        "t" if text.is_none() => text = Some(stream.text()?),
                        "rPr" if struck.is_none() => struck = Some(plain_strike(stream)?),
                        _ => stream.skip()?,
                    }
                }
                item.runs.push(TextRun {
                    text: text.unwrap_or_default(),
                    struck: struck.unwrap_or_default(),
                });
            }
            _ => stream.skip()?,
        }
    }
    Ok(item)
}

fn plain_strike(stream: &mut Stream<'_>) -> std::result::Result<bool, NeedsTree> {
    let mut struck = None;
    while let Some(name) = stream.next_child()? {
        if name == "strike" && struck.is_none() {
            struck = Some(is_struck(stream.attr("val")));
        }
        stream.skip()?;
    }
    Ok(struck.unwrap_or_default())
}

fn is_struck(value: Option<&str>) -> bool {
    value.is_none_or(|value| parse_excel_bool(value) == Some(true))
}

#[cold]
#[inline(never)]
fn tree_cell(cell: &XmlElement, ns: &str, place: CellPos) -> SheetCell<'static> {
    let kind = CellKind::of(cell.attr_unqualified("t"));
    let value = child_text(cell, ns, "v");
    let formula = cell.child(ns, "f").map(|f| {
        let kind = FormulaKind::of(f.attr_unqualified("t"));
        let (r1, r2, dt2d, dtr) = if kind == FormulaKind::DataTable {
            (
                f.attr_unqualified("r1").map(|s| Cow::Owned(s.to_owned())),
                f.attr_unqualified("r2").map(|s| Cow::Owned(s.to_owned())),
                f.attr_unqualified("dt2D")
                    .is_some_and(|v| parse_excel_bool(v) == Some(true)),
                f.attr_unqualified("dtr")
                    .is_some_and(|v| parse_excel_bool(v) == Some(true)),
            )
        } else {
            (None, None, false, false)
        };
        Box::new(CellFormula {
            text: Cow::Owned(f.text().into_string()),
            kind,
            shared_index: f.attr_unqualified("si").and_then(weavon_data::parse_u32),
            range_ref: f.attr_unqualified("ref").map(|r| Cow::Owned(r.to_owned())),
            r1,
            r2,
            dt2d,
            dtr,
        })
    });
    SheetCell {
        place,
        kind,
        style: index(cell, "s"),
        has_value: value.is_some(),
        value: value.unwrap_or_default(),
        formula,
        item: cell
            .child(ns, "is")
            .filter(|_| kind == CellKind::Inline)
            .map(|item| Box::new(tree_item(item, ns))),
    }
}

#[cold]
#[inline(never)]
fn tree_item(item: &XmlElement, ns: &str) -> StringItem<'static> {
    let mut runs = Vec::new();
    for run in item.children_ns(ns, "r") {
        runs.push(TextRun {
            text: child_text(run, ns, "t").unwrap_or_default(),
            struck: run
                .child(ns, "rPr")
                .and_then(|props| props.child(ns, "strike"))
                .is_some_and(|strike| is_struck(strike.attr_unqualified("val"))),
        });
    }
    StringItem {
        plain: child_text(item, ns, "t"),
        runs,
    }
}

fn child_text(element: &XmlElement, ns: &str, name: &str) -> Option<Cow<'static, str>> {
    element
        .child(ns, name)
        .map(|child| Cow::Owned(child.text().into_string()))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{S, build_workbook, read_xlsx_table};
    use super::*;

    const ROWS: &str = r#"
<row r="2"><c r="B2" t="str" s='0'><f>A &amp; B</f><v>One &lt; two</v></c><c r="D2"><v>0.10</v></c><c/></row>
<row r="3" x:d="1"><c r="B3" t="b"><v>1</v><v>0</v></c><c r="C3" t="inlineStr"><is><r><rPr><strike/></rPr><t xml:space="preserve">Old </t></r><r><t>new</t></r><rPh><t>no</t></rPh></is></c></row>
<row><c r="B3" t="e"><v>#N/A</v></c><other r="Z9"/>text</row>"#;

    fn workbook(rows: &str) -> Vec<u8> {
        build_workbook(&format!(
            r#"<worksheet xmlns="{S}" xmlns:x="urn:x"><sheetData>{rows}</sheetData></worksheet>"#
        ))
    }

    fn read(rows: &str, max_xml_memory: u64) -> std::result::Result<String, String> {
        let mut context = Context::pure().with_compat(weavon_core::CompatMode::Native);
        let limits = context.conversion_limits();
        context.set_conversion_limits(limits.with_max_xml_memory(max_xml_memory));
        read_xlsx_table(&workbook(rows), &mut context)
            .map(|table| format!("{table:?}"))
            .map_err(|error| error.to_string())
    }

    #[test]
    fn each_form_of_the_same_rows_gives_the_same_table_and_uses_the_same_memory() {
        let tree_rows = ROWS.replacen("</row>", "</row >", 1);
        let expected = read(&tree_rows, u64::MAX).unwrap();
        for part in ["One", "0.1", "#N/A", "Strikeout", "new"] {
            assert!(expected.contains(part), "{part} is not in {expected}");
        }
        assert_eq!(read(ROWS, u64::MAX).unwrap(), expected);

        let (mut refused, mut enough) = (0, 1 << 20);
        while enough - refused > 1 {
            let limit = refused + (enough - refused) / 2;
            if read(&tree_rows, limit).is_ok() {
                enough = limit;
            } else {
                refused = limit;
            }
        }
        assert_eq!(read(ROWS, enough).unwrap(), expected);
        assert_eq!(read(ROWS, refused), read(&tree_rows, refused));
        assert!(read(ROWS, refused).is_err());
    }

    #[test]
    fn invalid_xml_in_a_row_is_an_error() {
        for row in [
            r#"<row><c r="A1"><v>1</c></row>"#,
            r#"<row><c r="A1" r="A2"><v>1</v></c></row>"#,
            r#"<row><c r="A1" q:t="s"><v>1</v></c></row>"#,
            r#"<row><c r="A1"><v>&none;</v></c></row>"#,
            r#"<row><c r=A1><v>1</v></c></row>"#,
            r#"<row></row></sheetData><sheetData>"#,
            "<row>",
        ] {
            let result = read(row, u64::MAX);
            let same = read(&format!("<row ></row ><!-- -->{row}"), u64::MAX);
            assert_eq!(result.is_err(), same.is_err(), "{row}");
        }
        assert!(read(r#"<row><c r="A1"><v>1</c></row>"#, u64::MAX).is_err());
    }

    #[test]
    fn native_mode_skips_out_of_bounds_explicit_refs_and_resolves_omitted_refs() {
        let rows = r#"<row r="1"><c r="A1"><v>2</v></c><c><v>5</v></c></row><row r="4"><c r="XFE4"><v>9</v></c><c r="B4"><v>7</v></c></row>"#;
        let bytes = workbook(rows);
        let ctx = Context::pure().with_compat(weavon_core::CompatMode::Native);
        let sheets = sheet_cells(&bytes, &ctx).unwrap();
        let shown: Vec<String> = sheets[0]
            .1
            .iter()
            .map(|(cell, text)| format!("{},{} {text}", cell.row.get(), cell.col.get()))
            .collect();
        assert_eq!(shown, ["1,1 2", "1,2 5", "4,2 7"]);
    }

    #[test]
    fn native_mode_skips_invalid_explicit_refs_without_advancing_cursor() {
        for bad in [
            r#"<c r="XFE1"><v>99</v></c>"#,
            r#"<c r="A0"><v>99</v></c>"#,
            r#"<c r="BAD"><v>99</v></c>"#,
            r#"<c r="XFE1"><v>99</v></c><c r="A0"><v>99</v></c><c r="BAD"><v>99</v></c>"#,
        ] {
            let rows = format!(
                r#"<row r="1"><c r="A1"><v>2</v></c>{bad}<c><v>5</v></c><c r="C1"><f>A1+B1</f><v>7</v></c></row>"#
            );
            let bytes = workbook(&rows);
            let ctx = Context::pure().with_compat(weavon_core::CompatMode::Native);
            let sheets = sheet_cells(&bytes, &ctx).unwrap();
            let shown: Vec<String> = sheets[0]
                .1
                .iter()
                .map(|(cell, text)| format!("{},{} {text}", cell.row.get(), cell.col.get()))
                .collect();
            assert_eq!(shown, ["1,1 2", "1,2 5", "1,3 7"], "{bad}");
        }
    }

    #[test]
    fn native_mode_skips_invalid_explicit_rows_without_corrupting_cursor() {
        let ctx = Context::pure().with_compat(weavon_core::CompatMode::Native);
        for bad in ["0", "1048577", "-1", "BAD", "18446744073709551616"] {
            for malformed_row in [
                format!(r#"<row r="{bad}"/>"#),
                format!(r#"<row r="{bad}"><c><v>99</v></c></row>"#),
                format!(r#"<row r="{bad}"><c r="A1"><v>99</v></c></row>"#),
            ] {
                let stream_rows = format!(
                    r#"<row r="1"><c r="A1"><v>2</v></c></row>{malformed_row}<row><c><v>5</v></c></row>"#
                );
                let tree_rows = stream_rows.replacen("</row>", "</row >", 1);
                for (label, rows) in [("stream", stream_rows), ("tree", tree_rows)] {
                    let bytes = workbook(&rows);
                    let sheets = sheet_cells(&bytes, &ctx).unwrap();
                    let shown: Vec<String> = sheets[0]
                        .1
                        .iter()
                        .map(|(cell, text)| format!("{},{} {text}", cell.row.get(), cell.col.get()))
                        .collect();
                    assert_eq!(shown, ["1,1 2", "2,1 5"], "{label} {malformed_row}");
                }
            }
        }

        let stream_tail = concat!(
            r#"<row r="1048575"><c r="A1048575"><v>3</v></c></row>"#,
            r#"<row><c><v>5</v></c></row>"#,
            r#"<row><c><v>99</v></c></row>"#,
            r#"<row><c r="A1048576"><v>88</v></c></row>"#,
        );
        let tree_tail = stream_tail.replacen("</row>", "</row >", 1);
        for (label, rows) in [("stream", stream_tail), ("tree", tree_tail.as_str())] {
            let bytes = workbook(rows);
            let sheets = sheet_cells(&bytes, &ctx).unwrap();
            let shown: Vec<String> = sheets[0]
                .1
                .iter()
                .map(|(cell, text)| format!("{},{} {text}", cell.row.get(), cell.col.get()))
                .collect();
            assert_eq!(shown, ["1048575,1 3", "1048576,1 5"], "{label}");
        }

        let dollar_ref =
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="$B$1"><v>99</v></c><c><v>5</v></c></row>"#;
        let sheets = sheet_cells(&workbook(dollar_ref), &ctx).unwrap();
        let shown: Vec<String> = sheets[0]
            .1
            .iter()
            .map(|(cell, text)| format!("{},{} {text}", cell.row.get(), cell.col.get()))
            .collect();
        assert_eq!(shown, ["1,1 2", "1,2 5"]);
    }
}
