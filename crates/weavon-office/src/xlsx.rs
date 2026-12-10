use crate::CrateResult as Result;
use weavon_archive::opc::Relationship;
use weavon_archive::xml::XmlElement;
use weavon_ast::{Attr, Block, Cell, Inline, Pandoc, Row, SortCold as _, json::show_double};
use weavon_core::{BinaryReader, Context, Error, ReaderOptions};

use crate::package::{Package, PartXml, internal_target, rel_attr, rel_index, rel_kind, table};

pub(crate) struct XlsxReader;

/// A typed cell value extracted from an `.xlsx` worksheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetValue {
    /// Blank or missing cell.
    Empty,
    /// Excel boolean cell (`t="b"`).
    Bool(bool),
    /// Numeric cell lexeme (`t="n"` or default numeric cell).
    Number(String),
    /// Text cell (`t="s"`, `t="inlineStr"`, `t="str"`, `t="e"`, or non-numeric fallback).
    String(String),
}

/// Extracted typed rows from a single `.xlsx` worksheet window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetTable {
    /// Materialized rows within the requested range and `max_rows` limit.
    pub rows: Vec<Vec<SheetValue>>,
    /// `true` when at least one non-empty cell in the requested sheet/range was
    /// omitted because it fell beyond `max_rows`.
    pub truncated: bool,
}

struct OpenedWorksheet<'a> {
    package: Package<'a>,
    xml: PartXml,
    ns: String,
    strings: Vec<SharedText>,
    styles: Vec<Font>,
    remaining_text: u64,
}

struct SheetWindow<'a> {
    occupied: Vec<((usize, usize), &'a XmlElement)>,
    start_row: usize,
    start_col: usize,
    end_row: usize,
    end_col: usize,
    truncated: bool,
}

impl<'a> SheetWindow<'a> {
    fn get(&self, key: (usize, usize)) -> Option<&'a XmlElement> {
        self.occupied
            .binary_search_by_key(&key, |&(k, _)| k)
            .ok()
            .map(|i| self.occupied[i].1)
    }
}

fn finalize_occupied(
    mut raw: Vec<((usize, usize), usize, &XmlElement)>,
) -> Vec<((usize, usize), &XmlElement)> {
    // Keep the last cell for duplicate coordinates, matching HashMap::insert.
    raw.sort_cold_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    raw.dedup_by(|a, b| a.0 == b.0);
    raw.into_iter().map(|(k, _, v)| (k, v)).collect()
}

fn open_worksheet<'a>(
    bytes: &'a [u8],
    sheet: Option<&str>,
    load_styles: bool,
    context: &Context,
) -> Result<Option<OpenedWorksheet<'a>>> {
    let mut package = Package::open(bytes, context, "XLSX")?;
    let root = package.relationships("")?;
    let workbook = match root.iter().find(|rel| rel_kind(rel, "officeDocument")) {
        Some(rel) => target(&package, "", rel)?,
        None => "xl/workbook.xml".into(),
    };
    let doc = package.xml(&workbook)?;
    let ns = doc.root.name.ns.as_deref().unwrap_or_default().to_owned();
    let rels = package.relationships(&workbook)?;
    let rels_map = rel_index(rels.clone());

    let sheet_entries: Vec<(String, String)> = doc
        .root
        .child(&ns, "sheets")
        .into_iter()
        .flat_map(|sheets| sheets.children_ns(&ns, "sheet"))
        .map(|s| {
            let name = s.attr_unqualified("name").unwrap_or_default().to_owned();
            let id = rel_attr(s, "id").unwrap_or_default().to_owned();
            (name, id)
        })
        .collect();
    if sheet_entries.is_empty() {
        return Ok(None);
    }

    let chosen_idx = match sheet {
        None => 0,
        Some(raw) => {
            let name = raw.trim();
            if let Some(pos) = sheet_entries.iter().position(|(n, _)| n == name) {
                pos
            } else if let Ok(index) = name.parse::<usize>()
                && index >= 1
                && index <= sheet_entries.len()
            {
                index - 1
            } else {
                let available: Vec<&str> = sheet_entries.iter().map(|(n, _)| n.as_str()).collect();
                return Err(crate::BoxError::from(Error::App(
                    weavon_core::shared::text_owned(weavon_data::concat5(
                        "sheet `",
                        name,
                        "` not found (available: ",
                        &(available.join(", ")),
                        ")",
                    )),
                )));
            }
        }
    };

    let (_, rel_id) = &sheet_entries[chosen_idx];
    let rel = rels_map
        .get(rel_id.as_str())
        .ok_or_else(|| package.error("Missing sheet relationship"))?;
    let sheet_path = target(&package, &workbook, rel)?;

    let mut strings = Vec::new();
    let mut styles = Vec::new();
    for rel in &rels {
        if rel_kind(rel, "sharedStrings") {
            let path = target(&package, &workbook, rel)?;
            let xml = package.xml(&path)?;
            strings = xml
                .root
                .children_ns(&ns, "si")
                .map(|element| SharedText::from(shared_text(element, &ns)))
                .collect();
        } else if load_styles && rel_kind(rel, "styles") {
            let path = target(&package, &workbook, rel)?;
            styles = font_styles(&package.xml(&path)?.root, &ns);
        }
    }

    let remaining_text = context
        .limits
        .max_input_size
        .min(package.xml_limits.max_dom_bytes as u64)
        .min((bytes.len() as u64).saturating_mul(256));

    let xml = package.xml(&sheet_path)?;
    Ok(Some(OpenedWorksheet {
        package,
        xml,
        ns,
        strings,
        styles,
        remaining_text,
    }))
}

fn lookup_shared_string<'a>(value: &str, strings: &'a [SharedText]) -> Option<&'a SharedText> {
    let (negative, digits) = number_lexeme(value);
    let (digits, radix) = radix_prefix(digits);
    integer_digits(digits, radix)
        .then(|| usize::from_str_radix(digits, radix).ok())
        .flatten()
        .filter(|index| !negative || *index == 0)
        .and_then(|index| strings.get(index))
}

fn cell_has_value(cell: &XmlElement, ns: &str, strings: &[SharedText]) -> bool {
    match cell.attr_unqualified("t") {
        Some("inlineStr") => cell
            .child(ns, "is")
            .is_some_and(|item| !shared_text(item, ns).is_empty()),
        Some("s") => cell
            .child(ns, "v")
            .and_then(|v| lookup_shared_string(&v.text(), strings))
            .is_some_and(|s| !s.text.is_empty()),
        _ => cell.child(ns, "v").is_some_and(|v| !v.text().is_empty()),
    }
}

