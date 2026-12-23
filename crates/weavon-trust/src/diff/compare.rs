use std::collections::HashSet;

use weavon_cos::{CosDoc, Dict, Indirect, ObjRef, Object, StreamRef};

use super::Diff;
use crate::error::Result;

impl Diff<'_> {
    pub(super) fn same(&mut self, before: Option<&Object>, after: Option<&Object>) -> Result<bool> {
        let mut seen: HashSet<(ObjRef, ObjRef)> = HashSet::new();
        let value = |object: Option<&Object>| object.cloned().unwrap_or(Object::Null);
        let mut open = vec![(value(before), value(after))];
        while let Some((before, after)) = open.pop() {
            self.budget.take(1)?;
            if let (Object::Ref(before), Object::Ref(after)) = (&before, &after) {
                let pair = (*before, *after);
                let is_owned = self.compared_apart.contains(before);
                if is_owned && before != after {
                    return Ok(false);
                }
                if is_owned || self.equal.contains(&pair) || !seen.insert(pair) {
                    continue;
                }
            }
            let same_entry = match (&before, &after) {
                (Object::Ref(before), Object::Ref(after)) => {
                    before == after
                        && self.before.xref_entry(before.num) == self.after.xref_entry(after.num)
                }
                _ => false,
            };
            let before = self.read(self.before, before)?;
            let after = self.read(self.after, after)?;
            let is_same = match (before, after) {
                (Some(Indirect::Object(before)), Some(Indirect::Object(after))) => {
                    same_value(before, after, &mut open)
                }
                (Some(Indirect::Stream(before)), Some(Indirect::Stream(after))) => {
                    self.data(&before) == self.data(&after)
                        && same_dict(&before.dict, &after.dict, b"Length", &mut open)
                }
                (None, None) => same_entry,
                _ => false,
            };
            if !is_same {
                return Ok(false);
            }
        }
        self.equal.extend(seen);
        Ok(true)
    }

    fn read(&mut self, doc: &CosDoc<'_>, object: Object) -> Result<Option<Indirect>> {
        if !matches!(object, Object::Ref(_)) {
            return Ok(Some(Indirect::Object(object)));
        }
        match self.budget.resolve(doc, &object) {
            Err(error) if error.is_damage() => Ok(None),
            found => found.map(Some),
        }
    }

    fn data(&self, stream: &StreamRef) -> Option<&[u8]> {
        let start = usize::try_from(stream.data_offset).ok()?;
        let len = usize::try_from(stream.data_len).ok()?;
        self.file.get(start..start.checked_add(len)?)
    }

    pub(super) fn changed_keys(
        &mut self,
        before: &Dict,
        after: &Dict,
        ignored: &[&[u8]],
    ) -> Result<Vec<Vec<u8>>> {
        let mut changed = Vec::new();
        for key in keys(before, after) {
            if !ignored.contains(&key) && !self.same(before.get(key), after.get(key))? {
                changed.push(key.to_vec());
            }
        }
        Ok(changed)
    }
}

fn keys<'d>(before: &'d Dict, after: &'d Dict) -> impl Iterator<Item = &'d [u8]> {
    let new = after
        .iter()
        .filter(|(key, _)| before.get(key.as_bytes()).is_none());
    before.iter().chain(new).map(|(key, _)| key.as_bytes())
}

fn same_value(before: Object, after: Object, open: &mut Vec<(Object, Object)>) -> bool {
    if let (Some(before), Some(after)) = (before.as_number(), after.as_number()) {
        return before == after;
    }
    match (before, after) {
        (Object::Array(before), Object::Array(after)) => {
            let same_len = before.len() == after.len();
            open.extend(before.into_iter().zip(after));
            same_len
        }
        (Object::Dict(before), Object::Dict(after)) => same_dict(&before, &after, b"", open),
        (Object::String(before), Object::String(after)) => before.bytes == after.bytes,
        (before, after) => before == after,
    }
}

fn same_dict(
    before: &Dict,
    after: &Dict,
    ignored: &[u8],
    open: &mut Vec<(Object, Object)>,
) -> bool {
    for key in keys(before, after).filter(|&key| key != ignored) {
        let value = |dict: &Dict| dict.get(key).cloned().unwrap_or(Object::Null);
        open.push((value(before), value(after)));
    }
    true
}
