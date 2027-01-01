use weavon_ast::json::{JsonKind, JsonTape, JsonValue};

use super::pattern::Pattern;
use crate::error::{BoxedError, IndexError, Result};
use crate::fold::fold;
use crate::limits::check_limit;

const MAX_SCHEMA_BYTES: usize = 1 << 20;
const MAX_SCHEMA_VALUES: usize = 1 << 16;
const MAX_FIELDS: usize = 4096;
const MAX_DEPTH: usize = 16;
const MAX_DESCRIPTION_WORDS: usize = 6;
const SYNONYMS: &str = "amt=amount nbr=number no=number num=number pct=percent qty=quantity";

pub(super) struct Node {
    pub(super) name: String,
    pub(super) labels: Vec<Vec<String>>,
    pub(super) required: bool,
    pub(super) shape: Shape,
    pub(super) checks: Vec<Check>,
}

pub(super) enum Shape {
    Object(Vec<Node>),
    Array(Box<Node>),
    Scalar(Scalar),
}

pub(super) struct Scalar {
    pub(super) kind: Kind,
    pub(super) choices: Vec<String>,
    pub(super) pattern: Option<Pattern>,
    pub(super) money: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    String,
    Number,
    Integer,
    Boolean,
    Date,
}

impl Kind {
    pub(super) fn numeric(self) -> bool {
        matches!(self, Kind::Number | Kind::Integer)
    }
}

pub(super) enum Check {
    Sum(Vec<Operand>),
    Product(Vec<Operand>),
    NotBefore(String),
}

impl Check {
    pub(super) fn rule(&self) -> &'static str {
        match self {
            Check::Sum(_) => "x-sum",
            Check::Product(_) => "x-product",
            Check::NotBefore(_) => "x-not-before",
        }
    }
}

pub(super) struct Operand {
    pub(super) negative: bool,
    pub(super) source: Source,
}

pub(super) enum Source {
    Field(String),
    Items { array: String, field: String },
}

impl Node {
    pub(super) fn child(&self, name: &str) -> Option<&Node> {
        match &self.shape {
            Shape::Object(children) => children.iter().find(|child| child.name == name),
            _ => None,
        }
    }

    pub(super) fn scalar_kind(&self) -> Option<Kind> {
        match &self.shape {
            Shape::Scalar(scalar) => Some(scalar.kind),
            _ => None,
        }
    }
}

fn invalid(pointer: &str, reason: &str) -> BoxedError {
    IndexError::InvalidSchema {
        pointer: pointer.to_owned(),
        reason: reason.to_owned(),
    }
    .into()
}

fn string<'a>(value: JsonValue<'a>, pointer: &str, reason: &str) -> Result<&'a str> {
    match value.as_str() {
        Some(text) => Ok(text),
        None => Err(invalid(pointer, reason)),
    }
}

fn each_string<'a>(
    list: JsonValue<'a>,
    pointer: &str,
    reason: &str,
    each: &mut dyn FnMut(&'a str) -> Result<()>,
) -> Result<()> {
    for item in list.items() {
        each(string(item, pointer, reason)?)?;
    }
    Ok(())
}

pub(super) fn parse(text: &str) -> Result<Node> {
    check_limit(
        "max_schema_bytes",
        text.len() as u64,
        MAX_SCHEMA_BYTES as u64,
    )?;
    let tape = JsonTape::parse_with_max_values(text.as_bytes(), MAX_SCHEMA_VALUES)
        .map_err(|error| invalid("", &error.to_string()))?;
    let mut fields = 0;
    let root = node(tape.root(), "", "", 0, &mut fields)?;
    if !matches!(root.shape, Shape::Object(_)) {
        return Err(invalid("", cold!("the root schema is not of type object")));
    }
    Ok(root)
}

