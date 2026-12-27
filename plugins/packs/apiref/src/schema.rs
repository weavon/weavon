use std::borrow::Cow;
use std::collections::BTreeSet;

use weavon_ast::Inline;
use weavon_plugin_kit::doc::{concat, copy, push_words, words};
use weavon_plugin_kit::json::{JsonKind, JsonValue};
use weavon_plugin_kit::text::replace;
use weavon_plugin_kit::work::{can_find_name, push};
use weavon_plugin_sdk::{Failure, proceed};

use crate::Rows;
use crate::page::{
    Page, anchor, cell, code, code_cell, extend, extend_facts, flag_cell, join, link, push_fact,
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

type FieldRows = Rows<4>;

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
        JsonKind::Array | JsonKind::Object => Cow::Owned(value.to_json(0)),
    }
}

/// Different names, in the order of their bytes.
pub(crate) struct NameSet<'t>(pub(crate) BTreeSet<&'t str>);

impl<'t> NameSet<'t> {
    pub(crate) fn new(names: impl Iterator<Item = &'t str>) -> Self {
        let mut set = BTreeSet::new();
        // `collect` sorts all the names after the last question to the host.
        set.extend(names.take_while(|name| can_find_name(name.len())));
        NameSet(set)
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        can_find_name(name.len()) && self.0.contains(name)
    }
}

fn unescape(part: &str) -> Cow<'_, str> {
    const UNITS_PER_BYTE: u64 = 110;
    if !proceed(part.len() as u64 * UNITS_PER_BYTE) {
        return Cow::Borrowed("");
    }
    if !part.contains(['~', '%']) {
        return Cow::Borrowed(part);
    }
    let decoded = weavon_archive::media::decode_percent_bytes(part, part.len())
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_else(|| copy(part));
    Cow::Owned(replace(&replace(&decoded, "~1", "/"), "~0", "~"))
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
    names: NameSet<'t>,
}

impl<'t> Schemas<'t> {
    pub(crate) fn new(root: JsonValue<'t>) -> Self {
        let components = root.lookup("components");
        let schemas = components.into_iter().flat_map(|c| entries(c, "schemas"));
        Schemas {
            root,
            names: NameSet::new(schemas.map(|(name, _)| name)),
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
        if is_schema && self.names.contains(&name) {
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
        let mut out = Vec::new();
        // One pass over the keys uses less fuel than one lookup for each fact.
        let mut found = [None; FACTS.len()];
        let mut has_facts = false;
        for (key, value) in schema.entries().filter(|(key, _)| *key != "type") {
            has_facts = true;
            let place = FACTS.iter().position(|(known, _)| *known == key);
            if let Some(slot) = place.and_then(|place| found.get_mut(place)) {
                *slot = Some(value);
            }
        }
        if !has_facts {
            return out;
        }
        for ((key, name), value) in FACTS.into_iter().zip(found) {
            let Some(value) = value else {
                continue;
            };
            let name = match key {
                "minimum" if flag(schema, "exclusiveMinimum") => "More than",
                "maximum" if flag(schema, "exclusiveMaximum") => "Less than",
                _ => name,
            };
            match value.kind() {
                kind if FLAGS.contains(&key) => {
                    if kind == JsonKind::Bool(true) {
                        push_fact(&mut out, name, "");
                    }
                }
                // OpenAPI 3.0 has a flag in place of the number of these keys.
                JsonKind::Bool(_) if key.starts_with("exclusive") => {}
                _ => push_fact(&mut out, name, &shown(value)),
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
    ) -> Result<FieldRows, Failure> {
        let mut rows = FieldRows::default();
        self.push_fields(page, schema, "", 0, &mut rows)?;
        Ok(rows)
    }

    fn push_fields(
        &self,
        page: &mut Page<'_>,
        schema: JsonValue<'t>,
        prefix: &str,
        depth: usize,
        rows: &mut FieldRows,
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
            let prefix = concat(&[prefix, "[]."]);
            return self.push_fields(page, inner, &prefix, depth + 1, rows);
        }
        let required = items(schema, "required").filter_map(|name| name.as_str());
        let required = NameSet::new(required);
        let properties = schema.lookup("properties");
        for (name, property) in properties.into_iter().flat_map(|p| p.entries()) {
            page.take_item()?;
            let path = concat(&[prefix, name]);
            let facts = self.facts(property);
            let description = page.description(text(property, "description"), facts)?;
            let row = [
                code_cell(&path),
                cell(self.type_of(property)),
                flag_cell(required.contains(name)),
                description,
            ];
            push(rows, row)?;
            let inner = match property.lookup("items") {
                Some(_) => path,
                None => concat(&[&path, "."]),
            };
            self.push_fields(page, property, &inner, depth + 1, rows)?;
        }
        if let Some(inner) = schema.lookup("additionalProperties") {
            self.push_fields(page, inner, &concat(&[prefix, "*."]), depth + 1, rows)?;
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
                extend(&mut line, kind);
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
    let values = items(schema, "enum").map(|value| vec![code(&shown(value))]);
    let mut values = values.peekable();
    if values.peek().is_none() {
        return;
    }
    let mut fact = words(name);
    extend_facts(&mut fact, join(values, ", "));
    push_words(&mut fact, ".");
    extend_facts(out, fact);
}
