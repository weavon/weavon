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

#[cold]
#[inline(never)]
fn opt_err<T>(message: &'static str) -> Result<T, ToolError> {
    Err(ToolError::option(message))
}

#[inline(never)]
fn only(op: JsonValue<'_>, keys: &str) -> Result<(), ToolError> {
    if !op.is_object()
        || op
            .entries()
            .any(|(name, _)| name != "op" && !keys.split(' ').any(|k| k == name))
    {
        return opt_err(cold!("Unknown operation field."));
    }
    Ok(())
}

#[inline(never)]
fn one<'a>(part: Option<&'a str>, other: Option<&'a str>) -> Result<Option<&'a str>, ToolError> {
    if part.is_some() && other.is_some() {
        return opt_err(cold!("Give the selection once."));
    }
    Ok(part.or(other))
}

#[inline(never)]
fn optional_str<'t>(item: JsonValue<'t>, key: &str) -> Result<Option<&'t str>, ToolError> {
    item.lookup(key)
        .map(|_| Args(Some(item)).need(key))
        .transpose()
}

#[inline(never)]
fn one_field<'t>(item: JsonValue<'t>, name: &str, alias: &str) -> Result<&'t str, ToolError> {
    let key = match (item.lookup(name).is_some(), item.lookup(alias).is_some()) {
        (true, true) => return opt_err(cold!("Give each operation field once.")),
        (false, true) => alias,
        _ => name,
    };
    Args(Some(item)).need(key)
}

impl McpServer {
    #[inline(never)]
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
            return replace(path, bytes, &[text], a, cx).map(Change::Applied);
        };
        let mut items = ops.items();
        let first = items
            .next()
            .ok_or_else(|| ToolError::option(cold!("Give at least one operation.")))?;
        if ops.items().take(257).count() > 256 {
            return Err(ToolError::limit(cold!("Give at most 256 operations.")));
        }
        let choices = a.0.and_then(|v| v.lookup("choices"));
        if Args(Some(first)).str("op") == Some("convert") {
            only(first, "to from")?;
            if items.next().is_some()
                || at.is_some()
                || choices.is_some()
                || a.flag("in_place")
                || a.str("output").is_none()
                || a.str("analysis_id").is_some()
            {
                return opt_err(cold!("Give one conversion and a separate output path."));
            }
            let op = Args(Some(first));
            let to = op.need("to")?;
            optional_str(first, "from")?;
            let mut options = self.options(op, to);
            options.from = Some(input_format(op, bytes, Some(path))?);
            let bytes = match self.convert_source(bytes, Some(path), to, options, cx)? {
                Out::Blob { bytes, .. } => bytes,
                Out::Text(text) => text.into_bytes(),
                _ => return opt_err(cold!("Expected a converted document.")),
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
            return opt_err(cold!(
                "This edit needs an Office document and office-edit support."
            ));
        }
        let mut text_ops = Vec::new();
        for item in ops.items() {
            only(item, "old new find replace all replace_all at")?;
            if !matches!(Args(Some(item)).need("op")?, "text" | "replace-text") {
                return opt_err(cold!("Use text to edit a text file."));
            }
            let all_key = one(
                item.lookup("all").map(|_| "all"),
                item.lookup("replace_all").map(|_| "replace_all"),
            )?;
            let all = all_key
                .map(|name| {
                    item.lookup(name)
                        .and_then(|v| v.as_bool())
                        .ok_or_else(|| ToolError::option(cold!("all must be a boolean.")))
                })
                .transpose()?
                .unwrap_or(false);
            text_ops.push(Text {
                old: one_field(item, "old", "find")?,
                new: one_field(item, "new", "replace")?,
                at: one(at, optional_str(item, "at")?)?,
                all,
            });
        }
        replace(path, bytes, &text_ops, a, cx).map(Change::Applied)
    }
}

#[cfg(feature = "office-edit")]
#[inline(never)]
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
            let select = one(at, optional_str(item, "at")?)?;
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
            cold!("Inspect the current document."),
        ));
    }
    let timestamp = weavon::shared::archive_timestamp(cx);
    let (operations, identity) = edit::ops::parse(&spec.into_string(), format, timestamp, |_| {
        Err(cold!("Give inline fill data.").to_owned())
    })
    .map_err(ToolError::option)?;
    let mut answers = std::collections::BTreeMap::new();
    if let Some(choices) = a.0.and_then(|v| v.lookup("choices")) {
        for (key, v) in choices.entries() {
            let id = v
                .as_str()
                .ok_or_else(|| ToolError::option(cold!("Give candidate IDs as strings.")))?;
            answers.insert(key.to_owned(), id.to_owned());
        }
    }
    let intent = weavon_data::concat_slices(&[
        path,
        "\0",
        a.str("output").unwrap_or_default(),
        "\0",
        if a.flag("in_place") { "true" } else { "false" },
        "\0",
        &identity,
    ]);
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
