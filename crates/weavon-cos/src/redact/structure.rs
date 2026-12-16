use std::collections::{BTreeMap, BTreeSet};

use crate::error::{CosError, Result};
use crate::limits::Limit;
use crate::object::{Dict, ObjRef, Object};
use crate::overlay::Overlay;

/// What the redaction of the pages took away.
pub(crate) struct Removed<'r> {
    /// The annotations that left their pages.
    pub(crate) annotations: &'r BTreeSet<ObjRef>,
    /// The marked-content IDs whose span lost glyphs, with the page or the
    /// stream that holds the span.
    pub(crate) spans: &'r BTreeSet<(ObjRef, i64)>,
    /// The redacted copy of each form XObject.
    pub(crate) copies: &'r BTreeMap<ObjRef, ObjRef>,
}

/// The entries of a structure element or of a property list that hold text
/// about its content (ISO 32000-1, 14.9.3 to 14.9.5).
pub(crate) const TEXT_KEYS: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];

/// Removes from the structure tree each reference to a removed annotation,
/// and the replacement text, the alternate description and the expansion
/// of each element whose content lost glyphs, and of its ancestors (ISO
/// 32000-1, 14.7). A marked-content reference to a redacted form goes to
/// its copy. Returns the count of removed texts.
pub(crate) fn redact_structure(overlay: &mut Overlay<'_, '_>, removed: &Removed) -> Result<u64> {
    let root = overlay.root()?;
    let catalog = overlay.dict(Some(&Object::Ref(root)))?.unwrap_or_default();
    let Some(Object::Ref(tree)) = catalog.get(b"StructTreeRoot").cloned() else {
        return Ok(0);
    };
    let Some(mut dict) = overlay.dict(Some(&Object::Ref(tree)))? else {
        return Ok(0);
    };
    let mut pass = Pass {
        removed,
        seen: BTreeSet::from([tree]),
        texts: 0,
    };
    if let Some(kids) = dict.get(b"K").cloned() {
        let (changed, _) = pass.kids(overlay, &kids, None, 1)?;
        if changed.as_ref() != Some(&kids) {
            match changed {
                Some(changed) => dict.insert("K", changed),
                None => dict.remove(b"K"),
            };
            overlay.set_object(tree, Object::Dict(dict));
        }
    }
    Ok(pass.texts)
}

struct Pass<'p, 'r> {
    removed: &'p Removed<'r>,
    seen: BTreeSet<ObjRef>,
    texts: u64,
}

impl Pass<'_, '_> {
    /// Returns the `/K` value with its changes, or `None` when no kid
    /// stays, and tells whether content of a kid lost glyphs.
    fn kids(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        value: &Object,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Result<(Option<Object>, bool)> {
        if let Object::Ref(r) = value
            && let Some(items) = overlay.array(Some(value))?
        {
            if !self.seen.insert(*r) {
                return Ok((Some(value.clone()), false));
            }
            let items = Object::Array(items);
            let (kids, lost) = self.kids(overlay, &items, page, depth + 1)?;
            return Ok(match kids {
                Some(kids) => {
                    if kids != items {
                        overlay.set_object(*r, kids);
                    }
                    (Some(value.clone()), lost)
                }
                None => (None, lost),
            });
        }
        let Object::Array(items) = value else {
            return self.kid(overlay, value, page, depth);
        };
        let mut kept = Vec::with_capacity(items.len());
        let mut lost = false;
        for item in items {
            let (item, item_lost) = self.kid(overlay, item, page, depth)?;
            kept.extend(item);
            lost |= item_lost;
        }
        Ok(((!kept.is_empty()).then_some(Object::Array(kept)), lost))
    }

    /// Returns one kid with its changes, or `None` when it goes, and tells
    /// whether its content lost glyphs.
    fn kid(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        kid: &Object,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Result<(Option<Object>, bool)> {
        overlay.limits().check()?;
        if depth > overlay.limits().max_depth {
            return Err(CosError::Limit(Limit::Depth));
        }
        match kid {
            Object::Int(mcid) => {
                let lost = page.is_some_and(|page| self.removed.spans.contains(&(page, *mcid)));
                Ok((Some(kid.clone()), lost))
            }
            Object::Dict(dict) => {
                let (dict, lost) = self.dict(overlay, dict.clone(), page, depth)?;
                Ok((dict.map(Object::Dict), lost))
            }
            Object::Ref(r) => {
                if !self.seen.insert(*r) {
                    return Ok((Some(kid.clone()), false));
                }
                let Some(dict) = overlay.dict(Some(kid))? else {
                    return Ok((Some(kid.clone()), false));
                };
                let (changed, lost) = self.dict(overlay, dict.clone(), page, depth)?;
                match changed {
                    Some(changed) if changed != dict => {
                        overlay.set_object(*r, Object::Dict(changed));
                    }
                    Some(_) => {}
                    None => return Ok((None, lost)),
                }
                Ok((Some(kid.clone()), lost))
            }
            _ => Ok((Some(kid.clone()), false)),
        }
    }

    fn dict(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        mut dict: Dict,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Result<(Option<Dict>, bool)> {
        let element = dict.get(b"S").is_some();
        if !element && dict.get(b"Obj").is_some() {
            let gone = dict
                .get_ref(b"Obj")
                .is_some_and(|r| self.removed.annotations.contains(&r));
            return Ok(((!gone).then_some(dict), gone));
        }
        if !element && dict.get(b"MCID").is_some() {
            let stream = dict.get_ref(b"Stm");
            let owner = stream.or(dict.get_ref(b"Pg")).or(page);
            let lost = owner
                .zip(dict.get_int(b"MCID"))
                .is_some_and(|span| self.removed.spans.contains(&span));
            if let Some(&copy) = stream.and_then(|stream| self.removed.copies.get(&stream)) {
                dict.insert("Stm", Object::Ref(copy));
            }
            return Ok((Some(dict), lost));
        }
        let page = dict.get_ref(b"Pg").or(page);
        let mut lost = false;
        if let Some(kids) = dict.get(b"K").cloned() {
            let (kids, kids_lost) = self.kids(overlay, &kids, page, depth + 1)?;
            match kids {
                Some(kids) => dict.insert("K", kids),
                None => dict.remove(b"K"),
            };
            lost = kids_lost;
        }
        if lost {
            for key in TEXT_KEYS {
                if dict.remove(key).is_some() {
                    self.texts += 1;
                }
            }
        }
        Ok((Some(dict), lost))
    }
}
