use super::{JsonValue, Setting, UntypedValue};
use weavon_cos::{FieldKind, FormField};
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

fn widget(field: &FormField, index: usize, form: &Revision) -> Result<Widget, String> {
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
    Ok(Widget {
        at: selection(form, &place)?,
        kind,
        field_name: field.name.clone(),
        tooltip: String::new(),
        nearby_above: String::new(),
        nearby_left: String::new(),
        form_year: None,
    })
}

pub(super) fn resolve(
    path: &str,
    bytes: &[u8],
    answers: &str,
    data: JsonValue<'_>,
    fields: &[FormField],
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
        .map(|(i, f)| widget(f, i + 1, &live[0]))
        .collect::<Result<Vec<_>, _>>()?;
    let binder = Binder::new(&store, date(field(data, "as_of")?)?, Mode::Interactive);
    let result = binder.resolve(&widgets, &subject);
    let mut receipt = String::from("[");
    for (i, r) in result.iter().enumerate() {
        if i > 0 {
            receipt.push(',');
        }
        receipt.push_str(r.to_json(&Envelope::default()).trim_end());
    }
    receipt.push(']');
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