fn collect_sheet_window<'a>(
    data: &'a XmlElement,
    ns: &'a str,
    strings: &[SharedText],
    range: Option<(usize, usize, usize, usize)>,
    max_rows: Option<usize>,
) -> Option<SheetWindow<'a>> {
    if max_rows == Some(0) {
        let mut truncated = false;
        for row in data.children_ns(ns, "row") {
            for cell in row.children_ns(ns, "c") {
                let Some((r, c)) = cell.attr_unqualified("r").and_then(coordinate) else {
                    continue;
                };
                if let Some((r1, c1, r2, c2)) = range
                    && (r < r1 || r > r2 || c < c1 || c > c2)
                {
                    continue;
                }
                if cell_has_value(cell, ns, strings) {
                    truncated = true;
                    break;
                }
            }
            if truncated {
                break;
            }
        }
        return truncated.then(|| SheetWindow {
            occupied: Vec::new(),
            start_row: 1,
            start_col: 1,
            end_row: 0,
            end_col: 0,
            truncated: true,
        });
    }

    let row_cap_upper = range.and_then(|(r1, _, r2, _)| {
        max_rows.map(|m| r2.min(r1.saturating_add(m.saturating_sub(1))))
    });

    let mut raw_occupied: Vec<((usize, usize), usize, &'a XmlElement)> = Vec::new();
    let (mut min_r, mut min_c, mut max_r, mut max_c) = (usize::MAX, usize::MAX, 0usize, 0usize);
    let mut truncated = false;

    for row in data.children_ns(ns, "row") {
        for cell in row.children_ns(ns, "c") {
            let Some((r, c)) = cell.attr_unqualified("r").and_then(coordinate) else {
                continue;
            };
            if let Some((r1, c1, r2, c2)) = range {
                if r < r1 || r > r2 || c < c1 || c > c2 {
                    continue;
                }
                if let Some(effective_r2) = row_cap_upper
                    && r > effective_r2
                {
                    if cell_has_value(cell, ns, strings) {
                        truncated = true;
                    }
                    continue;
                }
            }
            min_r = min_r.min(r);
            min_c = min_c.min(c);
            max_r = max_r.max(r);
            max_c = max_c.max(c);
            let seq = raw_occupied.len();
            raw_occupied.push(((r, c), seq, cell));
        }
    }
    let occupied = finalize_occupied(raw_occupied);

    if occupied.is_empty() {
        return truncated.then_some(SheetWindow {
            occupied,
            start_row: 1,
            start_col: 1,
            end_row: 0,
            end_col: 0,
            truncated: true,
        });
    }

    let (start_row, start_col, mut end_row, end_col) = match range {
        Some((r1, c1, r2, c2)) => (r1, c1, max_r.min(r2), max_c.min(c2)),
        None => (min_r, min_c, max_r, max_c),
    };
    if let Some(limit_rows) = max_rows {
        let capped_end = start_row.saturating_add(limit_rows.saturating_sub(1));
        if end_row > capped_end {
            if !truncated
                && occupied
                    .iter()
                    .any(|&((r, _), cell)| r > capped_end && cell_has_value(cell, ns, strings))
            {
                truncated = true;
            }
            end_row = capped_end;
        }
    }
    if start_row > end_row || start_col > end_col {
        return truncated.then(|| SheetWindow {
            occupied: Vec::new(),
            start_row,
            start_col,
            end_row: 0,
            end_col: 0,
            truncated: true,
        });
    }

    Some(SheetWindow {
        occupied,
        start_row,
        start_col,
        end_row,
        end_col,
        truncated,
    })
}

/// Extracts rows from a single `.xlsx` worksheet using exact 1-based worksheet
/// coordinates, parsing only cells within `range` and `max_rows`, resolving
/// column selection before allocating body rows, and enforcing
/// `context.limits.max_table_cells`.
///
/// - `sheet`: sheet name or 1-based sheet index; `None` selects the first sheet.
/// - `range`: optional inclusive 1-based `(start_row, start_col, end_row, end_col)`.
/// - `max_rows`: optional maximum number of rows to materialize.
/// - `select_columns`: called once with the decoded cells of the first row in the
///   selected window; returns the 0-based column offsets to materialize.
///
/// # Errors
///
/// Returns an error for invalid XLSX archives, unknown sheet names/indices,
/// or tables exceeding `max_table_cells` or XML/text limits.
pub fn extract_sheet_rows<F>(
    bytes: &[u8],
    sheet: Option<&str>,
    range: Option<(usize, usize, usize, usize)>,
    max_rows: Option<usize>,
    context: &mut Context,
    select_columns: F,
) -> weavon_core::Result<Vec<Row>>
where
    F: FnOnce(&[Cell]) -> weavon_core::Result<Vec<usize>>,
{
    extract_sheet_rows_inner(bytes, sheet, range, max_rows, context, select_columns)
        .map_err(Into::into)
}

fn extract_sheet_rows_inner<F>(
    bytes: &[u8],
    sheet: Option<&str>,
    range: Option<(usize, usize, usize, usize)>,
    max_rows: Option<usize>,
    context: &mut Context,
    select_columns: F,
) -> Result<Vec<Row>>
where
    F: FnOnce(&[Cell]) -> weavon_core::Result<Vec<usize>>,
{
    let native = true;
    let Some(mut opened) = open_worksheet(bytes, sheet, true, context)? else {
        return Ok(Vec::new());
    };
    if max_rows == Some(0) {
        return Ok(Vec::new());
    }
    let Some(data) = opened.xml.root.child(&opened.ns, "sheetData") else {
        return Ok(Vec::new());
    };
    let Some(window) = collect_sheet_window(data, &opened.ns, &opened.strings, range, max_rows)
    else {
        return Ok(Vec::new());
    };
    if window.start_row > window.end_row || window.start_col > window.end_col {
        return Ok(Vec::new());
    }

    let width = window.end_col - window.start_col + 1;
    let max_cells = context.limits.max_table_cells;
    if width > max_cells.max(16_384) {
        return Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_owned(weavon_data::concat4(
                "table width (",
                &weavon_data::usize_str(width),
                ") exceeds max_table_cells limit of ",
                &weavon_data::usize_str(max_cells),
            )),
        )));
    }

    // Decode only the first row in the selected window to resolve column selection.
    let mut first_row_cells = Vec::with_capacity(width);
    for col in window.start_col..=window.end_col {
        let cell = match window.get((window.start_row, col)) {
            Some(el) => decode_cell(
                &opened.package,
                el,
                &opened.ns,
                &opened.strings,
                &opened.styles,
                &mut opened.remaining_text,
                native,
            )?,
            None => Cell::default(),
        };
        first_row_cells.push(cell);
    }

    let selected = select_columns(&first_row_cells)?;
    if selected.is_empty() {
        return Ok(Vec::new());
    }

    let num_rows = window.end_row - window.start_row + 1;
    let num_cols = selected.len();
    if num_rows.checked_mul(num_cols).is_none_or(|n| n > max_cells) {
        return Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_owned(weavon_data::concat_slices(&[
                "table (",
                &weavon_data::usize_str(num_rows),
                "x",
                &weavon_data::usize_str(num_cols),
                ") exceeds max_table_cells limit of ",
                &weavon_data::usize_str(max_cells),
            ])),
        )));
    }

    let mut rows = Vec::with_capacity(num_rows);
    rows.push(Row {
        cells: selected
            .iter()
            .map(|&idx| first_row_cells.get(idx).cloned().unwrap_or_default())
            .collect(),
        ..Row::default()
    });
    for row_idx in (window.start_row + 1)..=window.end_row {
        let mut cells = Vec::with_capacity(num_cols);
        for &offset in &selected {
            let col = window.start_col + offset;
            let cell = match window.get((row_idx, col)) {
                Some(el) => decode_cell(
                    &opened.package,
                    el,
                    &opened.ns,
                    &opened.strings,
                    &opened.styles,
                    &mut opened.remaining_text,
                    native,
                )?,
                None => Cell::default(),
            };
            cells.push(cell);
        }
        rows.push(Row {
            cells,
            ..Row::default()
        });
    }

    if range.is_none() {
        while rows
            .last()
            .is_some_and(|r| r.cells.iter().all(|c| c.content.is_empty()))
        {
            rows.pop();
        }
    }
    Ok(rows)
}

/// Extracts typed cell values from a single `.xlsx` worksheet window while
/// preserving Excel boolean cells (`t="b"`) and reporting whether non-empty
/// rows in the requested sheet/range were truncated by `max_rows`.
///
/// # Errors
///
/// Returns an error for invalid XLSX archives, unknown sheet names/indices,
/// or tables exceeding `max_columns`, `max_table_cells`, or XML/text limits.
pub fn extract_sheet_values(
    bytes: &[u8],
    sheet: Option<&str>,
    range: Option<(usize, usize, usize, usize)>,
    max_rows: Option<usize>,
    max_columns: Option<usize>,
    context: &mut Context,
) -> weavon_core::Result<SheetTable> {
    extract_sheet_values_inner(bytes, sheet, range, max_rows, max_columns, context)
        .map_err(Into::into)
}

