use crate::content::Item;
use crate::error::Result;
use crate::limits::CosLimits;
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Name, ObjRef, Object};
use crate::overlay::Overlay;
use crate::redact::pattern::{self, Pattern};
use crate::syntax::is_one_of;
use crate::tables;
use crate::text;

/// Returns `true` for text that an operator shows. Its bytes are the codes of
/// a font.
pub(crate) fn is_shown_text(operator: &[u8], operand: &Object) -> bool {
    is_one_of(operator, "Tj TJ ' \"") && matches!(operand, Object::String(_) | Object::Array(_))
}

pub(crate) struct Names<'p> {
    pub(crate) patterns: &'p [Pattern],
    limits: &'p CosLimits,
    renamed: CosMap<Name, Option<Name>>,
    destinations: CosSet<Name>,
    /// The glyph names and the names of the encodings. A font program or a
    /// reader gives them their meaning.
    fixed: CosSet<Name>,
    /// Names of the file that can be equal to a new name.
    taken: CosSet<Name>,
    last_numbers: CosMap<String, u64>,
    pub(crate) cleaned: u64,
}

impl<'p> Names<'p> {
    #[inline(never)]
    pub(crate) fn new(patterns: &'p [Pattern], limits: &'p CosLimits) -> Self {
        Names {
            patterns,
            limits,
            renamed: CosMap::new(),
            destinations: CosSet::new(),
            fixed: CosSet::new(),
            taken: CosSet::new(),
            last_numbers: CosMap::new(),
            cleaned: 0,
        }
    }

    pub(crate) fn read(&mut self, overlay: &Overlay<'_, '_>) -> Result<Vec<ObjRef>> {
        overlay.visit_reachable(&mut |object| self.take(object, false))
    }

    fn take(&mut self, object: &Object, is_fixed: bool) {
        match object {
            Object::Name(name) => {
                if is_fixed {
                    self.fixed.insert(name.clone());
                }
                if name.as_bytes().contains(&b'~') {
                    self.taken.insert(name.clone());
                }
            }
            Object::Array(items) => items.iter().for_each(|item| self.take(item, is_fixed)),
            Object::Dict(dict) => {
                for (key, value) in dict.iter() {
                    self.take(&Object::Name(key.clone()), false);
                    self.take(value, is_one_of(key.as_bytes(), "Differences Encoding"));
                }
            }
            _ => {}
        }
    }

    pub(crate) fn rename_destinations(&mut self, dests: &Dict) -> Result<Dict> {
        self.destinations = dests.iter().map(|(name, _)| name.clone()).collect();
        dests
            .iter()
            .map(|(name, dest)| {
                let new = self.destination(name)?.unwrap_or_else(|| name.clone());
                Ok((new, dest.clone()))
            })
            .collect()
    }

    fn holds_text(&self, name: &Name) -> bool {
        let mut patterns = self.patterns.iter();
        patterns.any(|pattern| pattern::in_name(pattern, name))
    }

    pub(crate) fn remains(&self, name: &Name) -> bool {
        self.holds_text(name) && !self.is_syntax(name)
    }

    pub(crate) fn changeable_text(&self, name: &Name) -> Option<String> {
        (!self.is_syntax(name)).then(|| pattern::name_text(name))
    }

    fn is_syntax(&self, name: &Name) -> bool {
        let bytes = name.as_bytes();
        bytes.len() < 3
            || self.fixed.contains(name)
            || is_one_of(bytes, tables::get(tables::NAMES_SYNTAX))
    }

    fn escaped(&mut self, name: &Name) -> Result<Option<Name>> {
        let new = self.rename(name)?;
        Ok(new.filter(|_| !self.is_syntax(name)))
    }

    fn destination(&mut self, name: &Name) -> Result<Option<Name>> {
        match self.destinations.contains(name) {
            true => self.rename(name),
            false => self.escaped(name),
        }
    }

    fn rename(&mut self, name: &Name) -> Result<Option<Name>> {
        if let Some(new) = self.renamed.get(name) {
            return Ok(new.clone());
        }
        let holds = self.holds_text(name);
        let clean = holds.then(|| pattern::scrub(self.patterns, &pattern::name_text(name)));
        let new = match clean.flatten() {
            Some(clean) => Some(self.fresh(clean)?),
            None => None,
        };
        self.renamed.insert(name.clone(), new.clone());
        Ok(new)
    }

