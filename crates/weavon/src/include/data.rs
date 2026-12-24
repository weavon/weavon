//! Live data table includes for `x_include` (`.csv`, `.tsv`, `.xlsx`, `.json`).

mod json;
pub(crate) use json::format_json_cell;
pub(super) use json::parse_json;

use weavon_ast::{
    Attr, Block, Caption, Cell, ColSpec, Inline, Row, Table, TableBody, TableFoot, TableHead,
};
use weavon_core::{Context, Error};

use crate::{BoxError, WeavonResult as Result};

use super::{Directive, Key, bad_directive, fail};

#[cfg(feature = "format-office")]
use std::{borrow::Cow, ops::ControlFlow};

#[cfg(feature = "format-office")]
use weavon_core::shared::{IntoText, parse_a1_range};

#[cfg(feature = "format-office")]
use crate::util::stringify_blocks;

/// Data formats supported directly as live tables in `x_include`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DataFormat {
    Csv,
    Tsv,
    Xlsx,
    Json,
}

impl DataFormat {
    /// Detects a live data table format from an explicit `format=` attribute
    /// or the file extension.
    pub(super) fn detect(path: &str, explicit: Option<&str>) -> Option<Self> {
        let name = match explicit {
            Some(fmt) => fmt.trim().to_ascii_lowercase(),
            None => path
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .unwrap_or_default(),
        };
        weavon_ast::match_name! { name.as_str(),
            "csv" => Some(Self::Csv),
            "tsv" => Some(Self::Tsv),
            "xlsx" => Some(Self::Xlsx),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

/// Outcome of loading a `.json` include.
pub(super) enum JsonOutcome {
    /// Converted to zero or one `Block::Table`.
    Blocks(Vec<Block>),
    /// Detected a Pandoc AST JSON document with no table attributes; fall back
    /// to the regular Pandoc JSON reader.
    PandocAst,
}

pub(super) fn check_delimited(text: &str, path: &str, context: &mut Context) -> Result<()> {
    if text.contains('\0') {
        return Err(bad_directive(
            context,
            path,
            "the CSV/TSV text contains a NUL character",
            "save the file as UTF-8 text",
        ));
    }
    Ok(())
}

/// Streams CSV or TSV text into a bounded Pandoc `Block::Table`.
///
/// Stops scanning as soon as `limit` rows (+ optional header) are read,
/// resolves `columns` on the first record so unselected cells are never
/// allocated, widens ragged rows instead of dropping extra columns, and
/// checks `max_table_cells` incrementally before allocating each row.
pub(super) fn parse_delimited(
    text: &str,
    format: DataFormat,
    spec: &Directive,
    path: &str,
    context: &mut Context,
) -> Result<Vec<Block>> {
    #[cfg(feature = "format-office")]
    {
        let has_header = has_header(spec, path, context)?;
        let limit = row_limit(spec, path, context)?;
        let max_rows = limit.map(|n| if has_header { n.saturating_add(1) } else { n });
        if max_rows == Some(0) {
            return Ok(Vec::new());
        }
        let max_cells = context.limits.max_table_cells;
        let max_fields_per_row = if spec.get(Key::Columns).is_some() {
            max_cells.max(16_384)
        } else {
            max_cells.max(1)
        };
        let mut rows: Vec<Row> = Vec::new();
        let mut selected: Option<Vec<usize>> = None;
        let mut max_width = 0usize;
        let mut refusal: Option<Refusal> = None;

        let mut read_row = |fields: &[Cow<'_, str>]| {
            let mut stop = |reason| {
                refusal = Some(reason);
                Err(Error::App(String::new().into_text()))
            };
            if rows.is_empty() && spec.get(Key::Columns).is_some() {
                let names = if has_header {
                    fields.iter().map(|f| f.trim().to_owned()).collect()
                } else {
                    vec![String::new(); fields.len()]
                };
                match select_columns(&names, has_header, spec) {
                    Ok(columns) => selected = Some(columns),
                    Err(reason) => return stop(reason),
                }
            }
            max_width = match &selected {
                Some(columns) => columns.len(),
                // Widen ragged rows instead of silently dropping extra columns.
                None => max_width.max(fields.len()),
            };
            if let Err(reason) = check_cell_limit(rows.len() + 1, max_width, max_cells) {
                return stop(reason);
            }
            let cell = |field: &Cow<'_, str>| weavon_tabular::parse_cell(field);
            let cells = match &selected {
                Some(columns) => columns
                    .iter()
                    .map(|&index| fields.get(index).map_or_else(Cell::default, cell))
                    .collect(),
                None => fields.iter().map(cell).collect(),
            };
            rows.push(Row {
                cells,
                ..Row::default()
            });
            if max_rows.is_some_and(|cap| rows.len() >= cap) {
                Ok(ControlFlow::Break(()))
            } else {
                Ok(ControlFlow::Continue(()))
            }
        };
        let scan_res = scan_rows(text, format, max_fields_per_row, &mut read_row);

        if let Some(reason) = refusal {
            return Err(refuse(context, path, reason));
        }
        if let Err(err) = scan_res {
            let code = if err.to_string().contains("limit") {
                "E_INCLUDE_BUDGET"
            } else {
                "E_INCLUDE_DIRECTIVE"
            };
            let help = "check the CSV/TSV syntax or reduce the table size";
            return Err(refuse(context, path, (code, err.to_string(), help)));
        }

        if rows.is_empty() || max_width == 0 {
            return Ok(Vec::new());
        }
        if selected.is_none() {
            for row in &mut rows {
                if row.cells.len() < max_width {
                    row.cells.resize_with(max_width, Cell::default);
                }
            }
        }
        Ok(vec![build_table(rows, max_width, has_header, spec)])
    }
    #[cfg(not(feature = "format-office"))]
    {
        let _ = (text, spec, path, context);
        let name = if format == DataFormat::Csv {
            "csv"
        } else {
            "tsv"
        };
        Err(Error::UnknownReader(name.into()).into())
    }
}

/// Parses an `.xlsx` workbook into a bounded Pandoc `Block::Table` using exact
/// 1-based worksheet coordinates.
pub(super) fn parse_xlsx(
    bytes: &[u8],
    spec: &Directive,
    path: &str,
    context: &mut Context,
) -> Result<Vec<Block>> {
    #[cfg(feature = "format-office")]
    {
        let has_header = has_header(spec, path, context)?;
        let limit = row_limit(spec, path, context)?;
        let max_rows = limit.map(|n| if has_header { n.saturating_add(1) } else { n });
        let range = match spec.get(Key::Range) {
            Some(range_str) => Some(parse_a1_range(range_str).ok_or_else(|| {
                bad_directive(
                    context,
                    path,
                    &weavon_ast::join_text!("invalid Excel range `", range_str, "`"),
                    "use A1 notation such as `A1:D20` or `B2`",
                )
            })?),
            None => None,
        };

        let mut refusal: Option<Refusal> = None;
        let result = sheet_rows(
            bytes,
            spec.get(Key::Sheet),
            range,
            max_rows,
            context,
            &mut |first_row| {
                let header_names = if has_header {
                    cell_texts(first_row)
                } else {
                    vec![String::new(); first_row.len()]
                };
                select_columns(&header_names, has_header, spec).map_err(|reason| {
                    refusal = Some(reason);
                    Error::App(String::new().into_text())
                })
            },
        );
        if let Some(reason) = refusal {
            return Err(refuse(context, path, reason));
        }
        let rows = result.map_err(|err| {
            let msg = err.to_string();
            let code = if msg.contains("limit") {
                "E_INCLUDE_BUDGET"
            } else {
                "E_INCLUDE_DIRECTIVE"
            };
            let help = if msg.contains("sheet `") {
                "specify a valid sheet name or 1-based sheet index"
            } else {
                "check that the file is a valid .xlsx workbook within table limits"
            };
            refuse(context, path, (code, msg, help))
        })?;
        let Some(first) = rows.first() else {
            return Ok(Vec::new());
        };
        let width = first.cells.len();
        if width == 0 {
            return Ok(Vec::new());
        }
        Ok(vec![build_table(rows, width, has_header, spec)])
    }
    #[cfg(not(feature = "format-office"))]
    {
        let _ = (bytes, spec, path, context);
        Err(Error::UnknownReader("xlsx".into()).into())
    }
}

/// Takes the fields of one record.
#[cfg(feature = "format-office")]
type OnRecord<'a, 'f> = dyn FnMut(&[Cow<'a, str>]) -> weavon_core::Result<ControlFlow<()>> + 'f;

/// Reads the records of CSV or TSV text.
#[cfg(feature = "format-office")]
pub(crate) fn scan_rows<'a>(
    text: &'a str,
    format: DataFormat,
    max_fields_per_row: usize,
    on_record: &mut OnRecord<'a, '_>,
) -> weavon_core::Result<()> {
    let (delimiter, quote) = match format {
        DataFormat::Tsv => (b'\t', None),
        _ => (b',', Some(b'"')),
    };
    let options = weavon_tabular::CsvOptions {
        delimiter,
        quote,
        keep_space: false,
    };
    weavon_tabular::scan_records(text, options, max_fields_per_row, on_record)
}

/// Reads the rows of one worksheet. `select` gives the columns to keep from
/// the first row.
#[cfg(feature = "format-office")]
pub(crate) fn sheet_rows(
    bytes: &[u8],
    sheet: Option<&str>,
    range: Option<(usize, usize, usize, usize)>,
    max_rows: Option<usize>,
    context: &mut Context,
    select: &mut dyn FnMut(&[Cell]) -> weavon_core::Result<Vec<usize>>,
) -> weavon_core::Result<Vec<Row>> {
    weavon_office::extract_sheet_rows(bytes, sheet, range, max_rows, context, select)
}

#[cfg(feature = "format-office")]
pub(crate) fn cell_texts(cells: &[Cell]) -> Vec<String> {
    cells
        .iter()
        .map(|cell| stringify_blocks(&cell.content).trim().to_owned())
        .collect()
}

/// The code, the problem and the help text of a table that the include
/// refuses.
type Refusal = (&'static str, String, &'static str);

fn refuse(context: &mut Context, path: &str, (code, problem, help): Refusal) -> BoxError {
    fail(
        context,
        code,
        weavon_ast::join_text!(path, ": ", problem),
        help,
    )
}

fn select_columns(
    headers: &[String],
    allow_names: bool,
    spec: &Directive,
) -> std::result::Result<Vec<usize>, Refusal> {
    let width = headers.len();
    let Some(raw) = spec.get(Key::Columns) else {
        return Ok((0..width).collect());
    };
    let mut selected = Vec::new();
    for part in raw.split(',') {
        let token = part.trim();
        if token.is_empty() {
            return Err((
                "E_INCLUDE_DIRECTIVE",
                weavon_ast::join_text!("empty entry in `columns` attribute `", raw, "`"),
                "list comma-separated column names or 1-based column numbers",
            ));
        }
        let name = headers.iter().position(|header| header == token);
        let found = name.filter(|_| allow_names).or_else(|| {
            let index = token.parse::<usize>().ok()?.checked_sub(1)?;
            (index < width).then_some(index)
        });
        let Some(index) = found else {
            return Err((
                "E_INCLUDE_DIRECTIVE",
                weavon_ast::join_text!("unknown column `", token, "` in `columns`"),
                "use a column header name or a 1-based column index",
            ));
        };
        selected.push(index);
    }
    Ok(selected)
}

fn check_cell_limit(
    rows: usize,
    cols: usize,
    max_cells: usize,
) -> std::result::Result<(), Refusal> {
    if rows.checked_mul(cols).is_some_and(|n| n <= max_cells) {
        return Ok(());
    }
    Err((
        "E_INCLUDE_BUDGET",
        format!("table ({rows}x{cols}) exceeds max_table_cells limit of {max_cells}"),
        "use `limit`, `columns`, or `range` to include a smaller slice",
    ))
}

fn build_table(rows: Vec<Row>, width: usize, has_header: bool, spec: &Directive) -> Block {
    let mut rows_iter = rows.into_iter();
    let head_rows = if has_header {
        rows_iter.next().into_iter().collect()
    } else {
        Vec::new()
    };
    let rows: Vec<Row> = rows_iter.collect();
    let caption = match spec
        .get(Key::Caption)
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        Some(text) => Caption {
            short: None,
            long: vec![Block::Plain(text_inlines(text))],
        },
        None => Caption::default(),
    };
    Block::Table(Box::new(Table {
        attr: Attr::new(spec.id.as_str(), Vec::new(), Vec::new()),
        caption,
        col_specs: vec![ColSpec::default(); width],
        head: TableHead {
            rows: head_rows,
            ..TableHead::default()
        },
        bodies: vec![TableBody {
            body: rows,
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    }))
}

/// Reads the attribute `header`, which is `true` by default.
fn has_header(spec: &Directive, path: &str, context: &mut Context) -> Result<bool> {
    let raw = spec.get(Key::Header).unwrap_or("true");
    let value = raw.trim();
    if value.eq_ignore_ascii_case("true") {
        Ok(true)
    } else if value.eq_ignore_ascii_case("false") {
        Ok(false)
    } else {
        Err(bad_directive(
            context,
            path,
            &weavon_ast::join_text!("`header` must be `true` or `false`, not `", raw, "`"),
            "use `true` or `false`",
        ))
    }
}

/// Reads the attribute `limit`, the largest number of rows without the header.
fn row_limit(spec: &Directive, path: &str, context: &mut Context) -> Result<Option<usize>> {
    let Some(raw) = spec.get(Key::Limit) else {
        return Ok(None);
    };
    raw.trim().parse::<usize>().map(Some).map_err(|_| {
        bad_directive(
            context,
            path,
            &weavon_ast::join_text!("`limit` must be a non-negative integer, not `", raw, "`"),
            "use a whole number such as `limit=20`",
        )
    })
}

fn text_cell(text: &str) -> Cell {
    let inlines = text_inlines(text);
    Cell {
        content: if inlines.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(inlines)]
        },
        ..Cell::default()
    }
}

fn text_inlines(text: &str) -> Vec<Inline> {
    let mut parts = Vec::new();
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        let mut in_space = false;
        let mut start = 0;
        for (pos, ch) in line.char_indices() {
            let space = matches!(ch, ' ' | '\t');
            if space != in_space {
                if in_space {
                    parts.push(Inline::Space);
                } else if pos > start
                    && let Some(seg) = line.get(start..pos)
                {
                    parts.push(Inline::Str(weavon_core::shared::text_from(seg)));
                }
                start = pos;
                in_space = space;
            }
        }
        if in_space {
            parts.push(Inline::Space);
        } else if start < line.len()
            && let Some(seg) = line.get(start..)
        {
            parts.push(Inline::Str(weavon_core::shared::text_from(seg)));
        }
        if lines.peek().is_some() {
            parts.push(Inline::LineBreak);
        }
    }
    parts
}
