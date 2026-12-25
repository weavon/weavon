//! The JSON view of a YAML node from `weavon-yaml`, as Pandoc decodes a
//! defaults file or a metadata file through Aeson, and a JSON reader that
//! gives the same nodes.

use crate::lists::CollectVec as _;
use weavon::ast::sort::SortCold;

use weavon::ast::json::JsonWriter;
use weavon_yaml::{Kind, Mark, Node, Style, Value, YamlError};

use crate::settings::VarJson;

/// The accessors that the decoders of the program use.
pub(crate) trait NodeExt {
    /// The position of the node.
    fn mark(&self) -> Mark;
    /// The source text of a scalar, for a mapping key or a name.
    fn as_str(&self) -> Option<&str>;
    /// The value of the node. Null for NaN.
    fn resolve(&self) -> Value<'_>;
    /// True for null.
    fn is_null(&self) -> bool;
    /// The Boolean value.
    fn as_bool(&self) -> Option<bool>;
    /// True for a JSON string.
    fn is_string(&self) -> bool;
    /// The text of a scalar as Pandoc prints a YAML value as a string: a
    /// number in its normal form, null as an empty string.
    fn text_form(&self) -> Option<String>;
    /// The name of the JSON type, as Aeson prints it in an error.
    fn type_name(&self) -> &'static str;
    /// The compact JSON text of the value.
    fn to_json(&self) -> String;
    /// The JSON value for template variables, preserving exact decimal number
    /// precision without rounding through `f64`.
    fn to_variable_json(&self) -> VarJson;
}

impl NodeExt for Node {
    fn mark(&self) -> Mark {
        self.mark
    }

    fn as_str(&self) -> Option<&str> {
        self.scalar_text()
    }

    fn resolve(&self) -> Value<'_> {
        // `weavon_yaml::parse` checks each tagged scalar, so a parsed node
        // always has a value.
        self.value().unwrap_or(Value::Null)
    }

    fn is_null(&self) -> bool {
        self.resolve() == Value::Null
    }

    fn as_bool(&self) -> Option<bool> {
        match self.resolve() {
            Value::Bool(b) => Some(b),
            _ => None,
        }
    }

    fn is_string(&self) -> bool {
        matches!(self.resolve(), Value::String(_))
    }

    fn text_form(&self) -> Option<String> {
        Some(match self.resolve() {
            Value::Null => String::new(),
            Value::Bool(b) => b.to_string(),
            Value::Integer(n) => n.to_string(),
            Value::Float(text) => text,
            Value::String(text) => text.to_owned(),
            Value::Sequence(_) | Value::Mapping(_) => return None,
        })
    }

    fn type_name(&self) -> &'static str {
        match self.resolve() {
            Value::Null => "Null",
            Value::Bool(_) => "Boolean",
            Value::Integer(_) | Value::Float(_) => "Number",
            Value::String(_) => "String",
            Value::Sequence(_) => "Array",
            Value::Mapping(_) => "Object",
        }
    }

    fn to_json(&self) -> String {
        let mut writer = JsonWriter::new();
        write_node_json(self, &mut writer);
        writer.into_string()
    }

    fn to_variable_json(&self) -> VarJson {
        match self.resolve() {
            Value::Null => VarJson::Null,
            Value::Bool(b) => VarJson::Bool(b),
            Value::Integer(n) => VarJson::Number(n.to_string()),
            Value::Float(text) => {
                VarJson::String(crate::template::number_display(&text).unwrap_or(text))
            }
            Value::String(text) => VarJson::String(text.to_owned()),
            Value::Sequence(items) => {
                VarJson::Array(items.iter().map(NodeExt::to_variable_json).collect_vec())
            }
            Value::Mapping(entries) => {
                let mut fields = Vec::with_capacity(entries.len());
                for (key, value) in entries.iter().rev() {
                    fields.push((
                        key.text_form().unwrap_or_default(),
                        value.to_variable_json(),
                    ));
                }
                fields.sort_cold_by(|a, b| a.0.cmp(&b.0));
                fields.dedup_by(|a, b| a.0 == b.0);
                VarJson::Object(fields)
            }
        }
    }
}