fn node(
    value: JsonValue<'_>,
    pointer: &str,
    name: &str,
    depth: usize,
    fields: &mut usize,
) -> Result<Node> {
    if !matches!(value.kind(), JsonKind::Object) {
        return Err(invalid(pointer, cold!("a schema is not a JSON object")));
    }
    *fields += 1;
    check_limit("max_schema_fields", *fields as u64, MAX_FIELDS as u64)?;
    check_limit("max_schema_depth", depth as u64, MAX_DEPTH as u64)?;
    if value.lookup("$ref").is_some() {
        return Err(invalid(pointer, cold!("$ref is not supported")));
    }
    let text = |key: &str| value.lookup(key).and_then(|v| v.as_str());
    let shape = match schema_type(value, pointer)? {
        "object" => Shape::Object(properties(value, pointer, depth, fields)?),
        "array" => {
            let items_pointer = weavon_data::concat2(pointer, "/items");
            let Some(items) = value.lookup("items") else {
                return Err(invalid(pointer, cold!("an array has no items schema")));
            };
            Shape::Array(Box::new(node(
                items,
                &items_pointer,
                name,
                depth + 1,
                fields,
            )?))
        }
        kind => Shape::Scalar(scalar(value, pointer, kind)?),
    };
    let mut labels: Vec<Vec<String>> = Vec::new();
    let mut add = |label: &str| {
        let words = label_words(label);
        if !words.is_empty() && !labels.contains(&words) {
            labels.push(words);
        }
    };
    add(&humanize(name));
    if let Some(title) = text("title") {
        add(title);
    }
    if let Some(description) = text("description")
        && description.split_whitespace().count() <= MAX_DESCRIPTION_WORDS
    {
        add(description);
    }
    if let Some(extra) = value.lookup("x-labels") {
        each_string(
            extra,
            pointer,
            cold!("a label of x-labels is not a string"),
            &mut |label| {
                add(label);
                Ok(())
            },
        )?;
    }
    Ok(Node {
        name: name.to_owned(),
        labels,
        required: false,
        shape,
        checks: checks(value, pointer)?,
    })
}

fn schema_type<'a>(value: JsonValue<'a>, pointer: &str) -> Result<&'a str> {
    let mut types = 0;
    let mut kind = "";
    let mut name = |name: &'a str| -> Result<()> {
        if name != "null" {
            types += 1;
            kind = name;
        }
        Ok(())
    };
    if let Some(found) = value.lookup("type") {
        match found.kind() {
            JsonKind::String(only) => name(only)?,
            JsonKind::Array => each_string(found, pointer, "a type is not a string", &mut name)?,
            _ => return Err(invalid(pointer, cold!("type is not a string or an array"))),
        }
    } else if value.lookup("properties").is_some() {
        return Ok("object");
    } else if value.lookup("items").is_some() {
        return Ok("array");
    } else if value.lookup("enum").is_some() {
        return Ok("string");
    } else {
        return Err(invalid(pointer, cold!("the schema has no type")));
    }
    if types != 1 {
        return Err(invalid(pointer, cold!("the schema has more than one type")));
    }
    if weavon_ast::is_name!(
        kind,
        "object" | "array" | "string" | "number" | "integer" | "boolean"
    ) {
        Ok(kind)
    } else {
        Err(invalid(pointer, cold!("the type is not known")))
    }
}

fn properties(
    value: JsonValue<'_>,
    pointer: &str,
    depth: usize,
    fields: &mut usize,
) -> Result<Vec<Node>> {
    let mut children = Vec::new();
    if let Some(properties) = value.lookup("properties") {
        if !matches!(properties.kind(), JsonKind::Object) {
            return Err(invalid(pointer, cold!("properties is not an object")));
        }
        for (name, child) in properties.entries() {
            let child_pointer =
                weavon_data::concat3(pointer, "/properties/", &escape_pointer(name));
            children.push(node(child, &child_pointer, name, depth + 1, fields)?);
        }
    }
    if let Some(required) = value.lookup("required") {
        each_string(
            required,
            pointer,
            cold!("a required name is not a string"),
            &mut |name| match children.iter_mut().find(|child| child.name == name) {
                Some(child) => {
                    child.required = true;
                    Ok(())
                }
                None => {
                    let reason = weavon_data::wrap_debug_str(
                        "required names ",
                        name,
                        ", which is not a property",
                    );
                    Err(invalid(pointer, &reason))
                }
            },
        )?;
    }
    for (index, child) in children.iter().enumerate() {
        let child_pointer =
            weavon_data::concat3(pointer, "/properties/", &escape_pointer(&child.name));
        for check in &child.checks {
            check_operands(&children, index, check, &child_pointer)?;
        }
    }
    Ok(children)
}

