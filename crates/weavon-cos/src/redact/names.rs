use std::collections::{BTreeMap, BTreeSet};

use crate::content::Item;
use crate::error::Result;
use crate::object::{Dict, Name, Object};
use crate::overlay::{Node, Overlay};
use crate::redact::pattern::{self, Pattern};
use crate::serialize::is_plain_name_byte;
use crate::sort::insert_all;
use crate::text;

pub(crate) struct Names<'p> {
    patterns: &'p [Pattern],
    renamed: BTreeMap<Name, Name>,
    destinations: BTreeSet<Name>,
    /// Names of the file that can be equal to a new name.
    taken: BTreeSet<Name>,
    /// The strings and the names of [`Names::clean`] that lost text.
    pub(crate) cleaned: u64,
}

impl<'p> Names<'p> {
    pub(crate) fn new(patterns: &'p [Pattern]) -> Self {
        Names {
            patterns,
            renamed: BTreeMap::new(),
            destinations: BTreeSet::new(),
            taken: BTreeSet::new(),
            cleaned: 0,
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

    /// Cleans the operands. The string of a text operator is not changed,
    /// because its bytes are the codes of a font.
    pub(crate) fn clean_items(&mut self, items: &mut [Item]) -> bool {
        let mut changed = false;
        for item in items {
            match item {
                Item::Op { operands, operator } => {
                    let shows = matches!(operator.as_slice(), b"Tj" | b"TJ" | b"'" | b"\"");
                    for operand in operands {
                        let is_text =
                            shows && matches!(operand, Object::String(_) | Object::Array(_));
                        if !is_text && let Some(new) = self.clean(operand) {
                            *operand = new;
                            changed = true;
                        }
                    }
                }
                Item::Image { dict, .. } => {
                    if let Some(new) = self.clean_dict(dict) {
                        *dict = new;
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Removes the text from each string and each name of `object`. Returns
    /// `None` when nothing changes.
    pub(crate) fn clean(&mut self, object: &Object) -> Option<Object> {
        let clean = match object {
            Object::Name(name) => Object::Name(self.escaped(name)?),
            Object::String(string) => {
                let clean = pattern::scrub(self.patterns, &text::decode(&string.bytes))?;
                Object::String(text::text_string(&clean))
            }
            Object::Array(items) => {
                let new: Vec<Option<Object>> = items.iter().map(|item| self.clean(item)).collect();
                return new.iter().any(Option::is_some).then(|| {
                    let pairs = new.into_iter().zip(items);
                    Object::Array(pairs.map(|(new, old)| new.unwrap_or(old.clone())).collect())
                });
            }
            Object::Dict(dict) => return self.clean_dict(dict).map(Object::Dict),
            _ => return None,
        };
        self.cleaned += 1;
        Some(clean)
    }

    /// Cleans the values of `dict` as [`Names::clean`] does. A date or a
    /// language that holds the text goes with its key.
    pub(crate) fn clean_dict(&mut self, dict: &Dict) -> Option<Dict> {
        let mut changed = false;
        let mut new = Dict::new();
        for (key, value) in dict.iter() {
            let new_key = self.escaped(key);
            let new_value = match value {
                Object::Name(dest) if matches!(key.as_bytes(), b"Dest" | b"D") => {
                    self.destination(dest).map(Object::Name)
                }
                _ => self.clean(value),
            };
            changed |= new_key.is_some() || new_value.is_some();
            let is_typed = matches!(
                key.as_bytes(),
                b"CreationDate" | b"ModDate" | b"M" | b"Lang"
            );
            if is_typed && matches!(new_value, Some(Object::String(_))) {
                continue;
            }
            new.insert(
                new_key.unwrap_or_else(|| key.clone()),
                new_value.unwrap_or_else(|| value.clone()),
            );
        }
        changed.then_some(new)
    }
}
