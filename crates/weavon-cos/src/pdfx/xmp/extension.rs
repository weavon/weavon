//! The extension schemas of a packet (ISO 19005-2, 6.6.2.3.3).

use std::collections::BTreeMap;

use super::types::{self, Structure, Structures};
use super::value::{Item, Value};
use crate::pdfx::xml::QName;
use crate::syntax::is_one_of;

const SCHEMA: &str = "http://www.aiim.org/pdfa/ns/schema#";
const PROPERTY: &str = "http://www.aiim.org/pdfa/ns/property#";
const TYPE: &str = "http://www.aiim.org/pdfa/ns/type#";
const FIELD: &str = "http://www.aiim.org/pdfa/ns/field#";

/// The names and the types of a schema.
pub(super) struct Schema {
    pub(super) properties: BTreeMap<String, String>,
    pub(super) structures: Structures,
}

/// The last schema of each namespace.
pub(super) type Schemas = BTreeMap<String, Schema>;

/// The fields of one description. Each text is there and is simple text.
struct Description<'v> {
    texts: Vec<&'v str>,
    list: &'v [Item],
    second_list: &'v [Item],
}

/// Reads the fields `texts` and the optional ordered arrays `lists` of
/// `value`. Returns `None` when a field is missing, is unknown, or has a
/// value of another kind.
fn description<'v>(
    value: &'v Value,
    namespace: &str,
    texts: &str,
    lists: [&str; 2],
) -> Option<Description<'v>> {
    let Value::Structure(fields) = value else {
        return None;
    };
    let is_known = |(name, _): &(QName, Value)| {
        *name.namespace == *namespace
            && (is_one_of(name.local.as_bytes(), texts) || lists.contains(&&*name.local))
    };
    if !fields.iter().all(is_known) {
        return None;
    }
    let field = |local: &str| fields.iter().find(|(name, _)| name.local == local);
    let texts = texts.split(' ').map(|local| match field(local) {
        Some((_, Value::Text(text))) => Some(&**text),
        _ => None,
    });
    let list = |local: &str| match field(local) {
        None => Some(&[][..]),
        Some((_, Value::Array(b'S' | b'A', items))) => Some(&items[..]),
        Some(_) => None,
    };
    Some(Description {
        texts: texts.collect::<Option<_>>()?,
        list: list(lists[0])?,
        second_list: list(lists[1])?,
    })
}

/// Reads the value of `pdfaExtension:schemas`. Returns `None` when a
/// description does not have the fields of ISO 19005-2, Tables 5 to 9.
pub(super) fn read(value: &Value) -> Option<Schemas> {
    let Value::Array(b'B', items) = value else {
        return None;
    };
    items.iter().map(|item| schema(&item.value)).collect()
}

fn schema(value: &Value) -> Option<(String, Schema)> {
    let texts = "namespaceURI schema prefix";
    let found = description(value, SCHEMA, texts, ["property", "valueType"])?;
    let mut structures = Structures::new();
    let mut lists = Vec::new();
    for item in found.second_list {
        let texts = "type namespaceURI prefix description";
        let found = description(&item.value, TYPE, texts, ["field", ""])?;
        let structure = structures.entry(found.texts[0].to_owned());
        structure.or_insert_with(|| Structure {
            namespace: found.texts[1].to_owned(),
            fields: BTreeMap::new(),
        });
        lists.push((found.texts[0], found.list));
    }
    for (name, list) in lists {
        for item in list {
            let texts = "name valueType description";
            let found = description(&item.value, FIELD, texts, ["", ""])?;
            let value_type = types::parse(found.texts[1], &structures)?;
            if let Some(structure) = structures.get_mut(name) {
                let field = structure.fields.entry(found.texts[0].to_owned());
                field.or_insert(value_type);
            }
        }
    }
    let mut properties = BTreeMap::new();
    for item in found.list {
        let texts = "name valueType category description";
        let found = description(&item.value, PROPERTY, texts, ["", ""])?;
        if !is_one_of(found.texts[2].as_bytes(), "internal external") {
            return None;
        }
        let value_type = types::parse(found.texts[1], &structures)?;
        let property = properties.entry(found.texts[0].to_owned());
        property.or_insert(value_type);
    }
    let schema = Schema {
        properties,
        structures,
    };
    Some((found.texts[0].to_owned(), schema))
}