fn extract_sheet_values_inner(
    bytes: &[u8],
    sheet: Option<&str>,
    range: Option<(usize, usize, usize, usize)>,
    max_rows: Option<usize>,
    max_columns: Option<usize>,
    context: &mut Context,
) -> Result<SheetTable> {
    let Some(mut opened) = open_worksheet(bytes, sheet, false, context)? else {
        return Ok(SheetTable {
            rows: Vec::new(),
            truncated: false,
        });
    };
    let Some(data) = opened.xml.root.child(&opened.ns, "sheetData") else {
        return Ok(SheetTable {
            rows: Vec::new(),
            truncated: false,
        });
    };
    let Some(window) = collect_sheet_window(data, &opened.ns, &opened.strings, range, max_rows)
    else {
        return Ok(SheetTable {
            rows: Vec::new(),
            truncated: false,
        });
    };
    if window.start_row > window.end_row || window.start_col > window.end_col {
        return Ok(SheetTable {
            rows: Vec::new(),
            truncated: window.truncated,
        });
    }

    let width = window.end_col - window.start_col + 1;
    if let Some(limit) = max_columns
        && width > limit
    {
        return Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_owned(weavon_data::prefix_u64(
                "worksheet exceeds the maximum column limit of ",
                (limit) as u64,
            )),
        )));
    }
    let max_cells = context.limits.max_table_cells;
    if width > max_cells.max(16_384) {
        return Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_owned(weavon_data::concat4(
                "table width (",
                &weavon_data::usize_str(width),
                ") exceeds max_table_cells limit of ",
                &weavon_data::usize_str(max_cells),
            )),
        )));
    }

    let num_rows = window.end_row - window.start_row + 1;
    if num_rows.checked_mul(width).is_none_or(|n| n > max_cells) {
        return Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_owned(weavon_data::concat_slices(&[
                "table (",
                &weavon_data::usize_str(num_rows),
                "x",
                &weavon_data::usize_str(width),
                ") exceeds max_table_cells limit of ",
                &weavon_data::usize_str(max_cells),
            ])),
        )));
    }

    let mut rows = Vec::with_capacity(num_rows);
    for row_idx in window.start_row..=window.end_row {
        let mut cells = Vec::with_capacity(width);
        for col in window.start_col..=window.end_col {
            let value = match window.get((row_idx, col)) {
                Some(el) => decode_sheet_value(
                    &opened.package,
                    el,
                    &opened.ns,
                    &opened.strings,
                    &mut opened.remaining_text,
                )?,
                None => SheetValue::Empty,
            };
            cells.push(value);
        }
        rows.push(cells);
    }

    if range.is_none() {
        while rows
            .last()
            .is_some_and(|r| r.iter().all(|c| matches!(c, SheetValue::Empty)))
        {
            rows.pop();
        }
    }

    Ok(SheetTable {
        rows,
        truncated: window.truncated,
    })
}

fn parse_excel_bool(value: &str) -> Option<bool> {
    match value.trim() {
        "1" | "true" | "TRUE" => Some(true),
        "0" | "false" | "FALSE" => Some(false),
        _ => None,
    }
}

fn decode_sheet_value(
    package: &Package<'_>,
    cell: &XmlElement,
    ns: &str,
    strings: &[SharedText],
    remaining_text: &mut u64,
) -> Result<SheetValue> {
    let cell_type = cell.attr_unqualified("t");
    if cell_type == Some("inlineStr") {
        let Some(item) = cell.child(ns, "is") else {
            return Ok(SheetValue::Empty);
        };
        let text = SharedText::from(shared_text(item, ns));
        *remaining_text = remaining_text
            .checked_sub(text.bytes)
            .ok_or_else(|| package.error("Cell text exceeds the output limit"))?;
        return Ok(if text.text.is_empty() {
            SheetValue::Empty
        } else {
            SheetValue::String(text.text)
        });
    }

    let value = cell
        .child(ns, "v")
        .map(XmlElement::text)
        .unwrap_or_default();

    if cell_type == Some("b") {
        if let Some(b) = parse_excel_bool(&value) {
            return Ok(SheetValue::Bool(b));
        }
        return Ok(if value.is_empty() {
            SheetValue::Empty
        } else {
            SheetValue::String(value.into_string())
        });
    }

    if cell_type == Some("s") {
        return if let Some(shared) = lookup_shared_string(&value, strings) {
            *remaining_text = remaining_text
                .checked_sub(shared.bytes)
                .ok_or_else(|| package.error("Shared strings exceed the output limit"))?;
            Ok(if shared.text.is_empty() {
                SheetValue::Empty
            } else {
                SheetValue::String(shared.text.clone())
            })
        } else {
            Ok(SheetValue::Empty)
        };
    }

    if value.is_empty() {
        return Ok(SheetValue::Empty);
    }

    let raw = value.into_string();
    *remaining_text = remaining_text
        .checked_sub(raw.len() as u64)
        .ok_or_else(|| package.error("Cell text exceeds the output limit"))?;

    if matches!(cell_type, Some("str" | "e")) {
        return Ok(SheetValue::String(raw));
    }

    if read_double(&raw).is_some() {
        Ok(SheetValue::Number(raw.trim().to_owned()))
    } else {
        Ok(SheetValue::String(raw))
    }
}

fn decode_cell(
    package: &Package<'_>,
    cell: &XmlElement,
    ns: &str,
    strings: &[SharedText],
    styles: &[Font],
    remaining_text: &mut u64,
    native: bool,
) -> Result<Cell> {
    let value = cell
        .child(ns, "v")
        .map(XmlElement::text)
        .unwrap_or_default();
    let mut inlines = if native && cell.attr_unqualified("t") == Some("inlineStr") {
        inline_string(package, cell, ns, remaining_text)?
    } else if native && cell.attr_unqualified("t") == Some("b") {
        bool_inlines(&value)
    } else {
        read_value(package, cell, &value, strings, remaining_text, native)?
    };
    if let Some(style) = index(cell, "s").and_then(|id| styles.get(id)) {
        if style.bold {
            inlines = vec![Inline::Strong(inlines)];
        }
        if style.italic {
            inlines = vec![Inline::Emph(inlines)];
        }
    }
    Ok(Cell {
        content: if inlines.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(inlines)]
        },
        ..Cell::default()
    })
}

impl BinaryReader for XlsxReader {
    fn read(
        &self,
        bytes: &[u8],
        _options: &ReaderOptions,
        context: &mut Context,
    ) -> weavon_core::Result<Pandoc> {
        read_xlsx_inner(bytes, context).map_err(Into::into)
    }
}

fn read_xlsx_inner(bytes: &[u8], context: &mut Context) -> Result<Pandoc> {
    let mut package = Package::open(bytes, context, "XLSX")?;
    let root = package.relationships("")?;
    let workbook = match root.iter().find(|rel| rel_kind(rel, "officeDocument")) {
        Some(rel) => target(&package, "", rel)?,
        None => "xl/workbook.xml".into(),
    };
    let doc = package.xml(&workbook)?;
    let ns = doc.root.name.ns.as_deref().unwrap_or_default();
    let date1904 = doc
        .root
        .child(ns, "workbookPr")
        .and_then(|pr| pr.attr_unqualified("date1904"))
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let rels = package.relationships(&workbook)?;
    let mut strings = Vec::new();
    let mut styles = Vec::new();
    for rel in &rels {
        if rel_kind(rel, "sharedStrings") {
            let path = target(&package, &workbook, rel)?;
            let xml = package.xml(&path)?;
            strings = xml
                .root
                .children_ns(ns, "si")
                .map(|element| SharedText::from(shared_text(element, ns)))
                .collect();
        } else if rel_kind(rel, "styles") {
            let path = target(&package, &workbook, rel)?;
            styles = font_styles(&package.xml(&path)?.root, ns);
        }
    }
    let rels = rel_index(rels);
    let mut remaining_cells = context.limits.max_table_cells;
    let mut remaining_text = context
        .limits
        .max_input_size
        .min(package.xml_limits.max_dom_bytes as u64)
        .min((bytes.len() as u64).saturating_mul(256));
    let mut blocks = Vec::new();
    for (index, sheet) in doc
        .root
        .child(ns, "sheets")
        .into_iter()
        .flat_map(|sheets| sheets.children_ns(ns, "sheet"))
        .enumerate()
    {
        let rel = rel_attr(sheet, "id")
            .and_then(|id| rels.get(id))
            .ok_or_else(|| package.error("Missing sheet relationship"))?;
        let path = target(&package, &workbook, rel)?;
        let xml = package.xml(&path)?;
        blocks.push(Block::header(
            2,
            Attr::new(
                weavon_data::prefix_u64("sheet-", (index + 1) as u64),
                vec![],
                vec![],
            ),
            text_inlines(sheet.attr_unqualified("name").unwrap_or_default()),
        ));
        if let Some(data) = xml.root.child(ns, "sheetData")
            && let Some(table) = sheet_table(
                &package,
                &xml.root,
                data,
                ns,
                &strings,
                &styles,
                date1904,
                &mut remaining_cells,
                &mut remaining_text,
            )?
        {
            blocks.push(table);
        }
    }
    Ok(Pandoc {
        blocks,
        ..Pandoc::default()
    })
}

