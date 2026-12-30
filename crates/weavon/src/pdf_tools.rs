//! PDF inspection and form operations on an immutable input snapshot.

use crate::Context;
use weavon_pdf::PdfPages;

/// Positioned PDF pages and the scale for a page or contact sheet.
pub struct Preflight<'a> {
    /// Pages and their diagnostics, yielded in document order.
    pub pages: PdfPages<'a>,
    /// Divisor of the page resolution used to fit the sheet pixel limit.
    pub scale: u32,
    /// Number of images to render.
    pub images: usize,
}

/// Plans the render from the same bytes that supply the page diagnostics.
pub fn preflight<'a>(
    bytes: &'a [u8],
    context: &'a Context,
    sheet: bool,
) -> crate::WeavonResult<Preflight<'a>> {
    let mut pages = weavon_pdf::extract_pdf_pages(bytes, context)?;
    let count = pages.page_count();
    if count == 0 {
        return Err(crate::Error::Pdf("The PDF has no pages.".into()).into());
    }
    let scale = if sheet {
        sheet_scale(count, pages.largest_size()?).ok_or_else(|| {
            crate::Error::Option("The page or the preflight output exceeds the size limit.".into())
        })?
    } else {
        1
    };
    Ok(Preflight {
        pages,
        scale,
        images: if sheet { 1 } else { count },
    })
}

/// Requires every explicit term to match the original PDF before publication.
#[cfg(feature = "pdf-edit")]
pub fn require_terms(
    doc: &weavon_cos::CosDoc<'_>,
    targets: &[weavon_cos::RedactTarget],
) -> crate::WeavonResult<()> {
    for term in targets {
        if matches!(term, weavon_cos::RedactTarget::Text { .. })
            && weavon_cos::count_text_matches(doc, std::slice::from_ref(term))
                .map_err(|e| crate::Error::App(e.to_string().into()))?
                == 0
        {
            return Err(crate::error::no_match().into());
        }
    }
    Ok(())
}

/// Field assignments and verified form output.
#[cfg(feature = "pdf-edit")]
pub mod forms {
    use crate::WeavonResult as Result;
    use weavon_cos::{
        CosDoc, CosError, EmbeddedFont, FieldKind, FieldValue, FillOptions, FillValue, FormField,
        list_form_fields,
    };

    /// Failure to open the PDF or decode its fields.
    #[derive(Debug)]
    pub enum ListError {
        /// The input is not a readable PDF.
        Open(CosError),
        /// The form dictionary is invalid.
        Fields(CosError),
    }

    /// Returns typed form fields without opening a path or writing a file.
    pub fn list(
        bytes: &[u8],
        limits: weavon_cos::CosLimits,
    ) -> std::result::Result<Vec<FormField>, ListError> {
        let source = crate::byte_source::SliceSource(bytes);
        let doc = CosDoc::open(&source, limits).map_err(ListError::Open)?;
        list_form_fields(&doc).map_err(ListError::Fields)
    }

    fn failed(e: impl std::fmt::Display) -> crate::BoxError {
        crate::Error::App(e.to_string().into()).into()
    }

    /// Assignment to one named PDF field.
    pub struct Setting {
        /// Fully qualified field name.
        pub name: String,
        /// Value to check against the field type.
        pub value: UntypedValue,
    }

    /// An assignment before field lookup.
    pub enum UntypedValue {
        /// Text or a single selection.
        Text(String),
        /// Button state.
        Bool(bool),
        /// Multiple selections.
        List(Vec<String>),
    }

