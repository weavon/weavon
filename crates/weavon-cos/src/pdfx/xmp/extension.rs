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

pub(super) struct Schema {
    pub(super) properties: BTreeMap<String, String>,
    pub(super) structures: Structures,
}

/// For two schemas of one namespace, the last one applies, as in veraPDF.
pub(super) type Schemas = BTreeMap<String, Schema>;

struct Description<'v> {
    texts: [&'v str; 4],
    list: &'v [Item],
    second_list: &'v [Item],
}

/// Each field of `texts` must have simple text. The arrays `list` and
/// `second_list` are optional.
fn description<'v>(
    value: &'v Value,
    namespace: &str,
    texts: &str,
    list: &str,
    second_list: &str,
) -> Option<Description<'v>> {
    let Value::Structure(fields) = value else {
        return None;
    };
    let is_known = |(name, _): &(QName, Value)| {
        *name.namespace == *namespace
            && (is_one_of(name.local.as_bytes(), texts)
                || [list, second_list].contains(&&*name.local))
    };
    if !fields.iter().all(is_known) {
        return None;
    }
    let field = |local: &str| fields.iter().find(|(name, _)| name.local == local);
    let mut found = [""; 4];
    for (text, local) in found.iter_mut().zip(texts.split(' ')) {
        let Some((_, Value::Text(value))) = field(local) else {
            return None;
        };
        *text = value;
    }
    let items = |local: &str| match field(local) {
        None => Some(&[][..]),
        Some((_, Value::Array(b'S' | b'A', items))) => Some(&items[..]),
        Some(_) => None,
    };
    Some(Description {
        texts: found,
        list: items(list)?,
        second_list: items(second_list)?,
    })
}

/// Reads the value of `pdfaExtension:schemas`. Returns `None` when a
/// description does not have the fields of ISO 19005-2, Tables 5 to 9.
pub(super) fn read(value: &Value) -> Option<Schemas> {
    let Value::Array(b'B', items) = value else {
        return None;
    };
    let mut schemas = Schemas::new();
    for item in items {
        let (namespace, schema) = schema(&item.value)?;
        schemas.insert(namespace, schema);
    }
    Some(schemas)
}

fn schema(value: &Value) -> Option<(String, Schema)> {
    let texts = "namespaceURI schema prefix";
    let found = description(value, SCHEMA, texts, "property", "valueType")?;
    let [namespace, ..] = found.texts;
    let mut structures = Structures::new();
    let mut lists = Vec::new();
    for item in found.second_list {
        let texts = "type namespaceURI prefix description";
        let found = description(&item.value, TYPE, texts, "field", "")?;
        let [name, namespace, ..] = found.texts;
        let structure = structures.entry(name.to_owned());
        structure.or_insert_with(|| Structure {
            namespace: namespace.to_owned(),
            fields: BTreeMap::new(),
        });
        lists.push((name, found.list));
    }
    for (structure, list) in lists {
        for item in list {
            let texts = "name valueType description";
            let found = description(&item.value, FIELD, texts, "", "")?;
            let [name, value_type, ..] = found.texts;
            let value_type = types::parse(value_type, &structures)?;
            if let Some(structure) = structures.get_mut(structure) {
                let field = structure.fields.entry(name.to_owned());
                field.or_insert(value_type);
            }
        }
    }
    let mut properties = BTreeMap::new();
    for item in found.list {
        let texts = "name valueType category description";
        let found = description(&item.value, PROPERTY, texts, "", "")?;
        let [name, value_type, category, _] = found.texts;
        if !is_one_of(category.as_bytes(), "internal external") {
            return None;
        }
        let value_type = types::parse(value_type, &structures)?;
        let property = properties.entry(name.to_owned());
        property.or_insert(value_type);
    }
    let schema = Schema {
        properties,
        structures,
    };
    Some((namespace.to_owned(), schema))
}
