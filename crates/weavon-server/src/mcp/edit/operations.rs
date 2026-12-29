use super::{Args, Context, Edited, McpServer, ToolError, is_docx, replace};
use crate::mcp::{handlers::input_format, tools::Out};
use weavon::ast::json::JsonValue;

pub(super) struct Text<'a> {
    pub old: &'a str,
    pub new: &'a str,
    pub at: Option<&'a str>,
    pub all: bool,
}

pub(super) enum Change {
    Applied(Edited),
    #[cfg(feature = "office-edit")]
    Ask(Out),
}

fn only(op: JsonValue<'_>, keys: &[&str]) -> Result<(), ToolError> {
    if !op.is_object()
        || op
            .entries()
            .any(|(name, _)| name != "op" && !keys.contains(&name))
    {
        return Err(ToolError::option("Unknown operation field."));
    }
    Ok(())
}

fn one<'a>(part: Option<&'a str>, other: Option<&'a str>) -> Result<Option<&'a str>, ToolError> {
    if part.is_some() && other.is_some() {
        return Err(ToolError::option("Give the selection once."));
    }
    Ok(part.or(other))
}

impl McpServer {
    pub(super) fn operations(
        &self,
        a: Args<'_>,
        path: &str,
        bytes: &[u8],
        at: Option<&str>,
        cx: &mut Context,
    ) -> Result<Change, ToolError> {
        let Some(ops) = a.0.and_then(|v| v.lookup("ops")) else {
            let text = Text {
                old: a.need("old")?,
                new: a.need("new")?,
                at: one(at, a.str("address"))?,
                all: a.flag("replace_all"),
            };
            return replace(path, bytes, text, a, cx).map(Change::Applied);
        };
        let mut items = ops.items();
        let first = items
            .next()
            .ok_or_else(|| ToolError::option("Give at least one operation."))?;
        if ops.items().take(257).count() > 256 {
            return Err(ToolError::limit("Give at most 256 operations."));
        }
        let choices = a.0.and_then(|v| v.lookup("choices"));
        if Args(Some(first)).str("op") == Some("convert") {
            only(first, &["to", "from"])?;
            if items.next().is_some()
                || at.is_some()
                || choices.is_some()
                || a.flag("in_place")
                || a.str("output").is_none()
                || a.str("analysis_id").is_some()
            {
                return Err(ToolError::option(
                    "Give one conversion and a separate output path.",
                ));
            }
            let op = Args(Some(first));
            let to = op.need("to")?;
            if first.lookup("from").is_some() {
                op.need("from")?;
            }
            let mut options = self.options(op, to);
            options.from = Some(input_format(op, bytes, Some(path))?);
            let bytes = match self.convert_source(bytes, Some(path), to, options, cx)? {
                Out::Blob { bytes, .. } => bytes,
                Out::Text(text) => text.into_bytes(),
                _ => return Err(ToolError::option("Expected a converted document.")),
            };
            return Ok(Change::Applied(Edited {
                bytes,
                changes_json: String::new(),
            }));
        }
        #[cfg(feature = "office-edit")]
        if let Some(format) = weavon::edit::ops::Format::of(path) {
            return office(a, ops, path, bytes, at, cx, format);
        }
        if choices.is_some() || is_docx(a, bytes, path) {
            return Err(ToolError::option(
                "This edit needs an Office document and office-edit support.",
            ));
        }
        let mut result: Option<Edited> = None;
        for item in ops.items() {
            only(
                item,
                &["old", "new", "find", "replace", "all", "replace_all", "at"],
            )?;
            let op = Args(Some(item));
            if !matches!(op.need("op")?, "text" | "replace-text") {
                return Err(ToolError::option("Use text to edit a text file."));
            }
            let field = |name, alias| {
                if item.lookup(alias).is_some() {
                    if item.lookup(name).is_some() {
                        return Err(ToolError::option("Give each operation field once."));
                    }
                    op.need(alias)
                } else {
                    op.need(name)
                }
            };
            let all = one(
                item.lookup("all").map(|_| "all"),
                item.lookup("replace_all").map(|_| "replace_all"),
            )?;
            let all = all
                .map(|name| {
                    item.lookup(name)
                        .and_then(|v| v.as_bool())
                        .ok_or_else(|| ToolError::option("all must be a boolean."))
                })
                .transpose()?
                .unwrap_or(false);
            let selected = if item.lookup("at").is_some() {
                Some(op.need("at")?)
            } else {
                None
            };
            let text = Text {
                old: field("old", "find")?,
                new: field("new", "replace")?,
                at: one(at, selected)?,
                all,
            };
            let input = result.as_ref().map_or(bytes, |last| last.bytes.as_slice());
            let mut next = replace(path, input, text, a, cx)?;
            if let Some(mut previous) = result {
                previous.changes_json.push(',');
                previous.changes_json.push_str(&next.changes_json);
                if !super::fits(previous.changes_json.len(), cx) {
                    return Err(super::over_limit("list of changes", cx));
                }
                next.changes_json = previous.changes_json;
            }
            result = Some(next);
        }
        result
            .map(Change::Applied)
            .ok_or_else(|| ToolError::option("Missing operation."))
    }
}

