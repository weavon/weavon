#[cfg(feature = "pdf-edit")]
use super::{Setting, UntypedValue};
#[cfg(feature = "format-office")]
use std::collections::BTreeMap;
use weavon_ast::json::JsonValue;
#[cfg(feature = "pdf-edit")]
use weavon_cos::{FieldKind, FormField};
#[cfg(feature = "pdf-edit")]
use weavon_pages::{Page, PageItem, Rect};
use weavon_resolve::{
    AnalysisId, CivilDate, NonEmptyText, QuoteExcerpt, Revision, Selection, Sha256Digest,
    binder::{
        Attribute, Binder, Entity, EntityId, Fact, Mode, Subject, Validity, Vault, Widget,
        WidgetKind,
    },
    resolution::{CheckboxValue, EditOp, Envelope, FillFieldValue, Resolution},
};

fn text(value: &str) -> Result<NonEmptyText, String> {
    NonEmptyText::new(value).map_err(|e| e.to_string())
}

fn field<'a>(item: JsonValue<'a>, name: &str) -> Result<&'a str, String> {
    item.lookup(name)
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("Missing text for {name}."))
}

fn date(value: &str) -> Result<CivilDate, String> {
    value.parse().map_err(|_| format!("Invalid date {value}."))
}

fn revision(path: &str, bytes: &[u8]) -> Result<Revision, String> {
    Ok(Revision {
        source_id: text(path)?,
        digest: Sha256Digest::from_bytes(
            *weavon_core::revision::Sha256Digest::of(bytes).as_bytes(),
        ),
        analysis: AnalysisId {
            segmentation_version: text("form-1")?,
            fingerprint: None,
        },
    })
}

fn selection(source: &Revision, place: &str) -> Result<Selection, String> {
    let path = format!("{}#{place}", source.source_id);
    let locator = path
        .parse()
        .map_err(|_| format!("Invalid location {path}."))?;
    Selection::new(locator, source.clone()).map_err(|e| e.to_string())
}

fn attribute(name: &str) -> Result<Attribute, String> {
    Ok(match name {
        "full_name" => Attribute::FullName,
        "first_name" => Attribute::FirstName,
        "last_name" => Attribute::LastName,
        "date_of_birth" => Attribute::DateOfBirth,
        "tax_id" => Attribute::TaxId,
        "street_address" => Attribute::StreetAddress,
        "city" => Attribute::City,
        "state" => Attribute::State,
        "zip_code" => Attribute::ZipCode,
        "address" => Attribute::Address,
        "phone" => Attribute::Phone,
        "email" => Attribute::Email,
        "employer" => Attribute::Employer,
        "employer_id" => Attribute::EmployerId,
        "occupation" => Attribute::Occupation,
        _ => return Err(format!("Unknown attribute {name}.")),
    })
}

fn vault(data: JsonValue<'_>, source: &Revision) -> Result<Vault, String> {
    let mut entities = Vec::new();
    for person in data.lookup("people").ok_or("Missing people.")?.items() {
        entities.push(Entity {
            id: EntityId(text(field(person, "id")?)?),
            full_name: text(field(person, "name")?)?,
            date_of_birth: None,
            tax_id: None,
            roles: Default::default(),
        });
    }
    let mut facts = Vec::new();
    for (i, item) in data
        .lookup("facts")
        .ok_or("Missing facts.")?
        .items()
        .enumerate()
    {
        let value = field(item, "value")?;
        let quote = field(item, "quote")?;
        if !quote.contains(value) {
            return Err("The quote does not contain the answer.".into());
        }
        let end = item
            .lookup("to")
            .map(|_| date(field(item, "to")?))
            .transpose()?;
        facts.push(Fact {
            entity: EntityId(text(field(item, "subject")?)?),
            attribute: attribute(field(item, "attribute")?)?,
            value: text(value)?,
            validity: Validity::new(date(field(item, "from")?)?, end)
                .ok_or("Invalid date interval.")?,
            source: selection(source, &format!("b{}", i + 1))?,
            quote: QuoteExcerpt::new(quote).map_err(|e| e.to_string())?,
        });
    }
    Vault::new(entities, facts).map_err(|e| e.to_string())
}

