//! Live data table includes for `x_include` (`.csv`, `.tsv`, `.xlsx`, `.json`).

use std::borrow::Cow;
use std::collections::HashMap;

use weavon_ast::json::{JsonKind, JsonTape, JsonValue};
use weavon_ast::{
    Attr, Block, Caption, Cell, ColSpec, Inline, Row, Table, TableBody, TableFoot, TableHead,
};
use weavon_core::{Context, Error};

use crate::WeavonResult as Result;

use super::fail;

#[cfg(feature = "format-office")]
use weavon_core::shared::parse_a1_range;

#[cfg(feature = "format-office")]
use crate::util::stringify_blocks;

/// Data formats supported directly as live tables in `x_include`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DataFormat {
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
        match name.as_str() {
            "csv" => Some(Self::Csv),
            "tsv" => Some(Self::Tsv),
            "xlsx" => Some(Self::Xlsx),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    pub(super) fn is_binary(self) -> bool {
        matches!(self, Self::Xlsx)
    }
}

/// Attributes of an include directive that control table extraction.
pub(super) struct TableSpec<'a> {
    pub(super) id: &'a str,
    pub(super) header: Option<&'a str>,
    pub(super) limit: Option<&'a str>,
    pub(super) columns: Option<&'a str>,
    pub(super) caption: Option<&'a str>,
    pub(super) sheet: Option<&'a str>,
    pub(super) range: Option<&'a str>,
    pub(super) pointer: Option<&'a str>,
}

impl TableSpec<'_> {
    pub(super) fn has_table_attrs(&self) -> bool {
        self.header.is_some()
            || self.limit.is_some()
            || self.columns.is_some()
            || self.caption.is_some()
            || self.sheet.is_some()
            || self.range.is_some()
            || self.pointer.is_some()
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

/// Decodes raw bytes of a CSV/TSV file, handling UTF-8 (with or without BOM),
/// UTF-16LE/BE (with BOM or NUL-interleaved ASCII without BOM), and rejecting
/// UTF-32 or invalid NUL-containing binary data cleanly.
pub(crate) fn decode_delimited_bytes<'a>(
    bytes: &'a [u8],
    path: &str,
    context: &mut Context,
) -> Result<Cow<'a, str>> {
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        if rest.contains(&0) {
            return Err(fail(
                context,
                "E_INCLUDE_DIRECTIVE",
                format!("{path}: CSV/TSV file contains NUL bytes after UTF-8 BOM"),
                "save the file as valid UTF-8 or UTF-16 text",
            ));
        }
        return Ok(match std::str::from_utf8(rest) {
            Ok(text) => Cow::Borrowed(text),
            Err(_) => Cow::Owned(String::from_utf8_lossy(rest).into_owned()),
        });
    }
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
    {
        return Err(fail(
            context,
            "E_INCLUDE_DIRECTIVE",
            format!("{path}: unsupported UTF-32 encoding in CSV/TSV include"),
            "convert the file to UTF-8 or UTF-16",
        ));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, false, path, context).map(Cow::Owned);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, true, path, context).map(Cow::Owned);
    }
    if bytes.contains(&0) {
        if let Some(big_endian) = detect_bomless_utf16(bytes) {
            return decode_utf16(bytes, big_endian, path, context).map(Cow::Owned);
        }
        return Err(fail(
            context,
            "E_INCLUDE_DIRECTIVE",
            format!("{path}: CSV/TSV file contains NUL bytes and is not valid UTF-16"),
            "save the file as UTF-8 or UTF-16 (with BOM)",
        ));
    }
    Ok(match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => Cow::Owned(String::from_utf8_lossy(bytes).into_owned()),
    })
}

fn detect_bomless_utf16(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 4 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let sample_len = bytes.len().min(256) & !1;
    let pairs = sample_len / 2;
    let mut even_nuls = 0usize;
    let mut odd_nuls = 0usize;
    let (pairs_slice, _) = bytes[..sample_len].as_chunks::<2>();
    for &[a, b] in pairs_slice {
        if a == 0 && b != 0 {
            even_nuls += 1;
        } else if b == 0 && a != 0 {
            odd_nuls += 1;
        }
    }
    if odd_nuls >= pairs / 2 && even_nuls == 0 {
        Some(false)
    } else if even_nuls >= pairs / 2 && odd_nuls == 0 {
        Some(true)
    } else {
        None
    }
}