    /// Stable field type for presentation.
    pub fn kind_name(kind: FieldKind) -> &'static str {
        match kind {
            FieldKind::Text => "text",
            FieldKind::Checkbox => "checkbox",
            FieldKind::Radio => "radio",
            FieldKind::Button => "button",
            FieldKind::Choice => "choice",
            FieldKind::Signature => "signature",
            _ => "other",
        }
    }

    /// Checks assignments against the original form.
    pub fn resolve<'s>(
        doc: &CosDoc<'_>,
        settings: &'s [Setting],
    ) -> Result<Vec<(&'s str, FillValue)>> {
        let fields = list_form_fields(doc).map_err(failed)?;
        let tooltips = weavon_cos::list_form_field_tooltips(doc).map_err(failed)?;
        let mut seen: Vec<&str> = Vec::new();
        settings
            .iter()
            .map(|setting| {
                let name = &setting.name;
                let mut matched = fields
                    .iter()
                    .enumerate()
                    .filter(|(_, field)| field.name == *name);
                let (idx, field) = matched
                    .next()
                    .ok_or_else(|| failed(format!("The form has no field {}.", name)))?;
                let duplicate = seen.contains(&name.as_str());
                if !duplicate {
                    seen.push(name.as_str());
                }
                if matched.next().is_some() || duplicate {
                    return Err(failed(format!("Ambiguous answer for {name}.")));
                }
                let tooltip_requires_person = tooltips
                    .get(idx)
                    .and_then(Option::as_deref)
                    .is_some_and(weavon_resolve::binder::requires_person);
                if field.kind == FieldKind::Signature
                    || weavon_resolve::binder::requires_person(name)
                    || tooltip_requires_person
                {
                    return Err(failed(format!(
                        "Only a person can answer the signature or attestation field {name}."
                    )));
                }
                let has_sig_value = match &setting.value {
                    UntypedValue::Text(text) => weavon_resolve::binder::is_signature_value(text),
                    UntypedValue::List(items) => items
                        .iter()
                        .any(|text| weavon_resolve::binder::is_signature_value(text)),
                    UntypedValue::Bool(_) => false,
                };
                if has_sig_value {
                    return Err(failed(format!("Only a person can sign field {name}.")));
                }
                let value = match (field.kind, &setting.value) {
                    (FieldKind::Text, UntypedValue::Text(text)) => FillValue::Text(text.clone()),
                    (FieldKind::Checkbox | FieldKind::Radio, UntypedValue::Bool(on)) => {
                        FillValue::Checked(*on)
                    }
                    (
                        FieldKind::Checkbox | FieldKind::Radio | FieldKind::Choice,
                        UntypedValue::Text(text),
                    ) => FillValue::Select(text.clone()),
                    (FieldKind::Choice, UntypedValue::List(list)) => {
                        FillValue::SelectMany(list.clone())
                    }
                    (
                        FieldKind::Text
                        | FieldKind::Checkbox
                        | FieldKind::Radio
                        | FieldKind::Choice,
                        _,
                    ) => {
                        return Err(failed(format!(
                            "Field {} is a {} field and cannot take this value.",
                            name,
                            kind_name(field.kind)
                        )));
                    }
                    (_, UntypedValue::Text(text)) => FillValue::Text(text.clone()),
                    (_, _) => {
                        return Err(failed(format!(
                            "Field {} is a {} field and takes no value.",
                            name,
                            kind_name(field.kind)
                        )));
                    }
                };
                Ok((name.as_str(), value))
            })
            .collect()
    }

    /// Verifies that the output retained or flattened the supplied values.
    pub fn confirm(
        source: &CosDoc<'_>,
        output: &CosDoc<'_>,
        settings: &[Setting],
        flatten: bool,
    ) -> Result<()> {
        let wanted = resolve(source, settings)?;
        let fields = list_form_fields(output).map_err(failed)?;
        for (name, value) in &wanted {
            let field = fields.iter().find(|field| field.name == *name);
            let kept = match field {
                None => flatten,
                Some(field) => !flatten && holds(field, value),
            };
            if !kept {
                return Err(failed("a form field does not have the new value"));
            }
        }
        Ok(())
    }

    fn holds(field: &FormField, value: &FillValue) -> bool {
        let chosen = |found: &str, given: &str| {
            found == given
                || field
                    .options
                    .iter()
                    .any(|option| option.value == found && option.label.as_deref() == Some(given))
        };
        match (value, &field.value) {
            (FillValue::Text(text), Some(FieldValue::Text(found))) => found == text,
            (FillValue::Checked(on), Some(FieldValue::State(state))) => (state != "Off") == *on,
            (FillValue::Select(given), Some(FieldValue::State(state))) => state == given,
            (FillValue::Select(given), Some(FieldValue::Text(found))) => chosen(found, given),
            (FillValue::SelectMany(list), Some(FieldValue::Choices(found))) => {
                list.len() == found.len() && list.iter().zip(found).all(|(g, f)| chosen(f, g))
            }
            (FillValue::SelectMany(list), Some(FieldValue::Text(found))) => {
                matches!(&list[..], [given] if chosen(found, given))
            }
            (FillValue::SelectMany(list), None) => list.is_empty(),
            _ => false,
        }
    }

    /// Checks the field types and draws new values using a caller supplied font resolver.
    pub fn fill(
        doc: &CosDoc<'_>,
        settings: &[Setting],
        flatten: bool,
        font: fn(&str) -> Result<Option<EmbeddedFont>>,
        advice: fn(&CosError) -> crate::BoxError,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        let values = resolve(doc, settings)?;
        let mut options = if flatten {
            FillOptions::flatten()
        } else {
            FillOptions::default()
        };
        let text = weavon_cos::drawn_text(doc, &values).map_err(failed)?;
        let font = font(&text)?;
        let no_font = font.is_none();
        if let Some(font) = font {
            options = options.with_font(font);
        }
        match weavon_cos::fill_form(doc, &values, &options, out) {
            Err(error @ CosError::Field { .. }) if no_font => Err(advice(&error)),
            result => result.map_err(failed),
        }
    }
}

use crate::{Diagnostic, Severity};

/// Raster resolution in dots per inch for page previews and overlay coordinates.
pub const DPI: f32 = 144.;

/// Maximum number of pixels in one sheet.
pub const MAX_SHEET: u64 = 64 << 20;

/// Returns the number that divides the size of each page of a sheet. Each
/// cell has space for a page of `width` by `height` points.
fn sheet_scale(count: usize, (width, height): (f32, f32)) -> Option<u32> {
    let cols = (count as f64).sqrt().ceil();
    let cells = cols * (count as f64 / cols).ceil();
    (1..=1 << 16).find(|&k| {
        let scale = f64::from(DPI / 72.) / f64::from(k);
        cells * (f64::from(width) * scale).ceil() * (f64::from(height) * scale).ceil()
            <= MAX_SHEET as f64
    })
}

/// Checks archival and accessible PDF profiles, stopping at a parser failure.
pub fn pdf_findings(bytes: &[u8]) -> Vec<Diagnostic> {
    let mut findings = Vec::new();
    for standard in [
        weavon_pdf::ComplianceStandard::PdfA2u,
        weavon_pdf::ComplianceStandard::PdfUa1,
    ] {
        let report = weavon_pdf::check_pdf_compliance(bytes, standard);
        for check in report.checks.iter().filter(|check| !check.passed) {
            let parse = check.id.starts_with("pdf.");
            findings.push(Diagnostic::new(
                crate::ast::join_text!("W_PDF_CHECK_", check.id.to_ascii_uppercase()),
                if parse {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                format!("{} ({}): {}", standard.as_str(), check.id, check.message),
            ));
            if parse {
                return findings;
            }
        }
    }
    findings
}
