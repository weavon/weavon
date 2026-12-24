//! Reads the table of an included JSON file.

use std::collections::HashMap;

use weavon_ast::json::{JsonKind, JsonTape, JsonValue};
use weavon_ast::{Block, Cell, Row};
use weavon_core::Context;

use crate::WeavonResult as Result;
use crate::include::{Directive, Key, bad_directive};

use super::{
    JsonOutcome, Refusal, build_table, check_cell_limit, has_header, refuse, row_limit,
    select_columns, text_cell,
};

/// Parses JSON bytes via [`JsonTape::parse_with_max_values`] into a bounded
/// Pandoc `Block::Table`, or signals fallback to the Pandoc AST JSON reader.
pub(in crate::include) fn parse_json(
    bytes: &[u8],
    spec: &Directive,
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
        let problem = weavon_ast::join_text!("invalid JSON: ", err);
        let help = "check that the JSON file is well-formed and within size limits";
        refuse(context, path, (code, problem, help))
    })?;
    let root = tape.root();
    if !spec.has_table_attrs()
        && root.is_object()
        && root.lookup("pandoc-api-version").is_some()
        && root.lookup("blocks").is_some()
    {
        return Ok(JsonOutcome::PandocAst);
    }
    let pointer = spec.get(Key::Pointer).unwrap_or_default();
    let target = resolve_json_pointer(root, pointer)
        .map_err(|(problem, help)| bad_directive(context, path, &problem, help))?;
    let Some(mut items) = target.as_array() else {
        return Err(bad_directive(
            context,
            path,
            &weavon_ast::join_text!(
                "expected a JSON array for table data, found ",
                target.type_name()
            ),
            "point `pointer` to a JSON array of objects or array of arrays",
        ));
    };
    let has_header = has_header(spec, path, context)?;
    let limit = row_limit(spec, path, context)?;
    let Some(first) = items.next() else {
        return Ok(JsonOutcome::Blocks(Vec::new()));
    };
    if !first.is_object() && !first.is_array() {
        return Err(bad_directive(
            context,
            path,
            &weavon_ast::join_text!(
                "JSON array elements must be objects or arrays, found ",
                first.type_name()
            ),
            "use an array of objects or an array of arrays",
        ));
    }
    let header_rows = usize::from(has_header && first.is_array());
    let cap = limit.map_or(usize::MAX, |rows| rows.saturating_add(header_rows));
    if cap == 0 {
        return Ok(JsonOutcome::Blocks(Vec::new()));
    }
    let mut items_read = vec![first];
    items_read.extend(items.take(cap - 1));
    json_table(
        &items_read,
        has_header,
        spec,
        context.limits.max_table_cells,
    )
    .map(JsonOutcome::Blocks)
    .map_err(|reason| refuse(context, path, reason))
}

