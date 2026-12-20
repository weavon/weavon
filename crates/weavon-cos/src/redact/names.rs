use std::collections::{BTreeMap, BTreeSet};

use crate::content::Item;
use crate::error::Result;
use crate::object::{Dict, Name, Object};
use crate::overlay::{Node, Overlay};
use crate::redact::pattern::{self, Pattern};
use crate::serialize::is_plain_name_byte;
use crate::sort::insert_all;

pub(crate) struct Names<'p> {
    patterns: &'p [Pattern],
    renamed: BTreeMap<Name, Name>,
    destinations: BTreeSet<Name>,
    /// Names of the file that can be equal to a new name.
    taken: BTreeSet<Name>,
}

impl<'p> Names<'p> {
    pub(crate) fn new(patterns: &'p [Pattern]) -> Self {
        Names {
            patterns,
            renamed: BTreeMap::new(),
            destinations: BTreeSet::new(),
            taken: BTreeSet::new(),
        }
    }

    pub(crate) fn read(&mut self, overlay: &Overlay<'_, '_>) -> Result<()> {
        for r in overlay.reachable()? {
            overlay.limits().check()?;
            match overlay.get(r)? {
                Node::Object(object) => self.take(&object),
                Node::Stream(stream) => self.take(&Object::Dict(stream.dict)),
            }
        }
        Ok(())
    }

    fn take(&mut self, object: &Object) {
        match object {
            Object::Name(name) if name.as_bytes().contains(&b'~') => {
                self.taken.insert(name.clone());
            }
            Object::Array(items) => items.iter().for_each(|item| self.take(item)),
            Object::Dict(dict) => {
                for (key, value) in dict.iter() {
                    self.take(&Object::Name(key.clone()));
                    self.take(value);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn rename_destinations(&mut self, dests: &Dict) -> Dict {
        let names = dests.iter().map(|(name, _)| name.clone());
        self.destinations = insert_all(names);
        dests
            .iter()
            .map(|(name, dest)| {
                let new = self.destination(name).unwrap_or_else(|| name.clone());
                (new, dest.clone())
            })
            .collect()
    }

    /// A name of the PDF syntax never needs an escape, and a rename of a
    /// syntax name breaks the file.
    pub(crate) fn escaped(&mut self, name: &Name) -> Option<Name> {
        match name.as_bytes().iter().all(|&byte| is_plain_name_byte(byte)) {
            true => None,
            false => self.rename(name),
        }
    }

    pub(crate) fn destination(&mut self, name: &Name) -> Option<Name> {
        let found = |pattern| pattern::in_name(pattern, name);
        match self.destinations.contains(name) && self.patterns.iter().any(found) {
            true => self.rename(name),
            false => self.escaped(name),
        }
    }

    fn rename(&mut self, name: &Name) -> Option<Name> {
        if let Some(new) = self.renamed.get(name) {
            return Some(new.clone());
        }
        let clean = pattern::scrub(self.patterns, &pattern::name_text(name))?;
        let new = (1u64..)
            .map(|number| Name::from(format!("{clean}~{number}").as_str()))
            .find(|new| !self.taken.contains(new))?;
        self.taken.insert(new.clone());
        self.renamed.insert(name.clone(), new.clone());
        Some(new)
    }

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
