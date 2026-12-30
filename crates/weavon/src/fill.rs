//! Local explicit answers for typed form controls and Office templates.
#[cfg(feature = "pdf-edit")]
use crate::pdf_tools::forms::{Setting, UntypedValue};
#[cfg(feature = "format-office")]
use std::collections::BTreeMap;
#[cfg(any(feature = "pdf-edit", feature = "format-office"))]
use weavon_ast::json::{JsonKind, JsonValue, parse_value};
#[cfg(feature = "format-office")]
use weavon_docx::edit::{MissingKeyPolicy, TemplateValue};
#[cfg(feature = "format-office")]
use weavon_office::edit::{CellValue, EditOptions, FillMode, fill_xlsx};

#[cfg(any(feature = "pdf-edit", feature = "format-office"))]
mod evidence;

#[cfg(feature = "format-office")]
fn validate(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || weavon_resolve::binder::requires_person(name) {
        return Err(format!("Only a person can answer field {name}."));
    }
    Ok(())
}

#[cfg(any(feature = "pdf-edit", feature = "format-office"))]
fn validate_value(name: &str, value: &str) -> Result<(), String> {
    if weavon_resolve::binder::is_signature_value(value) {
        return Err(format!("Only a person can sign field {name}."));
    }
    Ok(())
}

#[cfg(any(feature = "pdf-edit", feature = "format-office"))]
fn is_evidence_vault(root: JsonValue<'_>) -> bool {
    root.lookup("people").is_some() && root.lookup("facts").is_some()
}

/// Reads a JSON object of the fill data. `at` names the object in an error,
/// for example `tags[0]`, and is empty for the whole data.
#[cfg(feature = "format-office")]
pub fn template_map(
    value: JsonValue<'_>,
    at: &str,
) -> Result<BTreeMap<String, TemplateValue>, String> {
    if !matches!(value.kind(), JsonKind::Object) {
        return Err(if at.is_empty() {
            ("The fill data is not a JSON object.").into()
        } else {
            format!("{at} in the fill data is not a JSON object.")
        });
    }
    let mut map = BTreeMap::new();
    for (key, value) in value.entries() {
        let at = if at.is_empty() {
            key.to_owned()
        } else {
            format!("{at}.{key}")
        };
        validate(&at)?;
        if map
            .insert(key.to_owned(), template_value(value, &at)?)
            .is_some()
        {
            return Err(format!("Ambiguous answer for {at}."));
        }
    }
    Ok(map)
}

#[cfg(feature = "format-office")]
fn template_value(value: JsonValue<'_>, at: &str) -> Result<TemplateValue, String> {
    Ok(match value.kind() {
        JsonKind::Null => TemplateValue::Null,
        JsonKind::Bool(flag) => TemplateValue::Bool(flag),
        JsonKind::Number(text) | JsonKind::String(text) => {
            validate_value(at, text)?;
            TemplateValue::Text(text.to_owned())
        }
        JsonKind::Array => {
            let item = |(index, item)| template_map(item, &format!("{at}[{index}]"));
            TemplateValue::List(
                value
                    .items()
                    .enumerate()
                    .map(item)
                    .collect::<Result<_, _>>()?,
            )
        }
        JsonKind::Object => TemplateValue::Map(template_map(value, at)?),
    })
}