#[cfg(feature = "pdf-edit")]
fn nearby_labels(field: &FormField, pages: &[Page]) -> (String, String) {
    let Some(first) = field.widgets.first() else {
        return (String::new(), String::new());
    };
    let (Some(page_no), Some(cos_rect)) = (first.page, first.rect) else {
        return (String::new(), String::new());
    };
    let Some(page) = page_no.checked_sub(1).and_then(|idx| pages.get(idx)) else {
        return (String::new(), String::new());
    };
    let [x0, y0, x1, y1] = cos_rect.coords();
    let Some(pdf_rect) = Rect::new(x0 as f32, y0 as f32, x1 as f32, y1 as f32) else {
        return (String::new(), String::new());
    };
    let Some(wbox) = page.boxes.pdf_rect_to_display(pdf_rect) else {
        return (String::new(), String::new());
    };
    let mut above: Vec<(f32, f32, &str)> = Vec::new();
    let mut left: Vec<(f32, f32, &str)> = Vec::new();
    for item in &page.items {
        let PageItem::GlyphRun(run) = item else {
            continue;
        };
        if run.is_invisible() || run.text.trim().is_empty() {
            continue;
        }
        let r = run.bbox;
        let horiz_overlap = r.x1() >= wbox.x0() - 12.0 && r.x0() <= wbox.x1() + 12.0;
        let dist_above = wbox.y0() - r.y1();
        if horiz_overlap && (-4.0..=28.0).contains(&dist_above) {
            above.push((r.y0(), r.x0(), run.text.trim()));
        }
        let vert_overlap = r.y1() >= wbox.y0() - 6.0 && r.y0() <= wbox.y1() + 6.0;
        let dist_left = wbox.x0() - r.x1();
        if vert_overlap && (-4.0..=200.0).contains(&dist_left) {
            left.push((r.y0(), r.x0(), run.text.trim()));
        }
    }
    let join = |mut runs: Vec<(f32, f32, &str)>| -> String {
        weavon_base::sort::sort_by(&mut runs, |a, b| {
            a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
        });
        runs.into_iter()
            .map(|(_, _, text)| text)
            .collect::<Vec<_>>()
            .join(" ")
    };
    (join(above), join(left))
}

#[cfg(feature = "pdf-edit")]
fn widget(
    field: &FormField,
    tooltip: Option<&str>,
    pages: &[Page],
    index: usize,
    form: &Revision,
) -> Result<Widget, String> {
    let kind = match field.kind {
        FieldKind::Text => WidgetKind::Text,
        FieldKind::Checkbox => WidgetKind::Checkbox,
        FieldKind::Choice => WidgetKind::Choice,
        FieldKind::Radio => WidgetKind::Radio,
        FieldKind::Signature => WidgetKind::Signature,
        _ => return Err(format!("Unsupported field {}.", field.name)),
    };
    let page = field.widgets.first().and_then(|w| w.page);
    let place = page.map_or_else(|| format!("b{index}"), |n| format!("p{n}/b{index}"));
    let (nearby_above, nearby_left) = nearby_labels(field, pages);
    Ok(Widget {
        at: selection(form, &place)?,
        kind,
        field_name: field.name.clone(),
        tooltip: tooltip.unwrap_or_default().to_owned(),
        nearby_above,
        nearby_left,
        form_year: None,
    })
}

fn format_receipt(result: &[Resolution]) -> String {
    let mut receipt = String::from("[");
    for (i, r) in result.iter().enumerate() {
        if i > 0 {
            receipt.push(',');
        }
        receipt.push_str(r.to_json(&Envelope::default()).trim_end());
    }
    receipt.push(']');
    receipt
}