#[cfg(feature = "office-edit")]
fn office(
    a: Args<'_>,
    ops: JsonValue<'_>,
    path: &str,
    bytes: &[u8],
    at: Option<&str>,
    cx: &mut Context,
    format: weavon::edit::ops::Format,
) -> Result<Change, ToolError> {
    use super::selected_part;
    use weavon::ast::json::JsonWriter;
    use weavon::edit::{self, Decision};
    let mut spec = JsonWriter::new();
    spec.try_array(|w| {
        for item in ops.items() {
            let op = Args(Some(item));
            let name = op.need("op")?;
            let select = one(
                at,
                if item.lookup("at").is_some() {
                    Some(op.need("at")?)
                } else {
                    None
                },
            )?;
            let part = select
                .map(|s| {
                    if matches!(format, edit::ops::Format::Docx) || s.contains('#') {
                        selected_part(path, s).map(|part| part.to_string())
                    } else {
                        Ok(s.to_owned())
                    }
                })
                .transpose()?;
            w.item(|w| {
                w.object(|w| {
                    for (key, v) in item.entries() {
                        if key == "at" {
                            continue;
                        }
                        let key = match (name, key) {
                            ("text" | "replace-text", "old") => "find",
                            ("text" | "replace-text", "new") => "replace",
                            ("text" | "replace-text", "replace_all") => "all",
                            _ => key,
                        };
                        w.field(key, |w| {
                            w.value(v);
                        });
                    }
                    if let Some(at) = &part {
                        w.field_str("at", at);
                    }
                });
            });
        }
        Ok::<_, ToolError>(())
    })?;
    let revision = weavon::document_tools::revision(path, bytes);
    if let Some(analysis) = a.str("analysis_id")
        && analysis != weavon::document_tools::analysis_id(&revision)
    {
        return Err(ToolError::new(
            "E_ADDRESS_STALE",
            "Inspect the current document.",
        ));
    }
    let timestamp = weavon::shared::archive_timestamp(cx);
    let (operations, identity) = edit::ops::parse(&spec.into_string(), format, timestamp, |_| {
        Err("Give inline fill data.".into())
    })
    .map_err(ToolError::option)?;
    let mut answers = std::collections::BTreeMap::new();
    if let Some(choices) = a.0.and_then(|v| v.lookup("choices")) {
        for (key, v) in choices.entries() {
            let id = v
                .as_str()
                .ok_or_else(|| ToolError::option("Give candidate IDs as strings."))?;
            answers.insert(key.to_owned(), id.to_owned());
        }
    }
    let intent = format!(
        "{path}\0{}\0{}\0{identity}",
        a.str("output").unwrap_or_default(),
        a.flag("in_place")
    );
    match edit::execute_with_context(bytes, path, &operations, &answers, &intent, cx)? {
        Decision::Questions(asks) => {
            let mut w = JsonWriter::new();
            w.object(|w| edit::write_questions(w, &asks));
            Ok(Change::Ask(Out::object(&w.into_string())))
        }
        Decision::Complete(done) => {
            let changes = done.receipt.changes_json();
            Ok(Change::Applied(Edited {
                bytes: done.bytes,
                changes_json: changes
                    .trim()
                    .strip_prefix('[')
                    .and_then(|v| v.strip_suffix(']'))
                    .unwrap_or_default()
                    .to_owned(),
            }))
        }
    }
}
