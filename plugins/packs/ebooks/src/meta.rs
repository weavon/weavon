use weavon_ast::{Meta, MetaValue};

/// Sets `key` to the value of `values`, or to a list of them.
pub(crate) fn insert_values(meta: &mut Meta, key: &str, mut values: Vec<MetaValue>) {
    let value = match values.len() {
        0 => None,
        1 => values.pop(),
        _ => Some(MetaValue::MetaList(values)),
    };
    if let Some(value) = value {
        meta.insert(key, value);
    }
}