fn write_node_json(node: &Node, writer: &mut JsonWriter) {
    match node.resolve() {
        Value::Null => {
            writer.null();
        }
        Value::Bool(b) => {
            writer.bool(b);
        }
        Value::Integer(n) => {
            writer.i64(n);
        }
        Value::Float(text) => match text.parse::<f64>() {
            Ok(number) if number.is_finite() => {
                writer.f64(number);
            }
            _ => {
                writer.str(&text);
            }
        },
        Value::String(text) => {
            writer.str(text);
        }
        Value::Sequence(items) => {
            writer.array(|w| {
                for item in items {
                    w.item(|w| write_node_json(item, w));
                }
            });
        }
        Value::Mapping(entries) => {
            let mut sorted: Vec<(String, &Node)> = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let key = k.text_form().unwrap_or_default();
                if let Some(slot) = sorted.iter_mut().find(|(existing, _)| *existing == key) {
                    slot.1 = v;
                } else {
                    sorted.push((key, v));
                }
            }
            sorted.sort_cold_by(|a, b| a.0.cmp(&b.0));
            writer.object(|w| {
                for (k, v) in sorted {
                    w.field(&k, |w| write_node_json(v, w));
                }
            });
        }
    }
}

const START: Mark = Mark { line: 1, column: 1 };

fn scalar(text: String, style: Style) -> Node {
    Node {
        mark: START,
        tag: None,
        kind: Kind::Scalar { text, style },
    }
}

fn json_value_to_node(value: weavon::ast::json::JsonValue<'_>) -> Node {
    use weavon::ast::json::JsonKind;
    match value.kind() {
        JsonKind::Null => scalar("null".to_owned(), Style::Plain),
        JsonKind::Bool(b) => scalar(b.to_string(), Style::Plain),
        JsonKind::Number(text) => scalar(text.to_owned(), Style::Plain),
        JsonKind::String(text) => scalar(text.to_owned(), Style::DoubleQuoted),
        JsonKind::Array => Node {
            mark: START,
            tag: None,
            kind: Kind::Sequence(value.items().map(json_value_to_node).collect_vec()),
        },
        JsonKind::Object => {
            let mut entries: Vec<(Node, Node)> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for (key, item) in value.entries() {
                if seen.insert(key) {
                    entries.push((
                        scalar(key.to_owned(), Style::DoubleQuoted),
                        json_value_to_node(item),
                    ));
                }
            }
            Node {
                mark: START,
                tag: None,
                kind: Kind::Mapping(entries),
            }
        }
    }
}

/// Parses a JSON text into a node: keys stay in source order, the first of
/// two equal keys wins, and number lexemes keep full precision. Syntax errors
/// use the Aeson text.
pub(crate) fn parse_json(text: &str) -> Result<Node, String> {
    use weavon::ast::json::{DEFAULT_MAX_DEPTH, parse_value};
    let tape = parse_value(text, DEFAULT_MAX_DEPTH).map_err(|error| error.to_string())?;
    Ok(json_value_to_node(tape.root()))
}

/// Returns the text of a YAML file in the encoding that its first bytes
/// give, as the YAML specification (section 5.2) detects it: UTF-32 and
/// UTF-16 in both byte orders, with or without a byte order mark, else UTF-8
/// (see [`utf8_text`]). An invalid UTF-16 or UTF-32 sequence becomes U+FFFD.
pub(crate) fn decode_text(bytes: &[u8]) -> Result<std::borrow::Cow<'_, str>, YamlError> {
    use std::borrow::Cow;
    let units = |data: &[u8], size: usize, big: bool| -> Vec<u32> {
        data.chunks(size)
            .map(|chunk| {
                let mut unit = 0u32;
                for index in 0..size {
                    let byte = u32::from(chunk.get(index).copied().unwrap_or(0));
                    let shift = if big { size - 1 - index } else { index } * 8;
                    unit |= byte << shift;
                }
                unit
            })
            .collect_vec()
    };
    let utf32 = |data: &[u8], big: bool| -> String {
        units(data, 4, big)
            .into_iter()
            .map(|unit| char::from_u32(unit).unwrap_or('\u{fffd}'))
            .collect()
    };
    let utf16 = |data: &[u8], big: bool| -> String {
        let units: Vec<u16> = units(data, 2, big)
            .into_iter()
            .map(|unit| u16::try_from(unit).unwrap_or(0xfffd))
            .collect_vec();
        char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{fffd}'))
            .collect()
    };
    let text = match bytes {
        [0, 0, 0xfe, 0xff, rest @ ..] => utf32(rest, true),
        [0, 0, 0, _, ..] => utf32(bytes, true),
        [0xff, 0xfe, 0, 0, rest @ ..] => utf32(rest, false),
        [_, 0, 0, 0, ..] => utf32(bytes, false),
        [0xfe, 0xff, rest @ ..] => utf16(rest, true),
        [0, _, ..] => utf16(bytes, true),
        [0xff, 0xfe, rest @ ..] => utf16(rest, false),
        [_, 0, ..] => utf16(bytes, false),
        _ => return utf8_text(bytes).map(Cow::Borrowed),
    };
    Ok(Cow::Owned(text))
}

