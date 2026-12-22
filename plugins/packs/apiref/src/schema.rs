use std::borrow::Cow;
use std::collections::BTreeSet;

use weavon_ast::Inline;
use weavon_ast::json::{JsonKind, JsonValue, JsonWriter};
use weavon_plugin_kit::doc::{push_words, words};
use weavon_plugin_sdk::Failure;

use crate::page::{
    Cell, Page, anchor, cell, code, code_cell, extend_facts, flag_cell, join, link, push_fact,
};

const MAX_SCHEMA_DEPTH: usize = 10;

const MAX_REFERENCES: usize = 8;

const COMPOSED: [(&str, &str); 3] = [("oneOf", " or "), ("anyOf", " or "), ("allOf", " and ")];

const FACTS: [(&str, &str); 18] = [
    ("deprecated", "Deprecated"),
    ("readOnly", "Read only"),
    ("writeOnly", "Write only"),
    ("uniqueItems", "Unique items"),
    ("default", "Default"),
    ("const", "Always"),
    ("minimum", "Minimum"),
    ("exclusiveMinimum", "More than"),
    ("maximum", "Maximum"),
    ("exclusiveMaximum", "Less than"),
    ("multipleOf", "Multiple of"),
    ("minLength", "Minimum length"),
    ("maxLength", "Maximum length"),
    ("pattern", "Pattern"),
    ("minItems", "Minimum items"),
    ("maxItems", "Maximum items"),
    ("minProperties", "Minimum properties"),
    ("maxProperties", "Maximum properties"),
];

const FLAGS: [&str; 4] = ["deprecated", "readOnly", "writeOnly", "uniqueItems"];

pub(crate) type FieldRow = [Cell; 4];

pub(crate) const FIELD_HEAD: [&str; 4] = ["Field", "Type", "Required", "Description"];

pub(crate) fn text<'t>(value: JsonValue<'t>, key: &str) -> &'t str {
    value
        .lookup(key)
        .and_then(|value| value.as_str())
        .unwrap_or_default()
}

pub(crate) fn flag(value: JsonValue<'_>, key: &str) -> bool {
    value.lookup(key).map(|value| value.kind()) == Some(JsonKind::Bool(true))
}

pub(crate) fn entries<'t>(
    value: JsonValue<'t>,
    key: &str,
) -> impl Iterator<Item = (&'t str, JsonValue<'t>)> {
    value.lookup(key).into_iter().flat_map(|v| v.entries())
}

pub(crate) fn entries_without_extensions<'t>(
    value: JsonValue<'t>,
    key: &str,
) -> impl Iterator<Item = (&'t str, JsonValue<'t>)> {
    entries(value, key).filter(|(name, _)| !name.starts_with("x-"))
}

pub(crate) fn items<'t>(value: JsonValue<'t>, key: &str) -> impl Iterator<Item = JsonValue<'t>> {
    value.lookup(key).into_iter().flat_map(|v| v.items())
}

pub(crate) fn shown(value: JsonValue<'_>) -> Cow<'_, str> {
    match value.kind() {
        JsonKind::Null => Cow::Borrowed("null"),
        JsonKind::Bool(true) => Cow::Borrowed("true"),
        JsonKind::Bool(false) => Cow::Borrowed("false"),
        JsonKind::Number(text) | JsonKind::String(text) => Cow::Borrowed(text),
        JsonKind::Array | JsonKind::Object => {
            let mut writer = JsonWriter::new();
            writer.value(value);
            Cow::Owned(writer.into_string())
        }
    }
}

fn unescape(part: &str) -> Cow<'_, str> {
    if !part.contains(['~', '%']) {
        return Cow::Borrowed(part);
    }
    let decoded = weavon_archive::media::decode_percent_bytes(part, part.len())
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_else(|| part.to_owned());
    Cow::Owned(decoded.replace("~1", "/").replace("~0", "~"))
}

pub(crate) fn reference_name(reference: &str) -> Cow<'_, str> {
    unescape(
        reference
            .rsplit_once('/')
            .map_or(reference, |(_, name)| name),
    )
}

pub(crate) struct Schemas<'t> {
    root: JsonValue<'t>,
    names: BTreeSet<&'t str>,
}

impl<'t> Schemas<'t> {
    pub(crate) fn new(root: JsonValue<'t>) -> Self {
        let components = root.lookup("components");
        let schemas = components.into_iter().flat_map(|c| entries(c, "schemas"));
        Schemas {
            root,
            names: schemas.map(|(name, _)| name).collect(),
        }
    }