/// Resolves the target of `rel` from the part `owner`.
///
/// Writers such as `openpyxl` (used by `pandas`) write absolute targets like
/// `/xl/worksheets/sheet1.xml`. The function resolves them from the package
/// root.
fn target(package: &Package<'_>, owner: &str, rel: &Relationship) -> Result<String> {
    (internal_target(owner, rel)
        .ok_or_else(|| package.error(format_args!("Invalid target: {}", rel.target))))
    .map_err(Into::into)
}

/// Returns the text of a string item: `si` in the shared strings, or `is` in
/// an inline string cell.
///
/// The function joins the `t` of each rich-text run `r` with no separator, so
/// that `Hel` and `lo` give `Hello`, and ignores the phonetic runs `rPh`.
fn shared_text(element: &XmlElement, ns: &str) -> String {
    if let Some(text) = element.child(ns, "t") {
        return (text.text()).into_string();
    }
    element
        .children_ns(ns, "r")
        .filter_map(|run| run.child(ns, "t"))
        .map(XmlElement::text)
        .collect()
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum NumFmtKind {
    #[default]
    General,
    Date,
    Time {
        seconds: bool,
    },
    DateTime {
        seconds: bool,
    },
}

#[derive(Clone, Copy, Default)]
struct Font {
    bold: bool,
    italic: bool,
    num_fmt: NumFmtKind,
}

fn classify_format_code(code: &str) -> NumFmtKind {
    // Strip quoted text, escaped characters, and bracketed conditions/locales.
    let mut cleaned = String::new();
    let mut chars = code.chars().peekable();
    let mut in_quotes = false;
    let mut bracket_depth = 0usize;
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                in_quotes = false;
            }
            continue;
        }
        if bracket_depth > 0 {
            if ch == ']' {
                bracket_depth -= 1;
            }
            continue;
        }
        match ch {
            ';' => break,
            '"' => in_quotes = true,
            '[' => bracket_depth += 1,
            '\\' | '_' | '*' => {
                let _ = chars.next();
            }
            other => cleaned.push(other.to_ascii_lowercase()),
        }
    }
    let has_year = cleaned.contains('y');
    let has_day = cleaned.contains('d');
    let has_hour = cleaned.contains('h');
    let has_sec = cleaned.contains('s');
    let has_m = cleaned.contains('m');
    let has_date = has_year || has_day || (has_m && !has_hour && !has_sec);
    let has_time = has_hour || has_sec;
    match (has_date, has_time) {
        (true, true) => NumFmtKind::DateTime { seconds: has_sec },
        (true, false) => NumFmtKind::Date,
        (false, true) => NumFmtKind::Time { seconds: has_sec },
        (false, false) => NumFmtKind::General,
    }
}

fn classify_num_fmt_id(id: usize, custom: &[(usize, String)]) -> NumFmtKind {
    if let Some((_, code)) = custom.iter().find(|&&(k, _)| k == id) {
        return classify_format_code(code);
    }
    match id {
        14..=17 => NumFmtKind::Date,
        18 | 20 => NumFmtKind::Time { seconds: false },
        19 | 21 | 45..=47 => NumFmtKind::Time { seconds: true },
        22 => NumFmtKind::DateTime { seconds: false },
        _ => NumFmtKind::General,
    }
}

fn font_styles(root: &XmlElement, ns: &str) -> Vec<Font> {
    let mut custom_fmts: Vec<(usize, String)> = Vec::new();
    if let Some(fmts) = root.child(ns, "numFmts") {
        for fmt in fmts.children_ns(ns, "numFmt") {
            if let (Some(id), Some(code)) =
                (index(fmt, "numFmtId"), fmt.attr_unqualified("formatCode"))
            {
                if let Some((_, slot)) = custom_fmts.iter_mut().find(|(k, _)| *k == id) {
                    *slot = code.to_owned();
                } else {
                    custom_fmts.push((id, code.to_owned()));
                }
            }
        }
    }
    let mut fonts: Vec<(bool, bool)> = Vec::new();
    if let Some(font_list) = root.child(ns, "fonts") {
        for font in font_list.children_ns(ns, "font") {
            let bold = font.child(ns, "b").is_some_and(|b| {
                b.attr_unqualified("val") != Some("0") && b.attr_unqualified("val") != Some("false")
            });
            let italic = font.child(ns, "i").is_some_and(|i| {
                i.attr_unqualified("val") != Some("0") && i.attr_unqualified("val") != Some("false")
            });
            fonts.push((bold, italic));
        }
    }
    let mut xfs: Vec<Font> = Vec::new();
    if let Some(xf_list) = root.child(ns, "cellXfs") {
        for xf in xf_list.children_ns(ns, "xf") {
            let (bold, italic) = index(xf, "fontId")
                .and_then(|id| fonts.get(id).copied())
                .unwrap_or((false, false));
            let num_fmt = index(xf, "numFmtId")
                .map(|id| classify_num_fmt_id(id, &custom_fmts))
                .unwrap_or(NumFmtKind::General);
            xfs.push(Font {
                bold,
                italic,
                num_fmt,
            });
        }
    }
    if xfs.is_empty() {
        fonts
            .into_iter()
            .map(|(bold, italic)| Font {
                bold,
                italic,
                num_fmt: NumFmtKind::General,
            })
            .collect()
    } else {
        xfs
    }
}

type CellPos = (usize, usize);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MergeRect {
    row_start: usize,
    col_start: usize,
    row_end: usize,
    col_end: usize,
    has_anchor_at_start: bool,
}

struct ClippedMerges {
    spans: Vec<(CellPos, (usize, usize))>,
    rects: Vec<MergeRect>,
}

fn parse_clipped_merges(
    root: &XmlElement,
    ns: &str,
    first_row: usize,
    last_row: usize,
    first_col: usize,
    last_col: usize,
) -> ClippedMerges {
    let mut spans: Vec<(CellPos, (usize, usize))> = Vec::new();
    let mut rects = Vec::new();
    if let Some(mc) = root.child(ns, "mergeCells") {
        for merge in mc.children_ns(ns, "mergeCell") {
            let Some(range) = merge.attr_unqualified("ref") else {
                continue;
            };
            let Some((start, end)) = range.split_once(':') else {
                continue;
            };
            let (Some((r1, c1)), Some((r2, c2))) = (coordinate(start), coordinate(end)) else {
                continue;
            };
            if r2 < r1 || c2 < c1 {
                continue;
            }
            if r2 < first_row || r1 > last_row || c2 < first_col || c1 > last_col {
                continue;
            }
            let row_start = r1.max(first_row);
            let row_end = r2.min(last_row);
            let col_start = c1.max(first_col);
            let col_end = c2.min(last_col);
            let has_anchor_at_start = r1 == row_start && c1 == col_start;
            if has_anchor_at_start {
                let val = (row_end - row_start + 1, col_end - col_start + 1);
                if let Some((_, slot)) = spans.iter_mut().find(|(k, _)| *k == (r1, c1)) {
                    *slot = val;
                } else {
                    spans.push(((r1, c1), val));
                }
            }
            if !has_anchor_at_start || row_start < row_end || col_start < col_end {
                rects.push(MergeRect {
                    row_start,
                    col_start,
                    row_end,
                    col_end,
                    has_anchor_at_start,
                });
            }
        }
    }
    spans.sort_cold_by_key(|&(pos, _)| pos);
    rects.sort_cold();
    rects.dedup();
    ClippedMerges { spans, rects }
}