fn decode_utf16(
    bytes: &[u8],
    big_endian: bool,
    path: &str,
    context: &mut Context,
) -> Result<String> {
    if !bytes.len().is_multiple_of(2) {
        return Err(fail(
            context,
            "E_INCLUDE_DIRECTIVE",
            format!("{path}: truncated UTF-16 byte stream (odd byte length)"),
            "re-save the file as valid UTF-16 or UTF-8",
        ));
    }
    let (chunks, _) = bytes.as_chunks::<2>();
    let units = chunks.iter().map(|&pair| {
        if big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        }
    });
    let mut out = String::with_capacity(bytes.len() / 2);
    for ch in char::decode_utf16(units) {
        match ch {
            Ok('\0') => {
                return Err(fail(
                    context,
                    "E_INCLUDE_DIRECTIVE",
                    format!("{path}: UTF-16 CSV/TSV file contains embedded NUL character"),
                    "remove NUL characters or save as clean UTF-8/UTF-16",
                ));
            }
            Ok(c) => out.push(c),
            Err(_) => {
                return Err(fail(
                    context,
                    "E_INCLUDE_DIRECTIVE",
                    format!("{path}: invalid UTF-16 surrogate sequence"),
                    "re-save the file as valid UTF-16 or UTF-8",
                ));
            }
        }
    }
    Ok(out)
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
    spec: &TableSpec<'_>,
    path: &str,
    context: &mut Context,
) -> Result<Vec<Block>> {
    #[cfg(feature = "format-office")]
    {
        use std::ops::ControlFlow;

        let (delimiter, quote) = match format {
            DataFormat::Csv => (b',', Some(b'"')),
            DataFormat::Tsv => (b'\t', None),
            _ => return Err(Error::UnknownReader("tabular".into()).into()),
        };
        let has_header = parse_bool_attr(spec.header, true, path, "header", context)?;
        let limit = parse_usize_attr(spec.limit, path, "limit", context)?;
        let max_rows = limit.map(|n| if has_header { n.saturating_add(1) } else { n });
        if max_rows == Some(0) {
            return Ok(Vec::new());
        }
        let max_cells = context.limits.max_table_cells;
        let max_fields_per_row = if spec.columns.is_some() {
            max_cells.max(16_384)
        } else {
            max_cells.max(1)
        };
        let options = weavon_tabular::CsvOptions {
            delimiter,
            quote,
            keep_space: false,
        };

        let mut rows: Vec<Row> = Vec::new();
        let mut selected: Option<Vec<usize>> = None;
        let mut max_width = 0usize;
        let mut diag_err: Option<(&'static str, String, &'static str)> = None;

        let scan_res = weavon_tabular::scan_records(text, options, max_fields_per_row, |fields| {
            let next_rows = rows.len() + 1;
            if rows.is_empty() {
                if spec.columns.is_some() {
                    let header_names: Vec<String> = if has_header {
                        fields.iter().map(|f| f.trim().to_owned()).collect()
                    } else {
                        vec![String::new(); fields.len()]
                    };
                    let sel = match select_column_indices_raw(
                        &header_names,
                        has_header,
                        spec.columns,
                        path,
                    ) {
                        Ok(sel) => sel,
                        Err((msg, help)) => {
                            diag_err = Some(("E_INCLUDE_DIRECTIVE", msg, help));
                            return Err(Error::App(String::new().into()));
                        }
                    };
                    if let Err(msg) = check_cell_limit_raw(next_rows, sel.len(), max_cells, path) {
                        diag_err = Some((
                            "E_INCLUDE_BUDGET",
                            msg,
                            "use `limit`, `columns`, or `range` to include a smaller slice",
                        ));
                        return Err(Error::App(String::new().into()));
                    }
                    let cells = sel
                        .iter()
                        .map(|&idx| {
                            fields
                                .get(idx)
                                .map_or_else(Cell::default, |f| weavon_tabular::parse_cell(f))
                        })
                        .collect();
                    max_width = sel.len();
                    selected = Some(sel);
                    rows.push(Row {
                        cells,
                        ..Row::default()
                    });
                } else {
                    max_width = fields.len();
                    if let Err(msg) = check_cell_limit_raw(next_rows, max_width, max_cells, path) {
                        diag_err = Some((
                            "E_INCLUDE_BUDGET",
                            msg,
                            "use `limit`, `columns`, or `range` to include a smaller slice",
                        ));
                        return Err(Error::App(String::new().into()));
                    }
                    let cells = fields
                        .iter()
                        .map(|f| weavon_tabular::parse_cell(f))
                        .collect();
                    rows.push(Row {
                        cells,
                        ..Row::default()
                    });
                }
            } else if let Some(ref sel) = selected {
                if let Err(msg) = check_cell_limit_raw(next_rows, sel.len(), max_cells, path) {
                    diag_err = Some((
                        "E_INCLUDE_BUDGET",
                        msg,
                        "use `limit`, `columns`, or `range` to include a smaller slice",
                    ));
                    return Err(Error::App(String::new().into()));
                }
                let cells = sel
                    .iter()
                    .map(|&idx| {
                        fields
                            .get(idx)
                            .map_or_else(Cell::default, |f| weavon_tabular::parse_cell(f))
                    })
                    .collect();
                rows.push(Row {
                    cells,
                    ..Row::default()
                });
            } else {
                // Widen ragged rows instead of silently dropping extra columns.
                max_width = max_width.max(fields.len());
                if let Err(msg) = check_cell_limit_raw(next_rows, max_width, max_cells, path) {
                    diag_err = Some((
                        "E_INCLUDE_BUDGET",
                        msg,
                        "use `limit`, `columns`, or `range` to include a smaller slice",
                    ));
                    return Err(Error::App(String::new().into()));
                }
                let cells = fields
                    .iter()
                    .map(|f| weavon_tabular::parse_cell(f))
                    .collect();
                rows.push(Row {
                    cells,
                    ..Row::default()
                });
            }

            if max_rows.is_some_and(|cap| rows.len() >= cap) {
                Ok(ControlFlow::Break(()))
            } else {
                Ok(ControlFlow::Continue(()))
            }
        });

        if let Some((code, msg, help)) = diag_err {
            return Err(fail(context, code, msg, help));
        }
        if let Err(err) = scan_res {
            let code = if err.to_string().contains("limit") {
                "E_INCLUDE_BUDGET"
            } else {
                "E_INCLUDE_DIRECTIVE"
            };
            return Err(fail(
                context,
                code,
                format!("{path}: {err}"),
                "check the CSV/TSV syntax or reduce the table size",
            ));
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
    spec: &TableSpec<'_>,
    path: &str,
    context: &mut Context,
) -> Result<Vec<Block>> {
    #[cfg(feature = "format-office")]
    {
        let has_header = parse_bool_attr(spec.header, true, path, "header", context)?;
        let limit = parse_usize_attr(spec.limit, path, "limit", context)?;
        let max_rows = limit.map(|n| if has_header { n.saturating_add(1) } else { n });
        let range = match spec.range {
            Some(range_str) => Some(parse_a1_range(range_str).ok_or_else(|| {
                fail(
                    context,
                    "E_INCLUDE_DIRECTIVE",
                    format!("{path}: invalid Excel range `{range_str}`"),
                    "use A1 notation such as `A1:D20` or `B2`",
                )
            })?),
            None => None,
        };

        let mut col_err: Option<(String, &'static str)> = None;
        let result = weavon_office::extract_sheet_rows(
            bytes,
            spec.sheet,
            range,
            max_rows,
            context,
            |first_row| {
                let header_names: Vec<String> = if has_header {
                    first_row
                        .iter()
                        .map(|c| stringify_blocks(&c.content).trim().to_owned())
                        .collect()
                } else {
                    vec![String::new(); first_row.len()]
                };
                match select_column_indices_raw(&header_names, has_header, spec.columns, path) {
                    Ok(selected) => Ok(selected),
                    Err((msg, help)) => {
                        col_err = Some((msg, help));
                        Err(Error::App(String::new().into()))
                    }
                }
            },
        );
        if let Some((msg, help)) = col_err {
            return Err(fail(context, "E_INCLUDE_DIRECTIVE", msg, help));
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
            fail(context, code, format!("{path}: {msg}"), help)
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

/// Parses JSON bytes via [`JsonTape::parse_with_max_values`] into a bounded
/// Pandoc `Block::Table`, or signals fallback to the Pandoc AST JSON reader.
pub(super) fn parse_json(
    bytes: &[u8],
    spec: &TableSpec<'_>,
    path: &str,
    context: &mut Context,
) -> Result<JsonOutcome> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let max_values = context
        .limits
        .max_table_cells
        .saturating_mul(8)
        .clamp(1_024, 2_000_000);
    let tape = JsonTape::parse_with_max_values(bytes, max_values).map_err(|err| {
        let code = if err.is_too_many_values() || err.is_too_deep() {
            "E_INCLUDE_BUDGET"
        } else {
            "E_INCLUDE_DIRECTIVE"
        };
        fail(
            context,
            code,
            format!("{path}: invalid JSON: {err}"),
            "check that the JSON file is well-formed and within size limits",
        )
    })?;
    let root = tape.root();
    if !spec.has_table_attrs()
        && root.is_object()
        && root.lookup("pandoc-api-version").is_some()
        && root.lookup("blocks").is_some()
    {
        return Ok(JsonOutcome::PandocAst);
    }
    let target = match spec.pointer {
        Some(ptr) => resolve_json_pointer(root, ptr, path, context)?,
        None => root,
    };
    let Some(mut items) = target.as_array() else {
        return Err(fail(
            context,
            "E_INCLUDE_DIRECTIVE",
            format!(
                "{path}: expected a JSON array for table data, found {}",
                target.type_name()
            ),
            "point `pointer` to a JSON array of objects or array of arrays",
        ));
    };
    let has_header = parse_bool_attr(spec.header, true, path, "header", context)?;
    let limit = parse_usize_attr(spec.limit, path, "limit", context)?;
    let max_cells = context.limits.max_table_cells;

    let Some(first) = items.next() else {
        return Ok(JsonOutcome::Blocks(Vec::new()));
    };

    match first.kind() {
        JsonKind::Object => {
            if limit == Some(0) {
                return Ok(JsonOutcome::Blocks(Vec::new()));
            }
            let cap = limit.unwrap_or(usize::MAX);
            let mut slice = Vec::new();
            slice.push(first);
            for item in items.take(cap.saturating_sub(1)) {
                slice.push(item);
            }
            let mut keys: Vec<String> = Vec::new();
            let mut key_index: HashMap<&str, usize> = HashMap::new();
            for item in &slice {
                if !item.is_object() {
                    return Err(fail(
                        context,
                        "E_INCLUDE_DIRECTIVE",
                        format!(
                            "{path}: JSON table array mixes Object and {}",
                            item.type_name()
                        ),
                        "ensure all elements in the JSON array are objects",
                    ));
                }
                for (k, _) in item.entries() {
                    if !key_index.contains_key(k) {
                        key_index.insert(k, keys.len());
                        keys.push(k.to_owned());
                    }
                }
            }
            if keys.is_empty() {
                return Ok(JsonOutcome::Blocks(Vec::new()));
            }
            let selected = select_column_indices(&keys, true, spec.columns, path, context)?;
            let total_rows = slice.len() + usize::from(has_header);
            check_cell_limit(total_rows, selected.len(), max_cells, path, context)?;

            // Map only selected key names to their projected slot positions.
            let mut selected_slots: Vec<(&str, Vec<usize>)> = Vec::with_capacity(selected.len());
            for (slot, &key_idx) in selected.iter().enumerate() {
                let Some(key) = keys.get(key_idx).map(String::as_str) else {
                    continue;
                };
                match selected_slots.binary_search_by(|(k, _)| (*k).cmp(key)) {
                    Ok(i) => {
                        if let Some((_, slots)) = selected_slots.get_mut(i) {
                            slots.push(slot);
                        }
                    }
                    Err(i) => selected_slots.insert(i, (key, vec![slot])),
                }
            }

            let mut rows = Vec::with_capacity(total_rows);
            if has_header {
                let cells = selected
                    .iter()
                    .map(|&idx| text_cell(keys.get(idx).map_or("", String::as_str)))
                    .collect();
                rows.push(Row {
                    cells,
                    ..Row::default()
                });
            }
            for item in &slice {
                let mut cells = vec![Cell::default(); selected.len()];
                for (k, v) in item.entries() {
                    if let Ok(i) = selected_slots.binary_search_by(|(key, _)| (*key).cmp(k))
                        && let Some((_, slots)) = selected_slots.get(i)
                    {
                        let rendered = text_cell(&format_json_cell(v));
                        for &slot in slots {
                            if let Some(cell) = cells.get_mut(slot) {
                                *cell = rendered.clone();
                            }
                        }
                    }
                }
                rows.push(Row {
                    cells,
                    ..Row::default()
                });
            }
            let table = build_table(rows, selected.len(), has_header, spec);
            Ok(JsonOutcome::Blocks(vec![table]))
        }
        JsonKind::Array => {
            let max_rows = match limit {
                Some(n) if has_header => n.saturating_add(1),
                Some(n) => n,
                None => usize::MAX,
            };
            if max_rows == 0 {
                return Ok(JsonOutcome::Blocks(Vec::new()));
            }
            let mut slice = Vec::new();
            slice.push(first);
            for item in items.take(max_rows.saturating_sub(1)) {
                slice.push(item);
            }
            let mut width = 0usize;
            for item in &slice {
                if !item.is_array() {
                    return Err(fail(
                        context,
                        "E_INCLUDE_DIRECTIVE",
                        format!(
                            "{path}: JSON table array mixes Array and {}",
                            item.type_name()
                        ),
                        "ensure all elements in the JSON array are arrays",
                    ));
                }
                width = width.max(item.len());
            }
            if width == 0 {
                return Ok(JsonOutcome::Blocks(Vec::new()));
            }
            // Resolve selected columns BEFORE allocating any row slots.
            let mut header_names = if has_header && let Some(first_row) = slice.first() {
                first_row
                    .items()
                    .map(|val| format_json_cell(val).trim().to_owned())
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            header_names.resize(width, String::new());
            let selected =
                select_column_indices(&header_names, has_header, spec.columns, path, context)?;
            check_cell_limit(slice.len(), selected.len(), max_cells, path, context)?;

            let mut col_slots: Vec<Vec<usize>> = vec![Vec::new(); width];
            for (slot, &col_idx) in selected.iter().enumerate() {
                if let Some(slots) = col_slots.get_mut(col_idx) {
                    slots.push(slot);
                }
            }

            let mut rows = Vec::with_capacity(slice.len());
            for item in &slice {
                let mut cells = vec![Cell::default(); selected.len()];
                for (col_idx, val) in item.items().enumerate() {
                    if let Some(slots) = col_slots.get(col_idx)
                        && !slots.is_empty()
                    {
                        let rendered = text_cell(&format_json_cell(val));
                        for &slot in slots {
                            if let Some(cell) = cells.get_mut(slot) {
                                *cell = rendered.clone();
                            }
                        }
                    }
                }
                rows.push(Row {
                    cells,
                    ..Row::default()
                });
            }
            let table = build_table(rows, selected.len(), has_header, spec);
            Ok(JsonOutcome::Blocks(vec![table]))
        }
        _ => Err(fail(
            context,
            "E_INCLUDE_DIRECTIVE",
            format!(
                "{path}: JSON array elements must be objects or arrays, found {}",
                first.type_name()
            ),
            "use an array of objects or an array of arrays",
        )),
    }
}

/// Resolves an RFC 6901 JSON Pointer (`""` or `"/a/0/b~1c~0d"`) on `root`.
fn resolve_json_pointer<'t>(
    root: JsonValue<'t>,
    pointer: &str,
    path: &str,
    context: &mut Context,
) -> Result<JsonValue<'t>> {
    if pointer.is_empty() {
        return Ok(root);
    }
    let Some(rest) = pointer.strip_prefix('/') else {
        return Err(fail(
            context,
            "E_INCLUDE_DIRECTIVE",
            format!("{path}: invalid JSON Pointer `{pointer}`: must be empty or start with `/`"),
            "use RFC 6901 syntax such as `/rows` or `/data/0`",
        ));
    };
    let mut current = root;
    for raw_token in rest.split('/') {
        let token = unescape_pointer_token(raw_token).ok_or_else(|| {
            fail(
                context,
                "E_INCLUDE_DIRECTIVE",
                format!("{path}: invalid escape in JSON Pointer `{pointer}`"),
                "use `~1` for `/` and `~0` for `~`",
            )
        })?;
        match current.kind() {
            JsonKind::Object => {
                current = current.lookup(&token).ok_or_else(|| {
                    fail(
                        context,
                        "E_INCLUDE_DIRECTIVE",
                        format!("{path}: JSON Pointer `{pointer}`: key `{token}` not found"),
                        "check the object keys in the JSON file",
                    )
                })?;
            }
            JsonKind::Array => {
                let idx = parse_rfc6901_index(&token).ok_or_else(|| {
                    fail(
                        context,
                        "E_INCLUDE_DIRECTIVE",
                        format!("{path}: JSON Pointer `{pointer}`: invalid array index `{token}`"),
                        "use a non-negative integer without leading zeros",
                    )
                })?;
                current = current.items().nth(idx).ok_or_else(|| {
                    fail(
                        context,
                        "E_INCLUDE_DIRECTIVE",
                        format!("{path}: JSON Pointer `{pointer}`: index {idx} out of bounds"),
                        "check the array length in the JSON file",
                    )
                })?;
            }
            _ => {
                return Err(fail(
                    context,
                    "E_INCLUDE_DIRECTIVE",
                    format!(
                        "{path}: JSON Pointer `{pointer}` cannot traverse into {}",
                        current.type_name()
                    ),
                    "check the JSON Pointer path",
                ));
            }
        }
    }
    Ok(current)
}

/// Unescapes one RFC 6901 reference token (`~1` -> `/`, `~0` -> `~`).
/// Rejects malformed `~` sequences.
fn unescape_pointer_token(token: &str) -> Option<String> {
    if !token.contains('~') {
        return Some(token.to_owned());
    }
    let mut out = String::with_capacity(token.len());
    let mut chars = token.chars();
    while let Some(ch) = chars.next() {
        if ch == '~' {
            match chars.next()? {
                '0' => out.push('~'),
                '1' => out.push('/'),
                _ => return None,
            }
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

/// Parses an RFC 6901 array index (`"0"` or `[1-9][0-9]*`).
fn parse_rfc6901_index(token: &str) -> Option<usize> {
    if token == "0" {
        return Some(0);
    }
    let bytes = token.as_bytes();
    if bytes.is_empty() || bytes[0] == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    token.parse().ok()
}

/// Formats a [`JsonValue`] cleanly as cell text.
pub(crate) fn format_json_cell(value: JsonValue<'_>) -> String {
    match value.kind() {
        JsonKind::Null => String::new(),
        JsonKind::Bool(true) => "true".to_owned(),
        JsonKind::Bool(false) => "false".to_owned(),
        JsonKind::Number(n) => n.to_owned(),
        JsonKind::String(s) => s.to_owned(),
        JsonKind::Array | JsonKind::Object => value.to_compact_json(),
    }
}

fn select_column_indices_raw(
    headers: &[String],
    allow_names: bool,
    columns: Option<&str>,
    path: &str,
) -> std::result::Result<Vec<usize>, (String, &'static str)> {
    let width = headers.len();
    let Some(raw) = columns else {
        return Ok((0..width).collect());
    };
    let mut selected = Vec::new();
    for part in raw.split(',') {
        let token = part.trim();
        if token.is_empty() {
            return Err((
                format!("{path}: empty entry in `columns` attribute `{raw}`"),
                "list comma-separated column names or 1-based column numbers",
            ));
        }
        let found = if allow_names && let Some(idx) = headers.iter().position(|h| h == token) {
            Some(idx)
        } else if let Ok(one_based) = token.parse::<usize>()
            && one_based >= 1
            && one_based <= width
        {
            Some(one_based - 1)
        } else {
            None
        };
        match found {
            Some(idx) => selected.push(idx),
            None => {
                return Err((
                    format!("{path}: unknown column `{token}` in `columns`"),
                    "use a column header name or a 1-based column index",
                ));
            }
        }
    }
    if selected.is_empty() {
        return Err((
            format!("{path}: `columns` must select at least one column"),
            "specify one or more column names or 1-based indices",
        ));
    }
    Ok(selected)
}

fn select_column_indices(
    headers: &[String],
    allow_names: bool,
    columns: Option<&str>,
    path: &str,
    context: &mut Context,
) -> Result<Vec<usize>> {
    select_column_indices_raw(headers, allow_names, columns, path)
        .map_err(|(msg, help)| fail(context, "E_INCLUDE_DIRECTIVE", msg, help))
}

fn check_cell_limit_raw(
    rows: usize,
    cols: usize,
    max_cells: usize,
    path: &str,
) -> std::result::Result<(), String> {
    let total = rows.checked_mul(cols);
    if total.is_none_or(|n| n > max_cells) {
        return Err(format!(
            "{path}: table ({rows}x{cols}) exceeds max_table_cells limit of {max_cells}"
        ));
    }
    Ok(())
}

fn check_cell_limit(
    rows: usize,
    cols: usize,
    max_cells: usize,
    path: &str,
    context: &mut Context,
) -> Result<()> {
    check_cell_limit_raw(rows, cols, max_cells, path).map_err(|msg| {
        fail(
            context,
            "E_INCLUDE_BUDGET",
            msg,
            "use `limit`, `columns`, or `range` to include a smaller slice",
        )
    })
}

fn build_table(rows: Vec<Row>, width: usize, has_header: bool, spec: &TableSpec<'_>) -> Block {
    let mut rows_iter = rows.into_iter();
    let head_rows = if has_header {
        rows_iter.next().into_iter().collect()
    } else {
        Vec::new()
    };
    let rows: Vec<Row> = rows_iter.collect();
    let caption = match spec.caption.map(str::trim).filter(|c| !c.is_empty()) {
        Some(text) => Caption {
            short: None,
            long: vec![Block::Plain(text_inlines(text))],
        },
        None => Caption::default(),
    };
    Block::Table(Box::new(Table {
        attr: Attr::new(spec.id, Vec::new(), Vec::new()),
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

fn parse_bool_attr(
    value: Option<&str>,
    default: bool,
    path: &str,
    name: &str,
    context: &mut Context,
) -> Result<bool> {
    let Some(raw) = value else {
        return Ok(default);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(fail(
            context,
            "E_INCLUDE_DIRECTIVE",
            format!("{path}: `{name}` must be `true` or `false`, not `{raw}`"),
            "use `true` or `false`",
        )),
    }
}

fn parse_usize_attr(
    value: Option<&str>,
    path: &str,
    name: &str,
    context: &mut Context,
) -> Result<Option<usize>> {
    let Some(raw) = value else {
        return Ok(None);
    };
    raw.trim().parse::<usize>().map(Some).map_err(|_| {
        fail(
            context,
            "E_INCLUDE_DIRECTIVE",
            format!("{path}: `{name}` must be a non-negative integer, not `{raw}`"),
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
