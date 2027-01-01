use std::collections::HashSet;

use weavon_cos::{CosDoc, Dict, Name, ObjRef, Object};

use super::Diff;
use super::slots::Slots;
use crate::budget::Step;
use crate::form::catalog;
use crate::report::FindingKind;

const ANNOTATION_ELEMENTS: &[u8] = b"Annot Form Link";
/// The entries of an element that give no text to a screen reader.
const SILENT_ENTRIES: &[u8] = b"Type S P K Pg ID A C R T Lang";

#[derive(Default)]
struct ParentTree {
    slots: Slots,
    elements: Vec<Vec<Object>>,
}

impl ParentTree {
    fn get(&self, number: i64) -> Option<&[Object]> {
        let slot = self.slots.get([number, 0])?;
        Some(&self.elements[slot])
    }

    fn iter(&self) -> impl Iterator<Item = (i64, &[Object])> {
        let numbers = self.slots.places();
        numbers.map(|([number, _], slot)| (number, &self.elements[slot][..]))
    }
}

impl Diff<'_> {
    pub(super) fn structure_tree(&mut self) -> Step<()> {
        let root = |catalog: Dict| catalog.get(b"StructTreeRoot").cloned();
        let before = root(catalog(self.before, &mut self.budget)?);
        let after = root(catalog(self.after, &mut self.budget)?);
        let object = after.as_ref().and_then(Object::as_reference);
        let mut open = vec![(before, after, true)];
        let mut seen: HashSet<ObjRef> = HashSet::new();
        while let Some((before, after, is_root)) = open.pop() {
            if let Some(r) = before.as_ref().and_then(Object::as_reference)
                && !seen.insert(r)
            {
                continue;
            }
            let dicts = (
                self.budget.dict(self.before, before.as_ref())?,
                self.budget.dict(self.after, after.as_ref())?,
            );
            let (old, new) = match dicts {
                (Some(old), Some(new)) => (old, new),
                (None, None) if self.same(before.as_ref(), after.as_ref())? => continue,
                _ => {
                    self.finding(FindingKind::StructureTree, object, None);
                    return Ok(());
                }
            };
            let ignored: &[&[u8]] = match is_root {
                true => &[b"K", b"ParentTree", b"ParentTreeNextKey"],
                false => &[b"K", b"P"],
            };
            let same_entries = self.changed_keys(&old, &new, ignored)?.is_empty();
            let parents = match is_root {
                true => self.kept_parents(&old, &new)?,
                false => Some(Vec::new()),
            };
            let kids = self.kept_kids(&old, &new)?;
            let (Some(kids), Some(parents), true) = (kids, parents, same_entries) else {
                self.finding(FindingKind::StructureTree, object, None);
                return Ok(());
            };
            open.extend(
                kids.into_iter()
                    .chain(parents)
                    .map(|(old, new)| (Some(old), Some(new), false)),
            );
        }
        Ok(())
    }

    fn kept_kids(&mut self, old: &Dict, new: &Dict) -> Step<Option<Vec<(Object, Object)>>> {
        let list = |object: Option<&Object>, items: Vec<Object>| match object {
            Some(kid) if items.is_empty() => vec![kid.clone()],
            _ => items,
        };
        let (old_kids, new_kids) = (old.get(b"K"), new.get(b"K"));
        let old_kids = list(old_kids, self.budget.array(self.before, old_kids)?);
        let mut new_kids = list(new_kids, self.budget.array(self.after, new_kids)?).into_iter();
        let mut pairs = Vec::new();
        for old_kid in old_kids {
            loop {
                let Some(new_kid) = new_kids.next() else {
                    return Ok(None);
                };
                let is_same = match (&old_kid, &new_kid) {
                    (Object::Ref(old), Object::Ref(new)) => old == new,
                    (old, new) => self.same(Some(old), Some(new))?,
                };
                if is_same {
                    pairs.push((old_kid, new_kid));
                    break;
                }
                if !self.is_for_annotation(&new_kid)? {
                    return Ok(None);
                }
            }
        }
        for new_kid in new_kids {
            if !self.is_for_annotation(&new_kid)? {
                return Ok(None);
            }
        }
        Ok(Some(pairs))
    }

    fn is_for_annotation(&mut self, kid: &Object) -> Step<bool> {
        let Some(element) = self.budget.dict(self.after, Some(kid))? else {
            return Ok(false);
        };
        let has_type = |name: &[u8]| element.has_name(b"S", name);
        let is_silent = |(key, _): (&Name, &Object)| {
            SILENT_ENTRIES
                .split(|&b| b == b' ')
                .any(|known| known == key.as_bytes())
        };
        if !ANNOTATION_ELEMENTS.split(|&b| b == b' ').any(has_type)
            || !element.iter().all(is_silent)
        {
            return Ok(false);
        }
        for item in self.items(self.after, element.get(b"K"))? {
            let item = self.budget.dict(self.after, Some(&item))?;
            let item = item.filter(|item| item.has_name(b"Type", b"OBJR"));
            let object = item.as_ref().and_then(|item| item.get(b"Obj"));
            let annotation = self.budget.dict(self.after, object)?;
            if annotation.is_none_or(|annotation| annotation.get(b"Rect").is_none()) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn items(&mut self, doc: &CosDoc<'_>, value: Option<&Object>) -> Step<Vec<Object>> {
        let Some(value) = value else {
            return Ok(Vec::new());
        };
        let resolved = self.budget.resolve(doc, value)?;
        Ok(match resolved.as_object() {
            Some(Object::Array(items)) => items.clone(),
            Some(Object::Null) => Vec::new(),
            _ => vec![value.clone()],
        })
    }

    fn kept_parents(&mut self, old: &Dict, new: &Dict) -> Step<Option<Vec<(Object, Object)>>> {
        let (old, new) = (old.get(b"ParentTree"), new.get(b"ParentTree"));
        let trees = (
            self.parents(self.before, old)?,
            self.parents(self.after, new)?,
        );
        let (Some(old_parents), Some(new_parents)) = trees else {
            return Ok(self.same(old, new)?.then(Vec::new));
        };
        for (number, elements) in new_parents.iter() {
            if old_parents.get(number).is_none() {
                for element in elements {
                    if !self.is_for_annotation(element)? {
                        return Ok(None);
                    }
                }
            }
        }
        let mut kept = Vec::new();
        for (number, elements) in old_parents.iter() {
            if new_parents.get(number) != Some(elements) {
                return Ok(None);
            }
            for element in elements {
                kept.push((element.clone(), element.clone()));
            }
        }
        Ok(Some(kept))
    }

    /// Reads a tree of numbers (ISO 32000-2, 7.9.7). `None` when readers can
    /// find different values in it.
    fn parents(&mut self, doc: &CosDoc<'_>, tree: Option<&Object>) -> Step<Option<ParentTree>> {
        let mut parents = ParentTree::default();
        let mut seen: HashSet<ObjRef> = HashSet::new();
        let mut open: Vec<Object> = tree.cloned().into_iter().collect();
        while let Some(node) = open.pop() {
            if node.as_reference().is_some_and(|r| !seen.insert(r)) {
                return Ok(None);
            }
            let Some(node) = self.budget.dict(doc, Some(&node))? else {
                return Ok(None);
            };
            open.extend(self.budget.array(doc, node.get(b"Kids"))?);
            for entry in self.budget.array(doc, node.get(b"Nums"))?.chunks(2) {
                let [Object::Int(number), value] = entry else {
                    return Ok(None);
                };
                let elements = self.items(doc, Some(value))?;
                if parents.slots.of(None, [*number, 0]) < parents.elements.len() {
                    return Ok(None);
                }
                parents.elements.push(elements);
            }
        }
        Ok(Some(parents))
    }
}