fn format_excel_date_time(serial: f64, kind: NumFmtKind, date1904: bool) -> Option<String> {
    if matches!(kind, NumFmtKind::General)
        || !serial.is_finite()
        || !(0.0..=2_958_465.0).contains(&serial)
    {
        return None;
    }
    let whole_days = serial.floor() as i64;
    let mut total_secs = ((serial - serial.floor()) * 86_400.0).round() as i64;
    let extra_days = total_secs / 86_400;
    total_secs %= 86_400;
    let hh = total_secs / 3600;
    let mm = (total_secs % 3600) / 60;
    let ss = total_secs % 60;
    let days = whole_days + extra_days;
    // Unix epoch (1970-01-01) is serial 25569 in 1900 system and 24107 in 1904 system.
    let unix_days = if date1904 {
        days - 24_107
    } else if days < 60 {
        days - 25_568
    } else {
        days - 25_569
    };
    let (y, m, d) = if !date1904 && days == 60 {
        (1900, 2, 29)
    } else {
        weavon_core::shared::civil_date(unix_days)
    };
    let hms_secs = (hh as u64) * 3600 + (mm as u64) * 60 + (ss as u64);
    Some(match kind {
        NumFmtKind::Date => weavon_data::iso_date(y, m, d),
        NumFmtKind::Time { seconds } => weavon_data::iso_hms(hms_secs, seconds),
        NumFmtKind::DateTime { seconds } => {
            let mut out = weavon_data::iso_date(y, m, d);
            out.push(' ');
            out.push_str(&weavon_data::iso_hms(hms_secs, seconds));
            out
        }
        NumFmtKind::General => return None,
    })
}

fn format_excel_general(number: f64) -> String {
    if !number.is_finite() {
        return show_double(number);
    }
    if number == 0.0 {
        return "0".to_owned();
    }
    let abs = number.abs();
    if !(1e-9..1e11).contains(&abs) {
        let raw = format!("{number:.10E}");
        if let Some((mantissa, exp)) = raw.split_once('E') {
            let trimmed = mantissa.trim_end_matches('0').trim_end_matches('.');
            let exp_val = weavon_data::parse_i32(exp).unwrap_or(0);
            let mut out = weavon_data::concat2(trimmed, if exp_val >= 0 { "E+" } else { "E-" });
            weavon_data::push_u64_padded(&mut out, u64::from(exp_val.unsigned_abs()), 2);
            return out;
        }
        return raw;
    }
    if number.fract() == 0.0 {
        return weavon_data::i64_str(number as i64);
    }
    // Use plain decimal without scientific notation for values in [1e-9, 1e11).
    let s = format!("{number}");
    if !s.contains(['e', 'E']) {
        return s;
    }
    let formatted = format!("{number:.15}");
    formatted
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn index(element: &XmlElement, name: &str) -> Option<usize> {
    weavon_data::parse_usize(element.attr_unqualified(name)?)
}

fn coordinate(value: &str) -> Option<(usize, usize)> {
    let split = value.bytes().position(|byte| !byte.is_ascii_alphabetic())?;
    let (column, row) = value.split_at(split);
    if column.is_empty() || row.is_empty() || !row.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let col = column.bytes().try_fold(0usize, |total, byte| {
        total
            .checked_mul(26)?
            .checked_add(usize::from(byte.to_ascii_uppercase() - b'A' + 1))
    })?;
    let row = row.parse().ok()?;
    (row > 0).then_some((row, col))
}

#[allow(
    clippy::too_many_arguments,
    reason = "a sheet needs the package, the sheet XML, the shared strings and styles, the date base and the two input limits"
)]
fn sheet_table(
    package: &Package<'_>,
    root: &XmlElement,
    data: &XmlElement,
    ns: &str,
    strings: &[SharedText],
    styles: &[Font],
    date1904: bool,
    remaining_cells: &mut usize,
    remaining_text: &mut u64,
) -> Result<Option<Block>> {
    let mut raw_occupied = Vec::new();
    let (mut first_row, mut first_col, mut last_row, mut last_col) = (usize::MAX, usize::MAX, 0, 0);
    for row in data.children_ns(ns, "row") {
        for cell in row.children_ns(ns, "c") {
            let Some((r, c)) = cell.attr_unqualified("r").and_then(coordinate) else {
                continue;
            };
            first_row = first_row.min(r);
            first_col = first_col.min(c);
            last_row = last_row.max(r);
            last_col = last_col.max(c);
            let seq = raw_occupied.len();
            raw_occupied.push(((r, c), seq, cell));
        }
    }
    let occupied = finalize_occupied(raw_occupied);
    if occupied.is_empty() {
        return Ok(None);
    }
    let width = last_col
        .checked_sub(first_col)
        .and_then(|span| span.checked_add(1))
        .ok_or_else(|| package.error("Table exceeds the cell limit"))?;
    let height = last_row
        .checked_sub(first_row)
        .and_then(|span| span.checked_add(1))
        .ok_or_else(|| package.error("Table exceeds the cell limit"))?;
    let padding = height
        .checked_mul(width)
        .and_then(|area| area.checked_sub(occupied.len()))
        .ok_or_else(|| package.error("Table exceeds the cell limit"))?;
    *remaining_cells = remaining_cells
        .checked_sub(padding)
        .ok_or_else(|| package.error("Table exceeds the cell limit"))?;
    let mut last_nonempty = first_row;
    let mut contents: Vec<((usize, usize), Vec<Inline>)> = Vec::new();
    for ((row, col), cell) in occupied {
        let value = cell
            .child(ns, "v")
            .map(XmlElement::text)
            .unwrap_or_default();
        let style = index(cell, "s").and_then(|id| styles.get(id)).copied();
        let num_fmt = style.map_or(NumFmtKind::General, |s| s.num_fmt);
        let mut inlines = match cell.attr_unqualified("t") {
            Some("inlineStr") => inline_string(package, cell, ns, remaining_text)?,
            Some("b") => bool_inlines(&value),
            None | Some("n") => {
                if let Some(number) = read_double(&value) {
                    if let Some(dt) = format_excel_date_time(number, num_fmt, date1904) {
                        text_inlines(&dt)
                    } else {
                        vec![Inline::Str(weavon_core::shared::text_owned(
                            format_excel_general(number),
                        ))]
                    }
                } else {
                    text_inlines(&value)
                }
            }
            _ => read_value(package, cell, &value, strings, remaining_text, true)?,
        };
        if inlines
            .iter()
            .any(|inline| matches!(inline, Inline::Str(_)))
        {
            last_nonempty = last_nonempty.max(row);
        }
        if let Some(style) = style {
            if style.bold {
                inlines = vec![Inline::Strong(inlines)];
            }
            if style.italic {
                inlines = vec![Inline::Emph(inlines)];
            }
        }
        if !inlines.is_empty() {
            contents.push(((row, col), inlines));
        }
    }
    let merges = parse_clipped_merges(root, ns, first_row, last_nonempty, first_col, last_col);
    let mut active: Vec<MergeRect> = Vec::new();
    let mut next_rect = 0usize;
    let mut raw_intervals: Vec<(usize, usize)> = Vec::new();
    let mut covered: Vec<(usize, usize)> = Vec::new();
    let mut rows = Vec::with_capacity(last_nonempty - first_row + 1);
    for row in first_row..=last_nonempty {
        active.retain(|rect| rect.row_end >= row);
        while next_rect < merges.rects.len() && merges.rects[next_rect].row_start <= row {
            let rect = merges.rects[next_rect];
            next_rect += 1;
            if rect.row_end >= row {
                active.push(rect);
            }
        }
        raw_intervals.clear();
        for rect in &active {
            if row == rect.row_start && rect.has_anchor_at_start {
                if rect.col_start < rect.col_end {
                    raw_intervals.push((rect.col_start + 1, rect.col_end));
                }
            } else {
                raw_intervals.push((rect.col_start, rect.col_end));
            }
        }
        raw_intervals.sort_cold();
        covered.clear();
        for &(start, end) in &raw_intervals {
            if let Some(last) = covered.last_mut()
                && start <= last.1.saturating_add(1)
            {
                last.1 = last.1.max(end);
            } else {
                covered.push((start, end));
            }
        }
        let mut cells = Vec::new();
        let mut iv_idx = 0usize;
        let mut col = first_col;
        while col <= last_col {
            while iv_idx < covered.len() && covered[iv_idx].1 < col {
                iv_idx += 1;
            }
            if iv_idx < covered.len() && col >= covered[iv_idx].0 {
                let end = covered[iv_idx].1;
                iv_idx += 1;
                match end.checked_add(1) {
                    Some(next) => {
                        col = next;
                        continue;
                    }
                    None => break,
                }
            }
            let (row_span, col_span) = merges
                .spans
                .binary_search_by_key(&(row, col), |&(pos, _)| pos)
                .ok()
                .map_or((1, 1), |idx| merges.spans[idx].1);
            cells.push(Cell {
                row_span: row_span as i64,
                col_span: col_span as i64,
                content: vec![Block::Plain(
                    contents
                        .binary_search_by_key(&(row, col), |&(k, _)| k)
                        .ok()
                        .map(|idx| std::mem::take(&mut contents[idx].1))
                        .unwrap_or_default(),
                )],
                ..Cell::default()
            });
            match col.checked_add(1) {
                Some(next) => col = next,
                None => break,
            }
        }
        rows.push(Row {
            cells,
            ..Row::default()
        });
    }
    Ok(Some(table(width, rows)))
}