/// Makes the table of an array of objects or of an array of arrays, by the
/// kind of its first item. The keys of the objects are the columns, in the
/// order of their first use.
fn json_table(
    items: &[JsonValue<'_>],
    has_header: bool,
    spec: &Directive,
    max_cells: usize,
) -> std::result::Result<Vec<Block>, Refusal> {
    let objects = items.first().is_some_and(JsonValue::is_object);
    let mut names: Vec<String> = Vec::new();
    let mut columns_by_key: HashMap<&str, usize> = HashMap::new();
    let mut width = 0;
    for item in items {
        if objects != item.is_object() || !(objects || item.is_array()) {
            let (kind, help) = if objects {
                (
                    "Object and ",
                    "ensure all elements in the JSON array are objects",
                )
            } else {
                (
                    "Array and ",
                    "ensure all elements in the JSON array are arrays",
                )
            };
            let problem =
                weavon_ast::join_text!("JSON table array mixes ", kind, "", item.type_name());
            return Err(("E_INCLUDE_DIRECTIVE", problem, help));
        }
        width = width.max(item.len());
        for (key, _) in item.entries() {
            columns_by_key.entry(key).or_insert_with(|| {
                names.push(key.to_owned());
                names.len() - 1
            });
        }
    }
    if objects {
        width = names.len();
    } else if has_header && let Some(first) = items.first() {
        // The columns are known before the first row gets its cells.
        names = first
            .items()
            .map(|value| format_json_cell(value).trim().to_owned())
            .collect();
    }
    if width == 0 {
        return Ok(Vec::new());
    }
    names.resize(width, String::new());
    let selected = select_columns(&names, objects || has_header, spec)?;
    let key_rows = usize::from(objects && has_header);
    check_cell_limit(items.len() + key_rows, selected.len(), max_cells)?;

    let mut rows = Vec::with_capacity(items.len() + key_rows);
    let mut push_row = |text: &dyn Fn(usize) -> Option<String>| {
        let cell = |&column| text(column).map_or_else(Cell::default, |text| text_cell(&text));
        rows.push(Row {
            cells: selected.iter().map(cell).collect(),
            ..Row::default()
        });
    };
    if key_rows > 0 {
        push_row(&|column| names.get(column).cloned());
    }
    let mut values: Vec<Option<JsonValue<'_>>> = Vec::new();
    for item in items {
        values.clear();
        if objects {
            values.resize(width, None);
            for (key, value) in item.entries() {
                if let Some(slot) = columns_by_key
                    .get(key)
                    .and_then(|&column| values.get_mut(column))
                {
                    *slot = Some(value);
                }
            }
        } else {
            values.extend(item.items().map(Some));
        }
        push_row(&|column| values.get(column).copied().flatten().map(format_json_cell));
    }
    Ok(vec![build_table(rows, selected.len(), has_header, spec)])
}

/// Resolves an RFC 6901 JSON Pointer (`""` or `"/a/0/b~1c~0d"`) on `root`.
/// The error has the problem and the help text.
fn resolve_json_pointer<'t>(
    root: JsonValue<'t>,
    pointer: &str,
) -> std::result::Result<JsonValue<'t>, (String, &'static str)> {
    if pointer.is_empty() {
        return Ok(root);
    }
    let Some(rest) = pointer.strip_prefix('/') else {
        return Err((
            weavon_ast::join_text!(
                "invalid JSON Pointer `",
                pointer,
                "`: must be empty or start with `/`"
            ),
            "use RFC 6901 syntax such as `/rows` or `/data/0`",
        ));
    };
    let mut current = root;
    for raw_token in rest.split('/') {
        let Some(token) = unescape_pointer_token(raw_token) else {
            return Err((
                weavon_ast::join_text!("invalid escape in JSON Pointer `", pointer, "`"),
                "use `~1` for `/` and `~0` for `~`",
            ));
        };
        let next = match current.kind() {
            JsonKind::Object => current.lookup(&token).ok_or_else(|| {
                (
                    weavon_ast::join_text!("key `", token, "` not found"),
                    "check the object keys in the JSON file",
                )
            }),
            JsonKind::Array => match parse_rfc6901_index(&token) {
                Some(index) => current.items().nth(index).ok_or_else(|| {
                    (
                        weavon_ast::join_text!("index ", index, " out of bounds"),
                        "check the array length in the JSON file",
                    )
                }),
                None => Err((
                    weavon_ast::join_text!("invalid array index `", token, "`"),
                    "use a non-negative integer without leading zeros",
                )),
            },
            _ => {
                return Err((
                    weavon_ast::join_text!(
                        "JSON Pointer `",
                        pointer,
                        "` cannot traverse into ",
                        current.type_name()
                    ),
                    "check the JSON Pointer path",
                ));
            }
        };
        current = next.map_err(|(problem, help)| {
            (
                weavon_ast::join_text!("JSON Pointer `", pointer, "`: ", problem),
                help,
            )
        })?;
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
