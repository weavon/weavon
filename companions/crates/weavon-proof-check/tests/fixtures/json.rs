//! An editable JSON tree with canonical output.

use std::{
    collections::BTreeMap,
    ops::{Index, IndexMut},
};
use weavon_base::{
    Fuel,
    json::{JsonKind, JsonRef, JsonValue},
};

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    /// A number, a Boolean or null.
    Raw(String),
    Text(String),
    List(Vec<Json>),
    Map(BTreeMap<String, Json>),
}

impl Json {
    pub fn parse(text: &str) -> Self {
        let doc = JsonValue::parse(text, &mut Fuel::new(1 << 26, 1 << 28, 64));
        Self::copy(doc.expect(text).root())
    }
    fn copy(node: JsonRef<'_>) -> Self {
        match node.kind() {
            JsonKind::Null => Self::Raw("null".into()),
            JsonKind::Bool(b) => Self::Raw(b.to_string()),
            JsonKind::Number(n) => Self::Raw(n.into()),
            JsonKind::String(s) => Self::Text(s.into()),
            JsonKind::Array(len) => Self::List(
                (0..len)
                    .map(|i| Self::copy(node.element(i).unwrap()))
                    .collect(),
            ),
            JsonKind::Object(len) => {
                let fields = (0..len).map(|i| node.field(i).unwrap());
                Self::Map(fields.map(|(key, x)| (key.into(), Self::copy(x))).collect())
            }
        }
    }
    pub fn text(&self) -> &str {
        match self {
            Self::Text(s) | Self::Raw(s) => s,
            _ => panic!("not a scalar"),
        }
    }
    pub fn list(&mut self) -> &mut Vec<Json> {
        match self {
            Self::List(all) => all,
            _ => panic!("not an array"),
        }
    }
    pub fn map(&mut self) -> &mut BTreeMap<String, Json> {
        match self {
            Self::Map(all) => all,
            _ => panic!("not an object"),
        }
    }
    /// Compact text with sorted keys.
    pub fn write(&self) -> String {
        match self {
            Self::Raw(s) => s.clone(),
            Self::Text(s) => quote(s),
            Self::List(all) => {
                let all: Vec<_> = all.iter().map(Self::write).collect();
                format!("[{}]", all.join(","))
            }
            Self::Map(all) => {
                let field = |(key, x): (&String, &Self)| format!("{}:{}", quote(key), x.write());
                let all: Vec<_> = all.iter().map(field).collect();
                format!("{{{}}}", all.join(","))
            }
        }
    }
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out + "\""
}

impl Index<&str> for Json {
    type Output = Json;
    fn index(&self, key: &str) -> &Json {
        match self {
            Self::Map(all) => &all[key],
            _ => panic!("not an object"),
        }
    }
}
impl IndexMut<&str> for Json {
    fn index_mut(&mut self, key: &str) -> &mut Json {
        self.map()
            .entry(key.into())
            .or_insert(Json::Raw("null".into()))
    }
}
impl Index<usize> for Json {
    type Output = Json;
    fn index(&self, at: usize) -> &Json {
        match self {
            Self::List(all) => &all[at],
            _ => panic!("not an array"),
        }
    }
}
impl IndexMut<usize> for Json {
    fn index_mut(&mut self, at: usize) -> &mut Json {
        &mut self.list()[at]
    }
}
impl From<&str> for Json {
    fn from(s: &str) -> Self {
        Self::Text(s.into())
    }
}
impl From<i64> for Json {
    fn from(n: i64) -> Self {
        Self::Raw(n.to_string())
    }
}