/// Reads scalar and multiple choice PDF answers.
#[cfg(feature = "pdf-edit")]
pub fn pdf_settings(file: &str, bytes: &[u8]) -> Result<Vec<Setting>, String> {
    let refuse = |reason: &str| format!("{file} {reason}");
    let text = std::str::from_utf8(bytes).map_err(|_| refuse("is not UTF-8 text."))?;
    let tape = parse_value(text, 4).map_err(|e| refuse(&format!("is not valid JSON. {e}")))?;
    let root = tape.root();
    if !matches!(root.kind(), JsonKind::Object) {
        return Err(refuse(
            "does not hold a JSON object of field names and values.",
        ));
    }
    let mut settings = Vec::new();
    for (name, value) in root.entries() {
        let value = match value.kind() {
            JsonKind::String(text) | JsonKind::Number(text) => {
                validate_value(name, text)?;
                UntypedValue::Text(text.into())
            }
            JsonKind::Bool(on) => UntypedValue::Bool(on),
            JsonKind::Array => {
                let items: Vec<String> = value
                    .items()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<_>>()
                    .ok_or_else(|| {
                        refuse(&format!("gives field {name} a list that is not text."))
                    })?;
                for item in &items {
                    validate_value(name, item)?;
                }
                UntypedValue::List(items)
            }
            _ => {
                return Err(refuse(&format!(
                    "gives field {name} a value that is not text, a number, true, false or a list."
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

/// Resolves PDF form answers from either an evidence vault or a direct JSON object.
#[cfg(feature = "pdf-edit")]
pub fn resolve_pdf_answers(
    path: &str,
    bytes: &[u8],
    doc: &weavon_cos::CosDoc<'_>,
    answers: &str,
) -> Result<(Vec<Setting>, Option<String>), String> {
    let data = parse_value(answers, 64).map_err(|e| e.to_string())?;
    let root = data.root();
    if is_evidence_vault(root) {
        let fields = weavon_cos::list_form_fields(doc).map_err(|e| e.to_string())?;
        let tooltips = weavon_cos::list_form_field_tooltips(doc).map_err(|e| e.to_string())?;
        let mut ctx = crate::Context::pure();
        ctx.set_compat_mode(crate::CompatMode::Native);
        let pages: Vec<weavon_pages::Page> = weavon_pdf::extract_pdf_pages(bytes, &ctx)
            .ok()
            .map(|iter| iter.filter_map(Result::ok).collect())
            .unwrap_or_default();
        let (settings, receipt) =
            evidence::resolve(path, bytes, answers, root, &fields, &tooltips, &pages)?;
        Ok((settings, Some(receipt)))
    } else {
        Ok((pdf_settings("Answers", answers.as_bytes())?, None))
    }
}

/// Stages a filled PDF form with optional flattening, explicit `--set` overrides, and font loading.
#[cfg(feature = "pdf-edit")]
#[allow(
    clippy::too_many_arguments,
    reason = "explicit PDF form staging inputs"
)]
pub fn stage_pdf(
    path: &str,
    bytes: &[u8],
    answers: Option<&str>,
    extra_sets: &[(String, String)],
    flatten: bool,
    font: fn(&str) -> crate::WeavonResult<Option<weavon_cos::EmbeddedFont>>,
    advice: fn(&weavon_cos::CosError) -> crate::BoxError,
) -> crate::WeavonResult<(Vec<u8>, Option<String>)> {
    use crate::{byte_source::SliceSource, pdf_tools::forms};
    use weavon_cos::{CosDoc, CosLimits};
    let fail = |message: String| crate::Error::App(message.into());
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, CosLimits::default())
        .map_err(|e| fail(format!("Cannot open {path} because {e}.")))?;
    let (mut values, receipt) = match answers {
        Some(text) => resolve_pdf_answers(path, bytes, &doc, text).map_err(fail)?,
        None => (Vec::new(), None),
    };
    for (name, value) in extra_sets {
        validate_value(name, value).map_err(fail)?;
        values.push(Setting {
            name: name.clone(),
            value: UntypedValue::Text(value.clone()),
        });
    }
    if values.is_empty() && !flatten {
        return Err(fail("Give at least one answer.".into()).into());
    }
    let mut out = Vec::new();
    forms::fill(&doc, &values, flatten, font, advice, &mut out)?;
    let edited = SliceSource(&out);
    let copy = CosDoc::open(&edited, CosLimits::default()).map_err(|e| fail(e.to_string()))?;
    forms::confirm(&doc, &copy, &values, flatten)?;
    Ok((out, receipt))
}

#[cfg(feature = "format-office")]
#[inline(never)]
fn extract_template_placeholders(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut archive =
        weavon_archive::zip::Archive::open(bytes, weavon_archive::zip::ArchiveLimits::default())
            .map_err(|e| e.to_string())?;
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut keys: Vec<String> = Vec::new();
    for (i, name) in names.iter().enumerate() {
        if !name.ends_with(".xml") {
            continue;
        }
        let Ok(data) = archive.read_index(i) else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&data) else {
            continue;
        };
        let mut rest = text;
        while let Some((_, after)) = rest.split_once("{{") {
            let Some((raw_key, tail)) = after.split_once("}}") else {
                break;
            };
            let key = raw_key.trim();
            if !key.is_empty()
                && !key.starts_with('#')
                && !key.starts_with('/')
                && !key.contains('<')
                && !key.contains('>')
            {
                keys.push(key.to_owned());
            }
            rest = tail;
        }
    }
    weavon_base::sort::sort_unstable(&mut keys);
    keys.dedup();
    Ok(keys)
}

/// Stages a filled copy. The caller decides whether to publish the verified bytes.
pub fn apply(path: &str, bytes: &[u8], answers: &str) -> crate::WeavonResult<Vec<u8>> {
    stage(path, bytes, answers).map(|(bytes, _)| bytes)
}

/// Returns verified bytes and, for evidence-based fills, the resolution of every field.
pub fn stage(
    path: &str,
    bytes: &[u8],
    answers: &str,
) -> crate::WeavonResult<(Vec<u8>, Option<String>)> {
    let fail = |message: String| crate::Error::App(message.into());
    #[cfg(not(any(feature = "pdf-edit", feature = "format-office")))]
    let _ = (path, bytes, answers);
    #[cfg(feature = "pdf-edit")]
    if bytes.starts_with(b"%PDF-") {
        return stage_pdf(
            path,
            bytes,
            Some(answers),
            &[],
            false,
            |_| Ok(None),
            |e| crate::Error::App(e.to_string().into()).into(),
        );
    }
    #[cfg(feature = "format-office")]
    {
        let json = parse_value(answers, 64).map_err(|e| fail(e.to_string()))?;
        let ext = path.rsplit('.').next().unwrap_or_default();
        let format = crate::FormatId::from_name(&ext.to_ascii_lowercase());
        if format == Some(crate::FormatId::Docx) {
            let (data, receipt) = if is_evidence_vault(json.root()) {
                let keys = extract_template_placeholders(bytes).map_err(fail)?;
                let (resolved, receipt) =
                    evidence::resolve_keys(path, bytes, answers, json.root(), &keys)
                        .map_err(fail)?;
                let mut map = BTreeMap::new();
                for (k, v) in resolved {
                    map.insert(k, TemplateValue::Text(v));
                }
                (map, Some(receipt))
            } else {
                (template_map(json.root(), "").map_err(fail)?, None)
            };
            let op = crate::edit::Op::DocxFill {
                data,
                missing: MissingKeyPolicy::Error,
            };
            return Ok((crate::edit::apply(&op, bytes, path, None)?.bytes, receipt));
        }
        if format == Some(crate::FormatId::Xlsx) && matches!(json.root().kind(), JsonKind::Object) {
            let (cells, receipt) = if is_evidence_vault(json.root()) {
                let keys = extract_template_placeholders(bytes).map_err(fail)?;
                let (resolved, receipt) =
                    evidence::resolve_keys(path, bytes, answers, json.root(), &keys)
                        .map_err(fail)?;
                let mut cells = BTreeMap::new();
                for (k, v) in resolved {
                    cells.insert(k, CellValue::Text(v));
                }
                (cells, Some(receipt))
            } else {
                let mut cells = BTreeMap::new();
                for (key, value) in json.root().entries() {
                    validate(key).map_err(fail)?;
                    let typed = match value.kind() {
                        JsonKind::String(v) => {
                            validate_value(key, v).map_err(fail)?;
                            CellValue::Text(v.to_owned())
                        }
                        JsonKind::Bool(v) => CellValue::Bool(v),
                        JsonKind::Number(v) => CellValue::Number(
                            v.parse()
                                .map_err(|_| fail(format!("Invalid number for {key}.")))?,
                        ),
                        _ => return Err(fail(format!("Give a scalar answer for {key}.")).into()),
                    };
                    if cells.insert(key.to_owned(), typed).is_some() {
                        return Err(fail(format!("Ambiguous answer for {key}.")).into());
                    }
                }
                (cells, None)
            };
            let out = fill_xlsx(bytes, &cells, FillMode::Strict, &EditOptions::new(path))
                .map_err(|e| fail(e.to_string()))?;
            return Ok((out.into_bytes_and_receipt().0, receipt));
        }
    }
    Err(fail("Give a PDF form, DOCX or XLSX template and a JSON object of answers.".into()).into())
}
