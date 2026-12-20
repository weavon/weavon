use std::collections::BTreeMap;

use crate::content::Item;
use crate::object::{Dict, Name, Object};
use crate::redact::pattern::{self, Pattern};
use crate::serialize::is_plain_name_byte;

/// The new names of one redaction. Each use of an old name gets the same
/// new name, so a resource or a destination keeps its uses.
pub(crate) struct Names<'p> {
    patterns: &'p [Pattern],
    renamed: BTreeMap<Name, Name>,
}

impl<'p> Names<'p> {
    pub(crate) fn new(patterns: &'p [Pattern]) -> Self {
        Names {
            patterns,
            renamed: BTreeMap::new(),
        }
    }

    /// Returns the new name of a name that holds a pattern and that needs an
    /// escape. A name of the PDF syntax never needs an escape, and a rename
    /// of a syntax name breaks the file.
    pub(crate) fn escaped(&mut self, name: &Name) -> Option<Name> {
        match name.as_bytes().iter().all(|&byte| is_plain_name_byte(byte)) {
            true => None,
            false => self.any(name),
        }
    }

    /// Returns the new name of a destination that holds a pattern.
    pub(crate) fn any(&mut self, name: &Name) -> Option<Name> {
        if let Some(new) = self.renamed.get(name) {
            return Some(new.clone());
        }
        let clean = pattern::scrub(self.patterns, &pattern::name_text(name))?;
        let number = self.renamed.len() + 1;
        let new = Name::from(format!("{clean}~{number}").as_str());
        self.renamed.insert(name.clone(), new.clone());
        Some(new)
    }

    /// Renames the names in the operations of a content stream. Returns
    /// `true` when an operation changed.
    pub(crate) fn rename_items(&mut self, items: &mut [Item]) -> bool {
        let mut changed = false;
        for item in items {
            match item {
                Item::Op { operands, .. } => {
                    for operand in operands {
                        if let Some(new) = self.object(operand) {
                            *operand = new;
                            changed = true;
                        }
                    }
                }
                Item::Image { dict, .. } => {
                    if let Some(new) = self.dict(dict) {
                        *dict = new;
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    fn object(&mut self, object: &Object) -> Option<Object> {
        match object {
            Object::Name(name) => self.escaped(name).map(Object::Name),
            Object::Array(items) => {
                let new: Vec<Option<Object>> = items.iter().map(|item| self.object(item)).collect();
                new.iter().any(Option::is_some).then(|| {
                    let pairs = new.into_iter().zip(items);
                    Object::Array(pairs.map(|(new, old)| new.unwrap_or(old.clone())).collect())
                })
            }
            Object::Dict(dict) => self.dict(dict).map(Object::Dict),
            _ => None,
        }
    }

    fn dict(&mut self, dict: &Dict) -> Option<Dict> {
        let mut changed = false;
        let new = dict
            .iter()
            .map(|(key, value)| {
                let (new_key, new_value) = (self.escaped(key), self.object(value));
                changed |= new_key.is_some() || new_value.is_some();
                (
                    new_key.unwrap_or_else(|| key.clone()),
                    new_value.unwrap_or_else(|| value.clone()),
                )
            })
            .collect();
        changed.then_some(new)
    }
}