/// Returns the text of a YAML file, or the error of Pandoc at the first byte
/// that is not UTF-8. The error shows the line up to that byte.
pub(crate) fn utf8_text(bytes: &[u8]) -> Result<&str, YamlError> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    std::str::from_utf8(bytes).map_err(|error| {
        let valid = std::str::from_utf8(bytes.get(..error.valid_up_to()).unwrap_or_default())
            .unwrap_or_default();
        let line_start = valid.rfind('\n').map_or(0, |index| index + 1);
        let mark = Mark {
            line: valid.matches('\n').count() + 1,
            column: valid.get(line_start..).unwrap_or_default().chars().count() + 1,
        };
        YamlError::at(valid, mark, "invalid UTF-8")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(text: &str) -> Node {
        weavon_yaml::parse_single(text, weavon_yaml::Limits::default()).unwrap()
    }

    #[test]
    fn json_keeps_the_first_of_two_equal_keys_and_the_order() {
        let node = parse_json(r#"{"b":1,"a":{"x":1,"x":2},"b":2,"c":"1.5","d":2.5}"#).unwrap();
        let Kind::Mapping(entries) = &node.kind else {
            panic!("not a map")
        };
        let keys: Vec<_> = entries.iter().filter_map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["b", "a", "c", "d"]);
        assert_eq!(entries[0].1.resolve(), Value::Integer(1));
        assert_eq!(entries[2].1.type_name(), "String");
        assert_eq!(entries[3].1.type_name(), "Number");
        let json = node.to_json();
        let tape = weavon::ast::json::parse_value(&json, 16).unwrap();
        assert_eq!(
            tape.root()
                .lookup("a")
                .unwrap()
                .lookup("x")
                .unwrap()
                .as_i64(),
            Some(1)
        );
        assert_eq!(
            parse_json("{").unwrap_err(),
            "Unexpected end-of-input, expecting record key literal or }"
        );
        assert!(parse_json("{} x").is_err());
    }

    #[test]
    fn the_json_view_follows_aeson() {
        let node = yaml("a: 1\nb: [x, 'y']\nc: &k {d: true}\ne: *k\nf: ~\ng: 1.50\nh: '2'\n");
        assert_eq!(
            node.to_json(),
            r#"{"a":1,"b":["x","y"],"c":{"d":true},"e":{"d":true},"f":null,"g":1.5,"h":"2"}"#
        );
        let names: Vec<_> = match &node.kind {
            Kind::Mapping(entries) => entries.iter().map(|(_, v)| v.type_name()).collect(),
            _ => panic!("not a map"),
        };
        assert_eq!(
            names,
            [
                "Number", "Array", "Object", "Object", "Null", "Number", "String"
            ]
        );
        assert_eq!(yaml("1.0e20\n").text_form().as_deref(), Some("1.0e20"));
        assert_eq!(yaml("null\n").text_form().as_deref(), Some(""));
        assert_eq!(yaml("[a]\n").text_form(), None);
    }

    #[test]
    fn variable_json_keeps_the_last_value_when_yaml_keys_have_the_same_text() {
        let node = Node {
            mark: Mark::default(),
            tag: None,
            kind: Kind::Mapping(vec![
                (yaml("z"), yaml("last")),
                (yaml("1"), yaml("number key")),
                (yaml("'1'"), yaml("string key")),
                (yaml("a"), yaml("first")),
            ]),
        };
        assert_eq!(
            node.to_variable_json(),
            VarJson::Object(vec![
                ("1".into(), VarJson::String("string key".into())),
                ("a".into(), VarJson::String("first".into())),
                ("z".into(), VarJson::String("last".into())),
            ])
        );
    }
}
