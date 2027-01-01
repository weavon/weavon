//! The outline of a merged file (ISO 32000-1, 12.3.3).

use crate::error::{CosError, Fault, Result};
use crate::gather::Put as _;
use crate::limits::{CosLimits, Limit};
use crate::map::CosSet;
use crate::object::{Dict, Indirect, ObjRef, Object};
use crate::rewrite::{Copier, Source};

const LINKS: &str = "Parent Prev Next First Last Count";

pub(crate) struct Outline<'a, 's> {
    root: ObjRef,
    top: Vec<Item<'a, 's>>,
}

struct Item<'a, 's> {
    source: Source<'a, 's>,
    dict: Dict,
    open: bool,
    to: ObjRef,
    kids: Vec<Item<'a, 's>>,
}

impl<'a, 's> Outline<'a, 's> {
    pub(crate) fn plan(
        copier: &mut Copier<'a, 's>,
        sources: &[Source<'a, 's>],
        limits: &CosLimits,
    ) -> Result<Option<Self>> {
        let mut top = Vec::new();
        let mut old_roots = Vec::new();
        for &source in sources {
            let Some(old_root) = source.doc.catalog()?.get(b"Outlines").cloned() else {
                continue;
            };
            let Indirect::Object(Object::Dict(root)) = source.doc.resolve_value(&old_root)? else {
                continue;
            };
            let mut read = Read {
                copier: &mut *copier,
                source,
                limits,
                seen: CosSet::new(),
            };
            top.extend(read.level(root.get_ref(b"First"), 0)?);
            if let Object::Ref(old_root) = old_root {
                old_roots.put((source, old_root));
            }
        }
        if top.is_empty() {
            return Ok(None);
        }
        let root = copier.reserve()?;
        for (source, old_root) in old_roots {
            copier.redirect(source, old_root, Object::Ref(root));
        }
        Ok(Some(Outline { root, top }))
    }

    #[inline(never)]
    pub(crate) fn write(self, copier: &mut Copier<'a, 's>) -> Result<ObjRef> {
        let visible = write_level(copier, &self.top, self.root)?;
        let mut root = Dict::new();
        root.insert_name("Type", "Outlines");
        if let (Some(first), Some(last)) = (self.top.first(), self.top.last()) {
            root.set("First", Object::Ref(first.to));
            root.set("Last", Object::Ref(last.to));
        }
        root.set("Count", Object::Int(visible));
        copier.put(self.root, &Object::Dict(root))?;
        Ok(self.root)
    }
}

struct Read<'c, 'a, 's> {
    copier: &'c mut Copier<'a, 's>,
    source: Source<'a, 's>,
    limits: &'c CosLimits,
    seen: CosSet<ObjRef>,
}

impl<'a, 's> Read<'_, 'a, 's> {
    fn level(&mut self, first: Option<ObjRef>, depth: usize) -> Result<Vec<Item<'a, 's>>> {
        if depth >= self.limits.max_depth {
            return Err(Fault::limit(Limit::Depth));
        }
        let mut level = Vec::new();
        let mut next = first;
        while let Some(from) = next {
            self.limits.check()?;
            if !self.seen.insert(from) {
                return Err(CosError::Cycle(from).into());
            }
            let Indirect::Object(Object::Dict(mut dict)) = self.source.doc.load_object(from)?
            else {
                return Err(Fault::malformed(
                    0,
                    cold!("an outline item is not a dictionary"),
                ));
            };
            next = dict.get_ref(b"Next");
            let first_kid = dict.get_ref(b"First");
            let open = dict.get_int(b"Count").is_some_and(|count| count > 0);
            for key in LINKS.split(' ') {
                dict.remove(key.as_bytes());
            }
            let to = self.copier.reserve()?;
            self.copier.redirect(self.source, from, Object::Ref(to));
            let kids = self.level(first_kid, depth + 1)?;
            level.put(Item {
                source: self.source,
                dict,
                open,
                to,
                kids,
            });
        }
        Ok(level)
    }
}

/// Returns the number of visible items of `level`. That number is each item
/// and the visible items under each open item, as the `/Count` of an
/// outline item counts them (ISO 32000-1, Table 152 and Table 153).
fn write_level<'a, 's>(
    copier: &mut Copier<'a, 's>,
    level: &[Item<'a, 's>],
    parent: ObjRef,
) -> Result<i64> {
    let mut visible: i64 = 0;
    for (at, item) in level.iter().enumerate() {
        let below = write_level(copier, &item.kids, item.to)?;
        let mut dict = copier.remap_dict(item.source, &item.dict)?;
        dict.set("Parent", Object::Ref(parent));
        if let Some(prev) = at.checked_sub(1).and_then(|prev| level.get(prev)) {
            dict.set("Prev", Object::Ref(prev.to));
        }
        if let Some(next) = level.get(at + 1) {
            dict.set("Next", Object::Ref(next.to));
        }
        if let (Some(first), Some(last)) = (item.kids.first(), item.kids.last()) {
            dict.set("First", Object::Ref(first.to));
            dict.set("Last", Object::Ref(last.to));
            let count = if item.open { below } else { -below };
            dict.set("Count", Object::Int(count));
        }
        copier.put(item.to, &Object::Dict(dict))?;
        let shown = if item.open { below } else { 0 };
        visible = visible.saturating_add(shown).saturating_add(1);
    }
    Ok(visible)
}