fn scalar(value: JsonValue<'_>, pointer: &str, kind: &str) -> Result<Scalar> {
    let format = value.lookup("format").and_then(|format| format.as_str());
    let kind = match (kind, format) {
        ("string", Some("date")) => Kind::Date,
        ("string", _) => Kind::String,
        ("number", _) => Kind::Number,
        ("integer", _) => Kind::Integer,
        _ => Kind::Boolean,
    };
    let pattern = match value.lookup("pattern") {
        Some(found) if kind == Kind::String => {
            let source = string(found, pointer, "pattern is not a string")?;
            Some(Pattern::parse(source).map_err(|reason| invalid(pointer, reason))?)
        }
        _ => None,
    };
    let mut choices = Vec::new();
    if let Some(found) = value.lookup("enum") {
        for item in found.items() {
            choices.push(match item.kind() {
                JsonKind::String(text) => text.to_owned(),
                JsonKind::Number(text) => text.to_owned(),
                JsonKind::Bool(flag) => flag.to_string(),
                _ => {
                    return Err(invalid(
                        pointer,
                        cold!("an enum value is not a string, number or boolean"),
                    ));
                }
            });
        }
    }
    Ok(Scalar {
        kind,
        choices,
        pattern,
        money: kind.numeric() && format == Some("currency"),
    })
}

fn checks(value: JsonValue<'_>, pointer: &str) -> Result<Vec<Check>> {
    let mut checks = Vec::new();
    for key in ["x-sum", "x-product"] {
        let Some(found) = value.lookup(key) else {
            continue;
        };
        let mut operands = Vec::new();
        let reason = weavon_data::concat3("an operand of ", key, " is not a string");
        each_string(found, pointer, &reason, &mut |text| {
            let (negative, text) = match text.strip_prefix('-') {
                Some(rest) => (true, rest),
                None => (false, text),
            };
            let source = match text.split_once("[].") {
                Some((array, field)) => Source::Items {
                    array: array.to_owned(),
                    field: field.to_owned(),
                },
                None => Source::Field(text.to_owned()),
            };
            operands.push(Operand { negative, source });
            Ok(())
        })?;
        if operands.is_empty() {
            return Err(invalid(
                pointer,
                &weavon_data::concat2(key, " has no operands"),
            ));
        }
        checks.push(if key == "x-sum" {
            Check::Sum(operands)
        } else {
            Check::Product(operands)
        });
    }
    if let Some(found) = value.lookup("x-not-before") {
        let name = string(found, pointer, cold!("x-not-before is not a string"))?;
        checks.push(Check::NotBefore(name.to_owned()));
    }
    Ok(checks)
}

fn check_operands(siblings: &[Node], index: usize, check: &Check, pointer: &str) -> Result<()> {
    let sibling = |name: &str| siblings.iter().find(|node| node.name == name);
    let want_numeric = |kind: Option<Kind>| kind.is_some_and(Kind::numeric);
    let own = siblings[index].scalar_kind();
    let fails = |what: &str| Err(invalid(pointer, what));
    match check {
        Check::Sum(operands) | Check::Product(operands) => {
            if !want_numeric(own) {
                return fails(&weavon_data::concat2(
                    check.rule(),
                    cold!(" is on a field that is not a number"),
                ));
            }
            for operand in operands {
                let kind = match &operand.source {
                    Source::Field(name) => sibling(name).and_then(Node::scalar_kind),
                    Source::Items { array, field } => {
                        match sibling(array).map(|node| &node.shape) {
                            Some(Shape::Array(items)) => {
                                items.child(field).and_then(Node::scalar_kind)
                            }
                            _ => None,
                        }
                    }
                };
                if !want_numeric(kind) {
                    return fails(&weavon_data::concat3(
                        "an operand of ",
                        check.rule(),
                        " is not a number field",
                    ));
                }
            }
        }
        Check::NotBefore(name) => {
            if own != Some(Kind::Date)
                || sibling(name).and_then(Node::scalar_kind) != Some(Kind::Date)
            {
                return fails(cold!("x-not-before needs two date fields"));
            }
        }
    }
    Ok(())
}