    pub(crate) fn resolve(&self, value: JsonValue<'t>) -> JsonValue<'t> {
        self.resolve_named(value).1
    }

    pub(crate) fn resolve_named(
        &self,
        mut value: JsonValue<'t>,
    ) -> (Option<&'t str>, JsonValue<'t>) {
        let mut last = None;
        for _ in 0..MAX_REFERENCES {
            let Some(reference) = value.lookup("$ref").and_then(|r| r.as_str()) else {
                break;
            };
            last = Some(reference);
            let Some(target) = self.target(reference) else {
                break;
            };
            value = target;
        }
        (last, value)
    }

    fn target(&self, reference: &str) -> Option<JsonValue<'t>> {
        let path = reference.strip_prefix("#/")?;
        path.split('/')
            .try_fold(self.root, |value, part| value.lookup(&unescape(part)))
    }

    fn push_reference(&self, out: &mut Vec<Inline>, reference: &str) {
        let name = reference_name(reference);
        let is_schema = reference
            .strip_prefix("#/components/schemas/")
            .is_some_and(|rest| !rest.contains('/'));
        if is_schema && self.names.contains(&*name) {
            out.push(link(&name, &anchor("schema", &name)));
        } else if reference.starts_with('#') {
            out.push(code(&name));
        } else {
            out.push(code(reference));
        }
    }

    pub(crate) fn type_of(&self, schema: JsonValue<'t>) -> Vec<Inline> {
        let mut out = Vec::new();
        self.push_type(&mut out, schema, 0);
        out
    }

    fn push_type(&self, out: &mut Vec<Inline>, schema: JsonValue<'t>, depth: usize) {
        if depth > MAX_SCHEMA_DEPTH {
            return push_words(out, "\u{2026}");
        }
        if let JsonKind::Bool(is_open) = schema.kind() {
            return push_words(out, if is_open { "any" } else { "never" });
        }
        if let Some(reference) = schema.lookup("$ref").and_then(|r| r.as_str()) {
            return self.push_reference(out, reference);
        }
        for (key, separator) in COMPOSED {
            let Some(parts) = schema.lookup(key).filter(|parts| !parts.is_empty()) else {
                continue;
            };
            for (index, part) in parts.items().enumerate() {
                if index > 0 {
                    push_words(out, separator);
                }
                self.push_type(out, part, depth + 1);
            }
            return;
        }
        match schema.lookup("type") {
            Some(types) if types.kind() == JsonKind::Array => {
                for (index, name) in types.items().filter_map(|t| t.as_str()).enumerate() {
                    if index > 0 {
                        push_words(out, " or ");
                    }
                    self.push_simple_type(out, schema, name, depth);
                }
            }
            Some(name) => {
                let name = name.as_str().unwrap_or("any");
                self.push_simple_type(out, schema, name, depth);
            }
            None => {
                let name = if schema.lookup("properties").is_some() {
                    "object"
                } else if schema.lookup("items").is_some() {
                    "array"
                } else {
                    let value = schema
                        .lookup("const")
                        .or_else(|| items(schema, "enum").next());
                    match value.map(|value| value.kind()) {
                        Some(JsonKind::String(_)) => "string",
                        Some(JsonKind::Number(_)) => "number",
                        Some(JsonKind::Bool(_)) => "boolean",
                        _ => "any",
                    }
                };
                self.push_simple_type(out, schema, name, depth);
            }
        }
        if flag(schema, "nullable") {
            push_words(out, " or null");
        }
    }

    fn push_simple_type(
        &self,
        out: &mut Vec<Inline>,
        schema: JsonValue<'t>,
        name: &str,
        depth: usize,
    ) {
        let inner = match name {
            "array" => schema.lookup("items").map(|inner| ("array of ", inner)),
            "object" => schema
                .lookup("additionalProperties")
                .filter(|inner| inner.kind() == JsonKind::Object)
                .filter(|_| schema.lookup("properties").is_none())
                .map(|inner| ("map of ", inner)),
            _ => None,
        };
        if let Some((words, inner)) = inner {
            push_words(out, words);
            return self.push_type(out, inner, depth + 1);
        }
        push_words(out, name);
        let format = text(schema, "format");
        if !format.is_empty() {
            push_words(out, " (");
            push_words(out, format);
            push_words(out, ")");
        }
    }