    fn fresh(&mut self, clean: String) -> Result<Name> {
        let number = self.last_numbers.get_or_default(clean.clone());
        loop {
            self.limits.check()?;
            *number += 1;
            let new = Name::from(format!("{clean}~{number}").as_str());
            if self.taken.insert(new.clone()) {
                return Ok(new);
            }
        }
    }

    pub(crate) fn clean_items(&mut self, items: &mut [Item]) -> Result<bool> {
        let mut changed = false;
        for item in items {
            match item {
                Item::Op { operands, operator } => {
                    for operand in operands {
                        if !is_shown_text(operator, operand)
                            && let Some(new) = self.clean(operand)?
                        {
                            *operand = new;
                            changed = true;
                        }
                    }
                }
                Item::Image { dict, .. } => {
                    if let Some(new) = self.clean_dict(dict)? {
                        *dict = new;
                        changed = true;
                    }
                }
            }
        }
        Ok(changed)
    }

    pub(crate) fn clean(&mut self, object: &Object) -> Result<Option<Object>> {
        let clean = match object {
            Object::Name(name) => self.escaped(name)?.map(Object::Name),
            Object::String(string) => {
                let decoded = text::decode(&string.bytes);
                let clean = pattern::scrub(self.patterns, &decoded)
                    .or_else(|| pattern::scrub_xml(self.patterns, &decoded));
                let clean = clean.map(|clean| text::text_string(&clean));
                let bytes = &clean.as_ref().unwrap_or(string).bytes;
                let mut patterns = self.patterns.iter();
                // Other encodings of the text have no safe cut, so the full string goes.
                if patterns.any(|pattern| pattern::in_bytes(pattern, bytes)) {
                    Some(Object::String(text::text_string("")))
                } else {
                    clean.map(Object::String)
                }
            }
            Object::Array(items) => {
                let mut new = None;
                for (index, item) in items.iter().enumerate() {
                    if let Some(item) = self.clean(item)? {
                        new.get_or_insert_with(|| items.clone())[index] = item;
                    }
                }
                return Ok(new.map(Object::Array));
            }
            Object::Dict(dict) => return Ok(self.clean_dict(dict)?.map(Object::Dict)),
            _ => None,
        };
        self.cleaned += u64::from(clean.is_some());
        Ok(clean)
    }

    pub(crate) fn clean_dict(&mut self, dict: &Dict) -> Result<Option<Dict>> {
        let mut changed = false;
        let mut new = Vec::with_capacity(dict.len());
        for (key, value) in dict.iter() {
            let new_key = self.escaped(key)?;
            let new_value = match value {
                Object::Name(dest) if is_one_of(key.as_bytes(), "Dest D") => {
                    self.destination(dest)?.map(Object::Name)
                }
                _ => self.clean(value)?,
            };
            changed |= new_key.is_some() || new_value.is_some();
            if matches!(new_value, Some(Object::String(_)))
                && is_one_of(key.as_bytes(), "CreationDate ModDate M Lang")
            {
                continue;
            }
            new.push((
                new_key.unwrap_or_else(|| key.clone()),
                new_value.unwrap_or_else(|| value.clone()),
            ));
        }
        Ok(changed.then(|| new.into_iter().collect()))
    }
}

#[cfg(test)]
mod tests {
    use weavon_core::CancelToken;

    use super::*;
    use crate::error::CosError;

    #[test]
    fn the_search_for_a_new_name_stops_with_the_read() {
        let patterns = [Pattern::new("secret", true).unwrap()];
        let token = CancelToken::new();
        let limits = CosLimits {
            cancel: Some(token.clone()),
            ..CosLimits::default()
        };
        let mut names = Names::new(&patterns, &limits);
        names.taken.insert(Name::from("a~1"));
        assert_eq!(
            names.rename(&Name::from("aSecret")).unwrap(),
            Some(Name::from("a~2"))
        );
        assert_eq!(
            names.rename(&Name::from("SECRETa")).unwrap(),
            Some(Name::from("a~3"))
        );
        token.cancel();
        assert!(matches!(
            names.rename(&Name::from("asecret")),
            Err(error) if matches!(*error, CosError::Cancelled)
        ));
    }
}