pub(super) fn escape_pointer(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

fn humanize(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut previous: Option<char> = None;
    for c in name.chars() {
        if c.is_uppercase() && previous.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit()) {
            out.push(' ');
        }
        out.push(if c == '_' || c == '-' { ' ' } else { c });
        previous = Some(c);
    }
    out
}

pub(super) fn label_words(text: &str) -> Vec<String> {
    let mut plain = String::with_capacity(text.len());
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            '#' => plain.push_str(" number "),
            '-' if plain.ends_with(char::is_alphanumeric)
                && chars.peek().is_some_and(|next| next.is_alphanumeric()) => {}
            _ => plain.push(c),
        }
    }
    let mut words = Vec::new();
    for word in fold(&plain).split(|c: char| !c.is_alphanumeric()) {
        let is_leading_number = words.is_empty() && word.bytes().all(|b| b.is_ascii_digit());
        if !word.is_empty() && !is_leading_number {
            words.push(canonical_word(word));
        }
    }
    words
}

pub(super) fn canonical_word(word: &str) -> String {
    SYNONYMS
        .split(' ')
        .filter_map(|pair| pair.split_once('='))
        .find_map(|(short, full)| (short == word).then_some(full))
        .unwrap_or(word)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_come_from_names_titles_and_short_descriptions() {
        assert_eq!(label_words("Invoice No. (original)"), ["invoice", "number"]);
        assert_eq!(label_words("Qty #"), ["quantity", "number"]);
        assert_eq!(label_words("4.2 Sub-total"), ["subtotal"]);
        assert_eq!(humanize("invoiceNumber"), "invoice Number");
        assert_eq!(humanize("unit_price-2"), "unit price 2");
        let root = parse(
            r#"{"type": "object", "properties": {"total": {"type": "number",
                "title": "Grand Total", "description": "Total amount due"}}}"#,
        )
        .unwrap();
        let Shape::Object(children) = &root.shape else {
            panic!("an object");
        };
        assert_eq!(
            children[0].labels,
            [
                vec!["total"],
                vec!["grand", "total"],
                vec!["total", "amount", "due"]
            ]
        );
    }

    #[test]
    fn schemas_that_cannot_be_used_are_errors() {
        for schema in [
            "[]",
            r#"{"type": "string"}"#,
            r#"{"type": "object", "properties": {"a": {"type": ["string", "number"]}}}"#,
            r#"{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["b"]}"#,
            r##"{"type": "object", "properties": {"a": {"$ref": "#/$defs/a"}}}"##,
            r#"{"type": "object", "properties": {"a": {"type": "string", "pattern": "(?=x)"}}}"#,
            r#"{"type": "object", "properties": {"a": {"type": "array"}}}"#,
            r#"{"type": "object", "properties": {"a": {"type": "number", "x-sum": ["b"]}, "b": {"type": "string"}}}"#,
            r#"{"type": "object", "properties": {"a": {"type": "string", "format": "date", "x-not-before": "b"}}}"#,
            "{",
        ] {
            assert!(
                matches!(
                    parse(schema).map_err(IndexError::from),
                    Err(IndexError::InvalidSchema { .. })
                ),
                "{schema}"
            );
        }
        let deep = format!(
            "{}{{\"type\": \"string\"}}{}",
            r#"{"type": "object", "properties": {"a": "#.repeat(20),
            "}}".repeat(20)
        );
        assert!(matches!(
            parse(&deep).map_err(IndexError::from),
            Err(IndexError::LimitExceeded { .. })
        ));
    }
}
