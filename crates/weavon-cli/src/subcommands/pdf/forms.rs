use crate::Result;
use crate::lists::CollectVec as _;
use std::path::Path;

use weavon::DiagnosticFormat;
use weavon::ast::json::{JsonKind, JsonWriter, parse_value};
use weavon_cos::{FieldKind, FieldValue, FormField};

use super::MAX_BYTES;
use super::edit::{failed, limits, unopened};
use super::flags::{Flags, usage};
use crate::subcommands::publish::read;

const MAX_DATA: usize = 16 << 20;

pub(super) use weavon::pdf_tools::forms::{Setting, UntypedValue, confirm, kind_name};
#[inline(never)]
pub(super) fn list(args: &[String], json: bool) -> Result<i32> {
    let flags = Flags::parse(args, "forms")?;
    let [file] = flags.files[..] else {
        return Err(usage());
    };
    let json = match flags.one("--format").map(DiagnosticFormat::parse) {
        None => json,
        Some(Some(DiagnosticFormat::Human)) => false,
        Some(Some(DiagnosticFormat::Json)) => true,
        Some(_) => return Err(usage()),
    };
    let bytes = read(Path::new(file), MAX_BYTES)?;
    use weavon::pdf_tools::forms::ListError;
    let fields = weavon::pdf_tools::forms::list(&bytes, limits(false)).map_err(|e| match e {
        ListError::Open(e) => unopened(file, e),
        ListError::Fields(e) => failed(e),
    })?;
    let text = if json {
        fields_json(&fields)
    } else {
        fields_text(&fields)
    };
    crate::write_output(text.as_bytes())?;
    Ok(0)
}

#[cold]
#[inline(never)]
fn fields_text(fields: &[FormField]) -> String {
    if fields.is_empty() {
        return cold!("The file has no form fields.\n").into();
    }
    let blocks: Vec<String> = fields
        .iter()
        .map(|field| {
            let mut block = say!("Field: {}\nType: {}\n", field.name, kind_name(field.kind));
            let value = match &field.value {
                Some(FieldValue::Text(text) | FieldValue::State(text)) => Some(text.clone()),
                Some(FieldValue::Choices(list)) => Some(list.join(", ")),
                Some(FieldValue::Signed) => Some("signed".into()),
                _ => None,
            };
            if let Some(value) = value {
                block.push_str(&weavon::ast::join_text!("Value: ", value, "\n"));
            }
            if !field.options.is_empty() {
                let options: Vec<String> = field
                    .options
                    .iter()
                    .map(|option| match &option.label {
                        Some(label) => format!("{} ({label})", option.value),
                        None => option.value.clone(),
                    })
                    .collect_vec();
                block.push_str(&weavon::ast::join_text!(
                    "Options: ",
                    options.join(", "),
                    "\n"
                ));
            }
            let flags: Vec<&str> = [(field.read_only, "read-only"), (field.required, "required")]
                .into_iter()
                .filter_map(|(on, name)| on.then_some(name))
                .collect_vec();
            if !flags.is_empty() {
                block.push_str(&weavon::ast::join_text!("Flags: ", flags.join(", "), "\n"));
            }
            block
        })
        .collect_vec();
    blocks.join("\n")
}

#[cold]
#[inline(never)]
fn fields_json(fields: &[FormField]) -> String {
    let mut out = JsonWriter::pretty(2);
    out.object(|out| {
        out.field("fields", |out| {
            out.array(|out| {
                for field in fields {
                    out.item(|out| {
                        field_json(out, field);
                    });
                }
            });
        });
    });
    let mut text = out.into_string();
    text.push('\n');
    text
}

#[cold]
#[inline(never)]
fn field_json(out: &mut JsonWriter, field: &FormField) {
    out.object(|out| {
        out.field_str("name", &field.name);
        out.field_str("type", kind_name(field.kind));
        out.field("value", |out| {
            match &field.value {
                Some(FieldValue::Text(text) | FieldValue::State(text)) => out.str(text),
                Some(FieldValue::Choices(list)) => out.array(|out| {
                    for item in list {
                        out.item_str(item);
                    }
                }),
                _ => out.null(),
            };
        });
        out.field("options", |out| {
            out.array(|out| {
                for option in &field.options {
                    out.item(|out| {
                        out.object(|out| {
                            out.field_str("value", &option.value);
                            out.field_opt_str("label", option.label.as_deref());
                        });
                    });
                }
            });
        });
        out.field_bool("readOnly", field.read_only);
        out.field_bool("required", field.required);
        if field.kind == FieldKind::Signature {
            out.field_bool("signed", field.value == Some(FieldValue::Signed));
        }
        out.field("widgets", |out| {
            out.array(|out| {
                for widget in &field.widgets {
                    out.item(|out| {
                        out.object(|out| {
                            match widget.page {
                                Some(page) => out.field_usize("page", page),
                                None => out.field_null("page"),
                            };
                            match widget.rect {
                                Some(rect) => out.field("rect", |out| {
                                    out.array(|out| {
                                        for coord in rect.coords() {
                                            out.item(|out| {
                                                out.f64(coord);
                                            });
                                        }
                                    });
                                }),
                                None => out.field_null("rect"),
                            };
                        });
                    });
                }
            });
        });
    });
}

#[cold]
#[inline(never)]
pub(super) fn settings(flags: &Flags<'_>) -> Result<Vec<Setting>> {
    let mut settings = match flags.one("--data") {
        Some(file) => data(file)?,
        None => Vec::new(),
    };
    for pair in flags.all("--set") {
        let (name, value) = pair.split_once('=').ok_or_else(usage)?;
        if name.is_empty() {
            return Err(usage());
        }
        settings.push(Setting {
            name: name.into(),
            value: UntypedValue::Text(value.into()),
        });
    }
    if settings.is_empty() && !flags.on("--flatten") {
        return Err(usage());
    }
    Ok(settings)
}

#[cold]
#[inline(never)]
fn data(file: &str) -> Result<Vec<Setting>> {
    let bytes = read(Path::new(file), MAX_DATA)?;
    let refuse = |reason: &str| crate::opt_err(&weavon::ast::join_text!(file, " ", reason));
    let text = std::str::from_utf8(&bytes).map_err(|_| refuse(cold!("is not UTF-8 text.")))?;
    let tape =
        parse_value(text, 4).map_err(|e| refuse(&say!("is not valid JSON. {}", display: e)))?;
    let root = tape.root();
    if !matches!(root.kind(), JsonKind::Object) {
        return Err(refuse(cold!(
            "does not hold a JSON object of field names and values."
        )));
    }
    let mut settings = Vec::new();
    for (name, value) in root.entries() {
        let value = match value.kind() {
            JsonKind::String(text) | JsonKind::Number(text) => UntypedValue::Text(text.into()),
            JsonKind::Bool(on) => UntypedValue::Bool(on),
            JsonKind::Array => value
                .items()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .map(UntypedValue::List)
                .ok_or_else(|| refuse(&say!("gives field {} a list that is not text.", name)))?,
            _ => {
                return Err(refuse(&say!(
                    "gives field {} a value that is not text, a number, true, false or a list.",
                    name
                )));
            }
        };
        settings.push(Setting {
            name: name.into(),
            value,
        });
    }
    Ok(settings)
}
