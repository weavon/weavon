//! Local explicit answers for typed form controls and Office templates.
#[cfg(feature = "pdf-edit")]
use crate::pdf_tools::forms::{Setting, UntypedValue};
use std::collections::BTreeMap;
use weavon_ast::json::{JsonKind, JsonValue, parse_value};
use weavon_docx::edit::{MissingKeyPolicy, TemplateValue};
use weavon_office::edit::{CellValue, EditOptions, FillMode, fill_xlsx};

#[cfg(feature = "pdf-edit")]
mod evidence;

fn validate(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || weavon_resolve::binder::requires_person(name) {
        return Err(format!("Only a person can answer field {name}."));
    }
    Ok(())
}

/// Reads a JSON object of the fill data. `at` names the object in an error,
/// for example `tags[0]`, and is empty for the whole data.
pub fn template_map(
    value: JsonValue<'_>,
    at: &str,
) -> Result<BTreeMap<String, TemplateValue>, String> {
    if !matches!(value.kind(), JsonKind::Object) {
        return Err(if at.is_empty() {
            ("The fill data is not a JSON object.").into()
        } else {
            format!("{} in the fill data is not a JSON object.", at)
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

fn template_value(value: JsonValue<'_>, at: &str) -> Result<TemplateValue, String> {
    Ok(match value.kind() {
        JsonKind::Null => TemplateValue::Null,
        JsonKind::Bool(flag) => TemplateValue::Bool(flag),
        JsonKind::Number(text) | JsonKind::String(text) => TemplateValue::Text(text.to_owned()),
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
    let tape = parse_value(text, 4).map_err(|e| refuse(&format!("is not valid JSON. {}", e)))?;
    let root = tape.root();
    if !matches!(root.kind(), JsonKind::Object) {
        return Err(refuse(
            "does not hold a JSON object of field names and values.",
        ));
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
                .ok_or_else(|| refuse(&format!("gives field {} a list that is not text.", name)))?,
            _ => {
                return Err(refuse(&format!(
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
    #[cfg(feature = "pdf-edit")]
    if bytes.starts_with(b"%PDF-") {
        use crate::{byte_source::SliceSource, pdf_tools::forms};
        use weavon_cos::{CosDoc, CosLimits};
        let source = SliceSource(bytes);
        let doc = CosDoc::open(&source, CosLimits::default()).map_err(|e| fail(e.to_string()))?;
        let data = parse_value(answers, 64).map_err(|e| fail(e.to_string()))?;
        let root = data.root();
        let (values, receipt) = if root.lookup("people").is_some() && root.lookup("facts").is_some()
        {
            let fields = weavon_cos::list_form_fields(&doc).map_err(|e| fail(e.to_string()))?;
            let (settings, receipt) =
                evidence::resolve(path, bytes, answers, root, &fields).map_err(fail)?;
            (settings, Some(receipt))
        } else {
            (
                pdf_settings("Answers", answers.as_bytes()).map_err(fail)?,
                None,
            )
        };
        if values.is_empty() {
            return Err(fail("Give at least one answer.".into()).into());
        }
        let mut out = Vec::new();
        forms::fill(
            &doc,
            &values,
            false,
            |_| Ok(None),
            |e| crate::Error::App(e.to_string().into()).into(),
            &mut out,
        )?;
        let edited = SliceSource(&out);
        let copy = CosDoc::open(&edited, CosLimits::default()).map_err(|e| fail(e.to_string()))?;
        forms::confirm(&doc, &copy, &values, false)?;
        return Ok((out, receipt));
    }
    let json = parse_value(answers, 64).map_err(|e| fail(e.to_string()))?;
    let ext = path.rsplit('.').next().unwrap_or_default();
    if crate::FormatId::from_name(&ext.to_ascii_lowercase()) == Some(crate::FormatId::Docx) {
        let op = crate::edit::Op::DocxFill {
            data: template_map(json.root(), "").map_err(fail)?,
            missing: MissingKeyPolicy::Error,
        };
        return Ok((crate::edit::apply(&op, bytes, path, None)?.bytes, None));
    }
    if crate::FormatId::from_name(&ext.to_ascii_lowercase()) != Some(crate::FormatId::Xlsx)
        || !matches!(json.root().kind(), JsonKind::Object)
    {
        return Err(fail(
            "Give a PDF form, DOCX or XLSX template and a JSON object of answers.".into(),
        )
        .into());
    }
    let mut cells = BTreeMap::new();
    for (key, value) in json.root().entries() {
        validate(key).map_err(fail)?;
        let typed = match value.kind() {
            JsonKind::String(v) => CellValue::Text(v.to_owned()),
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
    let out = fill_xlsx(bytes, &cells, FillMode::Strict, &EditOptions::new(path))
        .map_err(|e| fail(e.to_string()))?;
    Ok((out.into_bytes_and_receipt().0, None))
}