#[cfg(feature = "pdf-edit")]
pub(super) fn resolve(
    path: &str,
    bytes: &[u8],
    answers: &str,
    data: JsonValue<'_>,
    fields: &[FormField],
    tooltips: &[Option<String>],
    pages: &[Page],
) -> Result<(Vec<Setting>, String), String> {
    let live = [
        revision(path, bytes)?,
        revision("answers.json", answers.as_bytes())?,
    ];
    let store = vault(data, &live[1])?;
    let subject = Subject {
        entity: Some(EntityId(text(field(data, "subject")?)?)),
        ..Subject::default()
    };
    let widgets = fields
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let tip = tooltips.get(i).and_then(Option::as_deref);
            widget(f, tip, pages, i + 1, &live[0])
        })
        .collect::<Result<Vec<_>, String>>()?;
    let binder = Binder::new(&store, date(field(data, "as_of")?)?, Mode::Interactive);
    let result = binder.resolve(&widgets, &subject);
    let receipt = format_receipt(&result);
    let mut settings = Vec::new();
    for (field, resolution) in fields.iter().zip(result.iter()) {
        let Resolution::Unique(unique) = resolution else {
            return Err(receipt);
        };
        let authorized = unique
            .verify(&live)
            .map_err(|_| "The evidence has changed.")?;
        let EditOp::FillField(fill) = authorized.op() else {
            return Err("Expected a field assignment.".into());
        };
        let value = match fill.value() {
            FillFieldValue::Text(v) | FillFieldValue::Select(v) | FillFieldValue::Radio(v) => {
                UntypedValue::Text(v.clone())
            }
            FillFieldValue::Date(day) => UntypedValue::Text(day.to_string()),
            FillFieldValue::Checkbox(state) => UntypedValue::Bool(*state == CheckboxValue::Checked),
        };
        settings.push(Setting {
            name: field.name.clone(),
            value,
        });
    }
    Ok((settings, receipt))
}

#[cfg(feature = "format-office")]
pub(super) fn resolve_keys(
    path: &str,
    bytes: &[u8],
    answers: &str,
    data: JsonValue<'_>,
    keys: &[String],
) -> Result<(BTreeMap<String, String>, String), String> {
    if keys.is_empty() {
        return Err("The template has no placeholders to fill.".into());
    }
    let live = [
        revision(path, bytes)?,
        revision("answers.json", answers.as_bytes())?,
    ];
    let store = vault(data, &live[1])?;
    let subject = Subject {
        entity: Some(EntityId(text(field(data, "subject")?)?)),
        ..Subject::default()
    };
    let widgets = keys
        .iter()
        .enumerate()
        .map(|(i, key)| {
            Ok(Widget {
                at: selection(&live[0], &format!("b{}", i + 1))?,
                kind: WidgetKind::Text,
                field_name: key.clone(),
                tooltip: String::new(),
                nearby_above: String::new(),
                nearby_left: String::new(),
                form_year: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let binder = Binder::new(&store, date(field(data, "as_of")?)?, Mode::Interactive);
    let result = binder.resolve(&widgets, &subject);
    let receipt = format_receipt(&result);
    let mut values = BTreeMap::new();
    for (key, resolution) in keys.iter().zip(result.iter()) {
        let Resolution::Unique(unique) = resolution else {
            return Err(receipt);
        };
        let authorized = unique
            .verify(&live)
            .map_err(|_| "The evidence has changed.")?;
        let EditOp::FillField(fill) = authorized.op() else {
            return Err("Expected a field assignment.".into());
        };
        let text_val = match fill.value() {
            FillFieldValue::Text(v) | FillFieldValue::Select(v) | FillFieldValue::Radio(v) => {
                v.clone()
            }
            FillFieldValue::Date(day) => day.to_string(),
            FillFieldValue::Checkbox(state) => {
                if *state == CheckboxValue::Checked {
                    "true".to_owned()
                } else {
                    "false".to_owned()
                }
            }
        };
        values.insert(key.clone(), text_val);
    }
    Ok((values, receipt))
}
