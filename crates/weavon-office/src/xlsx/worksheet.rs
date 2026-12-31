use weavon_core::Error;

use super::*;
use crate::gather::Gather as _;

struct SheetWindow<'a> {
    cells: Vec<SheetCell<'a>>,
    start_row: usize,
    start_col: usize,
    end_row: usize,
    end_col: usize,
    truncated: bool,
}

impl<'a> SheetWindow<'a> {
    fn is_empty(&self) -> bool {
        self.start_row > self.end_row || self.start_col > self.end_col
    }

    fn row(&self, row: usize) -> &[SheetCell<'a>] {
        let start = self.cells.partition_point(|cell| cell.place.0 < row);
        let rest = self.cells.at(start..);
        rest.at(..rest.partition_point(|cell| cell.place.0 == row))
    }
}

fn cell_at<'c, 'a>(row: &'c [SheetCell<'a>], col: usize) -> Option<&'c SheetCell<'a>> {
    row.binary_search_by_key(&col, |cell| cell.place.1)
        .ok()
        .and_then(|at| row.get(at))
}

fn open_sheet<'a>(
    bytes: &'a [u8],
    sheet: Option<&str>,
    context: &Context,
) -> Result<Option<(Book<'a>, usize, String, String)>> {
    let book = Book::open(bytes, context)?;
    let sheets = &book.sheets;
    let Some(first) = sheets.first() else {
        return Ok(None);
    };
    let (sheet_idx, chosen) = match sheet.map(str::trim) {
        None => (0, first),
        Some(name) => {
            if let Some(found) = sheets
                .iter()
                .enumerate()
                .find(|(_, sheet)| sheet.name == name)
                .or_else(|| {
                    let number = weavon_data::parse_usize(name)?;
                    let idx = number.checked_sub(1)?;
                    sheets.get(idx).map(|s| (idx, s))
                })
            {
                found
            } else {
                let available: Vec<&str> = sheets.iter().map(|sheet| sheet.name.as_str()).collect();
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
    let sheet_name = chosen.name.clone();
    let path = book.sheet_path(Some(chosen.rel_id.as_deref().unwrap_or_default()))?;
    Ok(Some((book, sheet_idx, sheet_name, path)))
}

pub(super) fn lookup_shared_string<'a, T>(value: &str, strings: &'a [T]) -> Option<&'a T> {
    let (negative, digits) = number_lexeme(value);
    let (digits, radix) = radix_prefix(digits);
    integer_digits(digits, radix)
        .then(|| usize::from_str_radix(digits, radix).ok())
        .flatten()
        .filter(|index| !negative || *index == 0)
        .and_then(|index| strings.get(index))
}

fn cell_has_value(cell: &SheetCell<'_>, strings: &[SharedText]) -> bool {
    match cell.kind {
        CellKind::Inline => cell.item.as_ref().is_some_and(|item| !item.is_empty()),
        CellKind::Shared => {
            lookup_shared_string(&cell.value, strings).is_some_and(|shared| !shared.text.is_empty())
        }
        _ => !cell.value.is_empty(),
    }
}

fn cap_rows(cells: &mut Vec<SheetCell<'_>>, last_row: usize, strings: &[SharedText]) -> bool {
    let mut truncated = false;
    cells.retain(|cell| {
        let keep = cell.place.0 <= last_row;
        truncated = truncated || (!keep && cell_has_value(cell, strings));
        keep
    });
    truncated
}

fn sheet_window<'a>(
    cells: Option<Vec<SheetCell<'a>>>,
    strings: &[SharedText],
    range: Option<(usize, usize, usize, usize)>,
    max_rows: Option<usize>,
) -> SheetWindow<'a> {
    let mut cells = cells.unwrap_or_default();
    let last_row = |first: usize| match max_rows {
        Some(0) => 0,
        Some(rows) => first.saturating_add(rows - 1),
        None => usize::MAX,
    };
    if let Some((r1, c1, r2, c2)) = range {
        cells.retain(|cell| (r1..=r2).contains(&cell.place.0) && (c1..=c2).contains(&cell.place.1));
    }
    let mut truncated = cap_rows(
        &mut cells,
        last_row(range.map_or(usize::MAX, |range| range.0)),
        strings,
    );
    sort_keep_last(&mut cells, |cell| cell.place);
    let columns = cells.iter().map(|cell| cell.place.1);
    let (first_col, end_col) = (columns.clone().min(), columns.max().unwrap_or(0));
    let mut end_row = cells.last().map_or(0, |cell| cell.place.0);
    let (start_row, start_col) = if let Some((r1, c1, ..)) = range {
        (r1, c1)
    } else {
        let first_row = cells.first().map_or(1, |cell| cell.place.0);
        end_row = end_row.min(last_row(first_row));
        truncated |= cap_rows(&mut cells, end_row, strings);
        (first_row, first_col.unwrap_or(1))
    };
    SheetWindow {
        cells,
        start_row,
        start_col,
        end_row,
        end_col,
        truncated,
    }
}