    pub(crate) fn facts(&self, schema: JsonValue<'t>) -> Vec<Inline> {
        // One pass over the keys uses less fuel than one lookup for each fact.
        let mut found = [None; FACTS.len()];
        for (key, value) in schema.entries() {
            let place = FACTS.iter().position(|(known, _)| *known == key);
            if let Some(slot) = place.and_then(|place| found.get_mut(place)) {
                *slot = Some(value);
            }
        }
        let mut out = Vec::new();
        for ((key, name), value) in FACTS.into_iter().zip(found) {
            let name = match key {
                "minimum" if flag(schema, "exclusiveMinimum") => "More than",
                "maximum" if flag(schema, "exclusiveMaximum") => "Less than",
                _ => name,
            };
            match value {
                Some(value) if FLAGS.contains(&key) => {
                    if value.kind() == JsonKind::Bool(true) {
                        push_fact(&mut out, name, "");
                    }
                }
                // OpenAPI 3.0 has a flag in place of the number of these keys.
                Some(value)
                    if matches!(value.kind(), JsonKind::Bool(_))
                        && key.starts_with("exclusive") => {}
                Some(value) => push_fact(&mut out, name, &shown(value)),
                None => {}
            }
        }
        if let Some(discriminator) = schema.lookup("discriminator") {
            push_fact(
                &mut out,
                "Discriminator",
                text(discriminator, "propertyName"),
            );
        }
        push_values(&mut out, "One of", schema);
        if let Some(inner) = schema.lookup("items") {
            push_values(&mut out, "Each item is one of", inner);
        }
        let example = schema
            .lookup("example")
            .or_else(|| items(schema, "examples").next());
        if let Some(example) = example {
            push_fact(&mut out, "Example", &shown(example));
        }
        out
    }

    pub(crate) fn field_rows(
        &self,
        page: &mut Page<'_>,
        schema: JsonValue<'t>,
    ) -> Result<Vec<FieldRow>, Failure> {
        let mut rows = Vec::new();
        self.push_fields(page, schema, "", 0, &mut rows)?;
        Ok(rows)
    }

    fn push_fields(
        &self,
        page: &mut Page<'_>,
        schema: JsonValue<'t>,
        prefix: &str,
        depth: usize,
        rows: &mut Vec<FieldRow>,
    ) -> Result<(), Failure> {
        if depth > MAX_SCHEMA_DEPTH {
            return Ok(());
        }
        for (key, _) in COMPOSED {
            for part in items(schema, key) {
                self.push_fields(page, part, prefix, depth + 1, rows)?;
            }
        }
        if let Some(inner) = schema.lookup("items") {
            let prefix = format!("{prefix}[].");
            return self.push_fields(page, inner, &prefix, depth + 1, rows);
        }
        let required: BTreeSet<&str> = items(schema, "required")
            .filter_map(|name| name.as_str())
            .collect();
        let properties = schema.lookup("properties");
        for (name, property) in properties.into_iter().flat_map(|p| p.entries()) {
            page.take_item()?;
            let path = format!("{prefix}{name}");
            let facts = self.facts(property);
            rows.push([
                code_cell(&path),
                cell(self.type_of(property)),
                flag_cell(required.contains(name)),
                page.description(text(property, "description"), facts)?,
            ]);
            let inner = match property.lookup("items") {
                Some(_) => path,
                None => format!("{path}."),
            };
            self.push_fields(page, property, &inner, depth + 1, rows)?;
        }
        if let Some(inner) = schema.lookup("additionalProperties") {
            self.push_fields(page, inner, &format!("{prefix}*."), depth + 1, rows)?;
        }
        Ok(())
    }

    pub(crate) fn write_fields(
        &self,
        page: &mut Page<'_>,
        schema: JsonValue<'t>,
    ) -> Result<(), Failure> {
        let rows = self.field_rows(page, schema)?;
        page.table(FIELD_HEAD, rows)
    }

    pub(crate) fn write_all(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        let Some(components) = self.root.lookup("components") else {
            return Ok(());
        };
        for (index, (name, schema)) in entries(components, "schemas").enumerate() {
            if index == 0 {
                page.section(1, "Schemas")?;
            }
            page.heading(2, &anchor("schema", name), words(name))?;
            page.describe(text(schema, "description"), 2)?;
            let facts = self.facts(schema);
            let kind = self.type_of(schema);
            let is_plain_object = kind.as_slice() == words("object").as_slice();
            if !is_plain_object || schema.lookup("properties").is_none() {
                let mut line = words("Type");
                line.push(Inline::Space);
                line.extend(kind);
                push_words(&mut line, ".");
                extend_facts(&mut line, facts);
                page.para(line)?;
            } else {
                page.para(facts)?;
            }
            self.write_fields(page, schema)?;
        }
        Ok(())
    }
}

pub(crate) fn push_values(out: &mut Vec<Inline>, name: &str, schema: JsonValue<'_>) {
    let values: Vec<_> = items(schema, "enum")
        .map(|value| vec![code(&shown(value))])
        .collect();
    if values.is_empty() {
        return;
    }
    let mut fact = words(name);
    fact.push(Inline::Space);
    fact.append(&mut join(values, ", "));
    push_words(&mut fact, ".");
    extend_facts(out, fact);
}