/// Reads a cell of type `inlineStr`, which holds its text in `is` and not in
/// the shared strings. Only native mode reads it. Pandoc gives an empty cell.
fn inline_string(
    package: &Package<'_>,
    cell: &XmlElement,
    ns: &str,
    remaining_text: &mut u64,
) -> Result<Vec<Inline>> {
    let Some(item) = cell.child(ns, "is") else {
        return Ok(Vec::new());
    };
    let text = SharedText::from(shared_text(item, ns));
    *remaining_text = remaining_text
        .checked_sub(text.bytes)
        .ok_or_else(|| package.error("Cell text exceeds the output limit"))?;
    Ok(text_inlines(&text.text))
}

/// Returns the inlines of a boolean cell (`t="b"`): `TRUE` or `FALSE`, as
/// spreadsheet programs show them. Pandoc shows the number (`1.0`).
fn bool_inlines(value: &str) -> Vec<Inline> {
    match parse_excel_bool(value) {
        Some(true) => vec![Inline::Str(weavon_core::shared::text_from("TRUE"))],
        Some(false) => vec![Inline::Str(weavon_core::shared::text_from("FALSE"))],
        None => text_inlines(value),
    }
}

fn read_value(
    package: &Package<'_>,
    cell: &XmlElement,
    value: &str,
    strings: &[SharedText],
    remaining_text: &mut u64,
    native: bool,
) -> Result<Vec<Inline>> {
    let cell_type = cell.attr_unqualified("t");
    if cell_type == Some("s") {
        if let Some(shared) = lookup_shared_string(value, strings) {
            *remaining_text = remaining_text
                .checked_sub(shared.bytes)
                .ok_or_else(|| package.error("Shared strings exceed the output limit"))?;
            Ok(text_inlines(&shared.text))
        } else {
            Ok(Vec::new())
        }
    } else if (!native || cell_type != Some("str"))
        && let Some(number) = read_double(value)
    {
        Ok(vec![Inline::Str(weavon_core::shared::text_owned(
            show_double(number),
        ))])
    } else {
        Ok(text_inlines(value))
    }
}

fn number_lexeme(mut value: &str) -> (bool, &str) {
    value = value.trim();
    while let Some(inner) = value.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        value = inner.trim();
    }
    value
        .strip_prefix('-')
        .map_or((false, value), |digits| (true, digits.trim_start()))
}

fn radix_prefix(value: &str) -> (&str, u32) {
    if let Some(digits) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        (digits, 16)
    } else if let Some(digits) = value
        .strip_prefix("0o")
        .or_else(|| value.strip_prefix("0O"))
    {
        (digits, 8)
    } else {
        (value, 10)
    }
}

fn integer_digits(value: &str, radix: u32) -> bool {
    !value.is_empty() && value.chars().all(|digit| digit.is_digit(radix))
}

fn read_double(value: &str) -> Option<f64> {
    let (negative, value) = number_lexeme(value);
    let (digits, radix) = radix_prefix(value);
    let number = if radix != 10 {
        if !integer_digits(digits, radix) {
            return None;
        }
        // Keep the leading 53 bits and round once for larger integers.
        let mut bits = digits
            .chars()
            .flat_map(|digit| {
                let digit = digit.to_digit(radix).unwrap_or_default();
                (0..radix.trailing_zeros())
                    .rev()
                    .map(move |shift| (digit >> shift) & 1)
            })
            .skip_while(|bit| *bit == 0);
        let mut significand = 0u64;
        for bit in bits.by_ref().take(f64::MANTISSA_DIGITS as usize) {
            significand = (significand << 1) | u64::from(bit);
        }
        if let Some(round) = bits.next() {
            let mut exponent = 1;
            let mut sticky = false;
            for bit in bits {
                exponent += 1;
                if exponent > f64::MAX_EXP - f64::MANTISSA_DIGITS as i32 {
                    return Some(if negative {
                        f64::NEG_INFINITY
                    } else {
                        f64::INFINITY
                    });
                }
                sticky |= bit != 0;
            }
            if round != 0 && (sticky || significand & 1 != 0) {
                significand += 1;
            }
            significand as f64 * 2f64.powi(exponent)
        } else {
            significand as f64
        }
    } else if matches!(value, "NaN" | "Infinity") {
        value.parse().ok()?
    } else {
        let (mantissa, exponent) = value
            .split_once(['e', 'E'])
            .map_or((value, None), |(m, e)| (m, Some(e)));
        let (whole, fraction) = mantissa
            .split_once('.')
            .map_or((mantissa, None), |(w, f)| (w, Some(f)));
        if !integer_digits(whole, 10)
            || fraction.is_some_and(|f| !integer_digits(f, 10))
            || exponent
                .is_some_and(|e| !integer_digits(e.strip_prefix(['+', '-']).unwrap_or(e), 10))
        {
            return None;
        }
        value.parse().ok()?
    };
    Some(if negative { -number } else { number })
}

struct SharedText {
    text: String,
    bytes: u64,
}

impl From<String> for SharedText {
    fn from(text: String) -> Self {
        let mut count = 0;
        split_text(&text, |_| count += 1);
        let bytes = text
            .len()
            .saturating_add(count * std::mem::size_of::<Inline>()) as u64;
        Self { text, bytes }
    }
}

enum TextPart<'a> {
    Word(&'a str),
    Space,
    Break,
}

fn text_inlines(text: &str) -> Vec<Inline> {
    let mut result = Vec::new();
    split_text(text, |part| {
        result.push(match part {
            TextPart::Word(word) => Inline::Str(weavon_core::shared::text_from(word)),
            TextPart::Space => Inline::Space,
            TextPart::Break => Inline::SoftBreak,
        })
    });
    result
}