fn check_width(width: usize, max_cells: usize) -> Result<()> {
    if width <= max_cells.max(16_384) {
        return Ok(());
    }
    Err(crate::BoxError::from(Error::App(
        weavon_core::shared::text_owned(weavon_data::concat4(
            "table width (",
            &weavon_data::usize_str(width),
            ") exceeds max_table_cells limit of ",
            &weavon_data::usize_str(max_cells),
        )),
    )))
}

fn check_cells(rows: usize, columns: usize, max_cells: usize) -> Result<()> {
    if rows
        .checked_mul(columns)
        .is_some_and(|cells| cells <= max_cells)
    {
        return Ok(());
    }
    Err(crate::BoxError::from(Error::App(
        weavon_core::shared::text_owned(weavon_data::concat_slices(&[
            "table (",
            &weavon_data::usize_str(rows),
            "x",
            &weavon_data::usize_str(columns),
            ") exceeds max_table_cells limit of ",
            &weavon_data::usize_str(max_cells),
        ])),
    )))
}

pub(super) fn extract_sheet_rows_inner<F>(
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
    let Some((mut book, sheet_idx, sheet_name, path)) = open_sheet(bytes, sheet, context)? else {
        return Ok(Vec::new());
    };
    let form = TextForm {
        breaks: book.native,
        strikes: false,
    };
    book.load(true, form)?;
    let part = book.package.read(&path)?;
    let (_, mut cells) = read_sheet(&book, &part, false)?;
    if book.native
        && let Some(ref mut occupied) = cells
    {
        sort_keep_last(occupied, |cell| cell.place);
        let mut warnings = Vec::new();
        book.resolve_sheet_formulas(sheet_idx, &sheet_name, occupied, &mut warnings)?;
        for warning in warnings {
            context.emit_diagnostic(warning);
        }
    }
    let window = sheet_window(cells, &book.strings, range, max_rows);
    if window.is_empty() {
        return Ok(Vec::new());
    }

    let width = window.end_col - window.start_col + 1;
    let max_cells = context.limits.max_table_cells;
    check_width(width, max_cells)?;

    // Decode only the first row in the selected window to resolve column selection.
    let first_row = window.row(window.start_row);
    let first_row_cells = (window.start_col..=window.end_col)
        .map(|col| decode_cell(&mut book, cell_at(first_row, col)))
        .try_gather()?;

    let selected = select_columns(&first_row_cells)?;
    if selected.is_empty() {
        return Ok(Vec::new());
    }

    let num_rows = window.end_row - window.start_row + 1;
    check_cells(num_rows, selected.len(), max_cells)?;

    let mut rows = Vec::with_capacity(num_rows);
    rows.push(Row {
        cells: selected
            .iter()
            .map(|&idx| first_row_cells.get(idx).cloned().unwrap_or_default())
            .collect(),
        ..Row::default()
    });
    for row_idx in (window.start_row + 1)..=window.end_row {
        let row = window.row(row_idx);
        let cells = selected
            .iter()
            .map(|&offset| decode_cell(&mut book, cell_at(row, window.start_col + offset)))
            .try_gather()?;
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

pub(super) fn extract_sheet_values_inner(
    bytes: &[u8],
    sheet: Option<&str>,
    range: Option<(usize, usize, usize, usize)>,
    max_rows: Option<usize>,
    max_columns: Option<usize>,
    context: &mut Context,
) -> Result<SheetTable> {
    let mut table = SheetTable {
        rows: Vec::new(),
        truncated: false,
    };
    let Some((mut book, sheet_idx, sheet_name, path)) = open_sheet(bytes, sheet, context)? else {
        return Ok(table);
    };
    book.load(false, TextForm::default())?;
    let part = book.package.read(&path)?;
    let (_, mut cells) = read_sheet(&book, &part, false)?;
    if book.native
        && let Some(ref mut occupied) = cells
    {
        sort_keep_last(occupied, |cell| cell.place);
        let mut warnings = Vec::new();
        book.resolve_sheet_formulas(sheet_idx, &sheet_name, occupied, &mut warnings)?;
        for warning in warnings {
            context.emit_diagnostic(warning);
        }
    }
    let window = sheet_window(cells, &book.strings, range, max_rows);
    table.truncated = window.truncated;
    if window.is_empty() {
        return Ok(table);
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
    check_width(width, max_cells)?;
    let num_rows = window.end_row - window.start_row + 1;
    check_cells(num_rows, width, max_cells)?;

    table.rows.reserve_exact(num_rows);
    for row_idx in window.start_row..=window.end_row {
        let row = window.row(row_idx);
        let values = (window.start_col..=window.end_col)
            .map(|col| {
                cell_at(row, col).map_or(Ok(SheetValue::Empty), |cell| {
                    decode_sheet_value(&mut book, cell)
                })
            })
            .try_gather()?;
        table.rows.push(values);
    }

    if range.is_none() {
        while table
            .rows
            .last()
            .is_some_and(|r| r.iter().all(|c| matches!(c, SheetValue::Empty)))
        {
            table.rows.pop();
        }
    }
    Ok(table)
}

pub(super) fn parse_excel_bool(value: &str) -> Option<bool> {
    weavon_ast::match_name! { value.trim(),
        "1" | "true" | "TRUE" => Some(true),
        "0" | "false" | "FALSE" => Some(false),
        _ => None,
    }
}

fn decode_sheet_value(book: &mut Book<'_>, cell: &SheetCell<'_>) -> Result<SheetValue> {
    let text = |text: String| {
        if text.is_empty() {
            SheetValue::Empty
        } else {
            SheetValue::String(text)
        }
    };
    let value = &*cell.value;
    Ok(match cell.kind {
        CellKind::Inline => match &cell.item {
            Some(item) => {
                let item = SharedText::from_item(item, TextForm::default());
                book.charge(item.bytes, "Cell text exceeds the output limit")?;
                text(item.text)
            }
            None => SheetValue::Empty,
        },
        CellKind::Bool => match parse_excel_bool(value) {
            Some(value) => SheetValue::Bool(value),
            None => text(value.to_owned()),
        },
        CellKind::Shared => match lookup_shared_string(value, &book.strings) {
            Some(shared) => {
                let (shown, bytes) = (shared.text.clone(), shared.bytes);
                book.charge(bytes, "Shared strings exceed the output limit")?;
                text(shown)
            }
            None => SheetValue::Empty,
        },
        CellKind::Number | CellKind::Formula | CellKind::Error | CellKind::Other => {
            book.charge(value.len() as u64, "Cell text exceeds the output limit")?;
            if !matches!(cell.kind, CellKind::Formula | CellKind::Error)
                && (is_shortest_decimal(value) || read_double(value).is_some())
            {
                SheetValue::Number(value.trim().to_owned())
            } else {
                text(value.to_owned())
            }
        }
    })
}

fn decode_cell(book: &mut Book<'_>, cell: Option<&SheetCell<'_>>) -> Result<Cell> {
    let Some(cell) = cell else {
        return Ok(Cell::default());
    };
    let inlines = book.unformatted_inlines(cell, true)?;
    let inlines = book.styled(cell, inlines);
    Ok(Cell {
        content: if inlines.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(inlines)]
        },
        ..Cell::default()
    })
}