fn split_text<'a>(text: &'a str, mut emit: impl FnMut(TextPart<'a>)) {
    let mut word_start = 0;
    let mut whitespace = None;
    for (index, ch) in text.char_indices() {
        let separator = match ch {
            '\r' | '\n' => Some(TextPart::Break),
            ' ' | '\t' => Some(TextPart::Space),
            _ => None,
        };
        if let Some(separator) = separator {
            if whitespace.is_none() && word_start < index {
                emit(TextPart::Word(weavon_core::shared::str_range(
                    text, word_start, index,
                )));
            }
            if whitespace.is_none() || matches!(separator, TextPart::Break) {
                whitespace = Some(separator);
            }
        } else if let Some(separator) = whitespace.take() {
            emit(separator);
            word_start = index;
        }
    }
    if let Some(separator) = whitespace {
        emit(separator);
    } else if word_start < text.len() {
        emit(TextPart::Word(weavon_core::shared::str_from(
            text, word_start,
        )));
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::package::{R, RELS};
    use weavon_archive::zip::ArchiveWriter;

    const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

    fn build_workbook(sheet_xml: &str) -> Vec<u8> {
        let mut zip = ArchiveWriter::new();
        let parts = [
            (
                "_rels/.rels",
                format!(
                    r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/workbook.xml",
                format!(
                    r#"<workbook xmlns="{S}" xmlns:r="{R}"><sheets><sheet name="Sheet1" r:id="rId1"/></sheets></workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                format!(
                    r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
                ),
            ),
            ("xl/worksheets/sheet1.xml", sheet_xml.to_owned()),
        ];
        for (name, body) in parts {
            zip.write_deflated(name, body.as_bytes()).unwrap();
        }
        zip.finish().unwrap()
    }

    fn cell_text(cell: &Cell) -> String {
        cell.content
            .iter()
            .filter_map(|b| match b {
                Block::Plain(inlines) => Some(
                    inlines
                        .iter()
                        .filter_map(|i| match i {
                            Inline::Str(s) => Some(s.as_str()),
                            Inline::Space => Some(" "),
                            _ => None,
                        })
                        .collect::<String>(),
                ),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn extract_sheet_rows_preserves_worksheet_coordinates() {
        let xml = format!(
            r#"<worksheet xmlns="{S}"><sheetData>
<row r="4"><c r="C4" t="inlineStr"><is><t>Header</t></is></c></row>
<row r="5"><c r="C5" t="inlineStr"><is><t>Value</t></is></c></row>
</sheetData></worksheet>"#
        );
        let bytes = build_workbook(&xml);
        let mut ctx = Context::pure();

        let hit = extract_sheet_rows(&bytes, None, Some((4, 3, 5, 3)), None, &mut ctx, |hdr| {
            Ok((0..hdr.len()).collect())
        })
        .unwrap();
        let texts: Vec<Vec<String>> = hit
            .iter()
            .map(|r| r.cells.iter().map(cell_text).collect())
            .collect();
        assert_eq!(texts, vec![vec!["Header"], vec!["Value"]]);

        let miss = extract_sheet_rows(&bytes, None, Some((1, 1, 2, 1)), None, &mut ctx, |hdr| {
            Ok((0..hdr.len()).collect())
        })
        .unwrap();
        assert!(
            miss.is_empty(),
            "A1:A2 must be empty when only C4:C5 exists"
        );
    }

    #[test]
    fn extract_sheet_rows_applies_max_rows_and_cell_budget_before_allocating() {
        let mut sheet_rows = String::new();
        for r in 1..=50 {
            sheet_rows.push_str(&format!(
                r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}"><v>{}</v></c><c r="C{r}"><v>{}</v></c></row>"#,
                r * 2,
                r * 3
            ));
        }
        let xml =
            format!(r#"<worksheet xmlns="{S}"><sheetData>{sheet_rows}</sheetData></worksheet>"#);
        let bytes = build_workbook(&xml);

        // 50x3=150 cells would exceed max_table_cells=6, but max_rows=3 + 2 columns = 6 cells fits.
        let mut ctx = Context::pure();
        ctx.limits.max_table_cells = 6;
        let rows =
            extract_sheet_rows(&bytes, None, None, Some(3), &mut ctx, |_| Ok(vec![0, 2])).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(cell_text(&rows[0].cells[0]), "1.0");
        assert_eq!(cell_text(&rows[0].cells[1]), "3.0");
        assert_eq!(cell_text(&rows[2].cells[1]), "9.0");

        // 4 rows * 2 cols = 8 > 6 must fail cleanly.
        let err = extract_sheet_rows(&bytes, None, None, Some(4), &mut ctx, |_| Ok(vec![0, 2]))
            .unwrap_err();
        assert!(err.to_string().contains("max_table_cells"), "{err}");
    }

    #[test]
    fn extract_sheet_values_preserves_booleans_and_detects_truncation() {
        let xml = format!(
            r#"<worksheet xmlns="{S}"><sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>name</t></is></c><c r="B1" t="inlineStr"><is><t>active</t></is></c></row>
<row r="2"><c r="A2" t="inlineStr"><is><t>Alice</t></is></c><c r="B2" t="b"><v>1</v></c></row>
<row r="3"><c r="A3" t="inlineStr"><is><t>Bob</t></is></c><c r="B3" t="b"><v>0</v></c></row>
<row r="5"><c r="A5" t="inlineStr"><is><t>Carol</t></is></c><c r="B5" t="b"><v>0</v></c></row>
</sheetData></worksheet>"#
        );
        let bytes = build_workbook(&xml);
        let mut ctx = Context::pure();

        // Full sheet: booleans decoded as SheetValue::Bool and not truncated.
        let full = extract_sheet_values(&bytes, None, None, Some(10), None, &mut ctx).unwrap();
        assert!(!full.truncated);
        assert_eq!(full.rows[1][1], SheetValue::Bool(true));
        assert_eq!(full.rows[2][1], SheetValue::Bool(false));

        // Capping at 4 rows (row 4 is blank, row 5 has data): must report truncated=true!
        let capped = extract_sheet_values(&bytes, None, None, Some(4), None, &mut ctx).unwrap();
        assert!(capped.truncated);
        assert_eq!(capped.rows.len(), 3); // trailing blank row 4 trimmed

        // Range A1:B5 with max_rows=3 must also report truncated=true.
        let capped_range =
            extract_sheet_values(&bytes, None, Some((1, 1, 5, 2)), Some(3), None, &mut ctx)
                .unwrap();
        assert!(capped_range.truncated);
        assert_eq!(capped_range.rows.len(), 3);

        // extract_sheet_rows also renders t="b" as TRUE/FALSE in native mode.
        let rows = extract_sheet_rows(&bytes, None, Some((1, 1, 3, 2)), None, &mut ctx, |hdr| {
            Ok((0..hdr.len()).collect())
        })
        .unwrap();
        assert_eq!(cell_text(&rows[1].cells[1]), "TRUE");
        assert_eq!(cell_text(&rows[2].cells[1]), "FALSE");
    }

    fn build_workbook_with_strings(sheet_xml: &str, strings_xml: &str) -> Vec<u8> {
        let mut zip = ArchiveWriter::new();
        let parts = [
            (
                "_rels/.rels",
                format!(
                    r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/workbook.xml",
                format!(
                    r#"<workbook xmlns="{S}" xmlns:r="{R}"><sheets><sheet name="Sheet1" r:id="rId1"/></sheets></workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                format!(
                    r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{R}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#
                ),
            ),
            ("xl/worksheets/sheet1.xml", sheet_xml.to_owned()),
            (
                "xl/sharedStrings.xml",
                format!(r#"<sst xmlns="{S}">{strings_xml}</sst>"#),
            ),
        ];
        for (name, body) in parts {
            zip.write_deflated(name, body.as_bytes()).unwrap();
        }
        zip.finish().unwrap()
    }

    fn read_xlsx_table(bytes: &[u8], context: &mut Context) -> Result<Option<weavon_ast::Table>> {
        let doc = XlsxReader.read(bytes, &ReaderOptions::default(), context)?;
        Ok(doc.blocks.into_iter().find_map(|block| match block {
            Block::Table(table) => Some(*table),
            _ => None,
        }))
    }

    #[test]
    fn xlsx_merges_normal_overlap_out_of_bounds_and_cell_budget() {
        // 1. Normal 2x2 merge + horizontal merge in a 3x3 table.
        let normal_xml = format!(
            r#"<worksheet xmlns="{S}">
<sheetData>
  <row r="1"><c r="A1" t="inlineStr"><is><t>H1</t></is></c><c r="C1" t="inlineStr"><is><t>H3</t></is></c></row>
  <row r="2"><c r="C2" t="inlineStr"><is><t>R2C3</t></is></c></row>
  <row r="3"><c r="A3" t="inlineStr"><is><t>R3</t></is></c><c r="C3" t="inlineStr"><is><t>R3C3</t></is></c></row>
</sheetData>
<mergeCells count="2">
  <mergeCell ref="A1:B2"/>
  <mergeCell ref="A3:B3"/>
</mergeCells>
</worksheet>"#
        );
        let normal_table = read_xlsx_table(&build_workbook(&normal_xml), &mut Context::pure())
            .unwrap()
            .unwrap();
        assert_eq!(normal_table.col_specs.len(), 3);
        assert_eq!(normal_table.head.rows.len(), 1);
        assert_eq!(normal_table.head.rows[0].cells.len(), 2);
        assert_eq!(normal_table.head.rows[0].cells[0].row_span, 2);
        assert_eq!(normal_table.head.rows[0].cells[0].col_span, 2);
        assert_eq!(cell_text(&normal_table.head.rows[0].cells[0]), "H1");
        assert_eq!(cell_text(&normal_table.head.rows[0].cells[1]), "H3");
        assert_eq!(normal_table.bodies[0].body.len(), 2);
        assert_eq!(normal_table.bodies[0].body[0].cells.len(), 1);
        assert_eq!(cell_text(&normal_table.bodies[0].body[0].cells[0]), "R2C3");
        assert_eq!(normal_table.bodies[0].body[1].cells.len(), 2);
        assert_eq!(normal_table.bodies[0].body[1].cells[0].col_span, 2);
        assert_eq!(cell_text(&normal_table.bodies[0].body[1].cells[0]), "R3");

        // 2. Overlapping merges: B1 is covered by A1:B2 even though B1:C2 starts there.
        let overlap_xml = format!(
            r#"<worksheet xmlns="{S}">
<sheetData>
  <row r="1"><c r="A1" t="inlineStr"><is><t>A</t></is></c><c r="B1" t="inlineStr"><is><t>B</t></is></c><c r="C1" t="inlineStr"><is><t>C</t></is></c></row>
  <row r="2"><c r="A2" t="inlineStr"><is><t>D</t></is></c><c r="C2" t="inlineStr"><is><t>F</t></is></c></row>
</sheetData>
<mergeCells count="2">
  <mergeCell ref="A1:B2"/>
  <mergeCell ref="B1:C2"/>
</mergeCells>
</worksheet>"#
        );
        let overlap_table = read_xlsx_table(&build_workbook(&overlap_xml), &mut Context::pure())
            .unwrap()
            .unwrap();
        assert_eq!(overlap_table.head.rows[0].cells.len(), 1);
        assert_eq!(overlap_table.head.rows[0].cells[0].row_span, 2);
        assert_eq!(overlap_table.head.rows[0].cells[0].col_span, 2);
        assert_eq!(overlap_table.bodies[0].body[0].cells.len(), 0);

        // 3. Out-of-bounds merge span (huge A1:XFD1048576) clips to emitted table without OOM.
        let oob_xml = format!(
            r#"<worksheet xmlns="{S}">
<sheetData>
  <row r="1"><c r="A1" t="inlineStr"><is><t>Top</t></is></c><c r="B1" t="inlineStr"><is><t>Right</t></is></c></row>
  <row r="2"><c r="A2" t="inlineStr"><is><t>Bot</t></is></c><c r="B2" t="inlineStr"><is><t>Corner</t></is></c></row>
</sheetData>
<mergeCells count="1"><mergeCell ref="A1:XFD1048576"/></mergeCells>
</worksheet>"#
        );
        let oob_table = read_xlsx_table(&build_workbook(&oob_xml), &mut Context::pure())
            .unwrap()
            .unwrap();
        assert_eq!(oob_table.head.rows[0].cells.len(), 1);
        assert_eq!(oob_table.head.rows[0].cells[0].row_span, 2);
        assert_eq!(oob_table.head.rows[0].cells[0].col_span, 2);
        assert_eq!(oob_table.bodies[0].body[0].cells.len(), 0);

        // Empty sheet with gigantic merge produces no table and no allocation blowup.
        let empty_merge_xml = format!(
            r#"<worksheet xmlns="{S}">
<sheetData/>
<mergeCells count="1"><mergeCell ref="A1:XFD1048576"/></mergeCells>
</worksheet>"#
        );
        assert!(
            read_xlsx_table(&build_workbook(&empty_merge_xml), &mut Context::pure())
                .unwrap()
                .is_none()
        );

        // 4. Tight cell budget fails before merge work when implied grid exceeds max_table_cells.
        let tight_xml = format!(
            r#"<worksheet xmlns="{S}">
<sheetData>
  <row r="1"><c r="A1"><v>1</v></c></row>
  <row r="5"><c r="E5"><v>2</v></c></row>
</sheetData>
<mergeCells count="1"><mergeCell ref="A1:XFD1048576"/></mergeCells>
</worksheet>"#
        );
        let tight_bytes = build_workbook(&tight_xml);
        let mut ctx = Context::pure();
        ctx.limits.max_table_cells = 10;
        let err = read_xlsx_table(&tight_bytes, &mut ctx).unwrap_err();
        assert!(err.to_string().contains("cell limit"), "{err}");

        // Exact padding budget (25 - 2 = 23) succeeds and clips the huge merge to 5x5.
        ctx.limits.max_table_cells = 23;
        let ok_table = read_xlsx_table(&tight_bytes, &mut ctx).unwrap().unwrap();
        assert_eq!(ok_table.head.rows[0].cells[0].row_span, 5);
        assert_eq!(ok_table.head.rows[0].cells[0].col_span, 5);
    }

    #[test]
    fn extract_sheet_values_unifies_shared_string_radix_lookup_for_truncation() {
        let xml = format!(
            r#"<worksheet xmlns="{S}"><sheetData>
<row r="1"><c r="A1" t="s"><v>0x0</v></c></row>
<row r="2"><c r="A2" t="s"><v>0x1</v></c></row>
</sheetData></worksheet>"#
        );
        let bytes =
            build_workbook_with_strings(&xml, "<si><t>First</t></si><si><t>Second</t></si>");
        let mut ctx = Context::pure();
        let full = extract_sheet_values(&bytes, None, None, None, None, &mut ctx).unwrap();
        assert_eq!(
            full.rows,
            vec![
                vec![SheetValue::String("First".into())],
                vec![SheetValue::String("Second".into())],
            ]
        );
        assert!(!full.truncated);

        // Capping at 1 row must recognize row 2's `0x1` shared-string cell as nonempty.
        let capped = extract_sheet_values(&bytes, None, None, Some(1), None, &mut ctx).unwrap();
        assert_eq!(capped.rows, vec![vec![SheetValue::String("First".into())]]);
        assert!(capped.truncated);

        // Capping at 0 rows must also recognize row 1's `0x0` shared-string cell as nonempty.
        let zero = extract_sheet_values(&bytes, None, None, Some(0), None, &mut ctx).unwrap();
        assert!(zero.rows.is_empty());
        assert!(zero.truncated);
    }
}
