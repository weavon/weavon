use std::collections::{BTreeMap, BTreeSet};

use crate::error::{CosError, Result};
use crate::limits::Limit;
use crate::object::{Dict, ObjRef, Object};
use crate::overlay::Overlay;
use crate::redact::pattern::{self, Pattern};
use crate::sort::insert_all;
use crate::text::{self, text_string};

/// A marked-content sequence: the page or the stream that holds it, and its
/// marked-content ID (ISO 32000-1, 14.7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Span {
    pub(crate) owner: ObjRef,
    pub(crate) mcid: i64,
}

pub(crate) struct Removed<'r> {
    pub(crate) annotations: &'r BTreeSet<ObjRef>,
    pub(crate) lost_spans: &'r BTreeSet<Span>,
    pub(crate) copies: &'r BTreeMap<ObjRef, ObjRef>,
    pub(crate) patterns: &'r [Pattern],
}

/// The entries of a structure element or of a property list that hold text
/// about its content (ISO 32000-1, 14.9.3 to 14.9.5).
pub(crate) const TEXT_KEYS: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];

/// The alternate description of a figure or a formula whose description
/// left the file.
const NEUTRAL_ALT: &str = "Redacted";

struct Pruned<T> {
    kept: Option<T>,
    lost_content: bool,
}

impl<T> Pruned<T> {
    fn same(kept: T) -> Self {
        Pruned {
            kept: Some(kept),
            lost_content: false,
        }
    }
}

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
        roles: overlay.dict(dict.get(b"RoleMap"))?.unwrap_or_default(),
        seen: insert_all([tree]),
        texts: 0,
    };
    if let Some(kids) = dict.get(b"K").cloned() {
        let pruned = pass.kids(overlay, &kids, None, 1)?;
        if pruned.kept.as_ref() != Some(&kids) {
            match pruned.kept {
                Some(kept) => dict.insert("K", kept),
                None => dict.remove(b"K"),
            };
            overlay.set_object(tree, Object::Dict(dict));
        }
    }
    Ok(pass.texts)
}

struct Pass<'p, 'r> {
    removed: &'p Removed<'r>,
    roles: Dict,
    seen: BTreeSet<ObjRef>,
    texts: u64,
}

impl Pass<'_, '_> {
    fn kids(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        value: &Object,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Result<Pruned<Object>> {
        if let Object::Ref(r) = value
            && let Some(items) = overlay.array(Some(value))?
        {
            if !self.seen.insert(*r) {
                return Ok(Pruned::same(value.clone()));
            }
            let items = Object::Array(items);
            let pruned = self.kids(overlay, &items, page, depth + 1)?;
            if let Some(kept) = &pruned.kept
                && *kept != items
            {
                overlay.set_object(*r, kept.clone());
            }
            return Ok(Pruned {
                kept: pruned.kept.map(|_| value.clone()),
                ..pruned
            });
        }
        let Object::Array(items) = value else {
            return self.kid(overlay, value, page, depth);
        };
        let mut kept = Vec::with_capacity(items.len());
        let mut lost_content = false;
        for item in items {
            let pruned = self.kid(overlay, item, page, depth)?;
            kept.extend(pruned.kept);
            lost_content |= pruned.lost_content;
        }
        Ok(Pruned {
            kept: (!kept.is_empty()).then_some(Object::Array(kept)),
            lost_content,
        })
    }

    fn kid(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        kid: &Object,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Result<Pruned<Object>> {
        overlay.limits().check()?;
        if depth > overlay.limits().max_depth {
            return Err(CosError::Limit(Limit::Depth));
        }
        match kid {
            Object::Int(mcid) => Ok(Pruned {
                kept: Some(kid.clone()),
                lost_content: page.is_some_and(|owner| {
                    self.removed
                        .lost_spans
                        .contains(&Span { owner, mcid: *mcid })
                }),
            }),
            Object::Dict(dict) => {
                let pruned = self.dict(overlay, dict.clone(), page, depth)?;
                Ok(Pruned {
                    kept: pruned.kept.map(Object::Dict),
                    lost_content: pruned.lost_content,
                })
            }
            Object::Ref(r) => {
                if !self.seen.insert(*r) {
                    return Ok(Pruned::same(kid.clone()));
                }
                let Some(dict) = overlay.dict(Some(kid))? else {
                    return Ok(Pruned::same(kid.clone()));
                };
                let pruned = self.dict(overlay, dict.clone(), page, depth)?;
                if let Some(kept) = &pruned.kept
                    && *kept != dict
                {
                    overlay.set_object(*r, Object::Dict(kept.clone()));
                }
                Ok(Pruned {
                    kept: pruned.kept.map(|_| kid.clone()),
                    lost_content: pruned.lost_content,
                })
            }
            _ => Ok(Pruned::same(kid.clone())),
        }
    }

    fn dict(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        mut dict: Dict,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Result<Pruned<Dict>> {
        let element = dict.get(b"S").is_some();
        if !element && dict.get(b"Obj").is_some() {
            let gone = dict
                .get_ref(b"Obj")
                .is_some_and(|r| self.removed.annotations.contains(&r));
            return Ok(Pruned {
                kept: (!gone).then_some(dict),
                lost_content: gone,
            });
        }
        if !element && dict.get(b"MCID").is_some() {
            let stream = dict.get_ref(b"Stm");
            let owner = stream.or(dict.get_ref(b"Pg")).or(page);
            let lost_content = owner
                .zip(dict.get_int(b"MCID"))
                .is_some_and(|(owner, mcid)| {
                    self.removed.lost_spans.contains(&Span { owner, mcid })
                });
            if let Some(&copy) = stream.and_then(|stream| self.removed.copies.get(&stream)) {
                dict.insert("Stm", Object::Ref(copy));
            }
            return Ok(Pruned {
                kept: Some(dict),
                lost_content,
            });
        }
        let page = dict.get_ref(b"Pg").or(page);
        let mut lost_content = false;
        if let Some(kids) = dict.get(b"K").cloned() {
            let pruned = self.kids(overlay, &kids, page, depth + 1)?;
            match pruned.kept {
                Some(kept) => dict.insert("K", kept),
                None => dict.remove(b"K"),
            };
            lost_content = pruned.lost_content;
        }
        let mut lost_description = false;
        for key in TEXT_KEYS {
            let Some(value) = overlay.object(dict.get(key))? else {
                continue;
            };
            if lost_content || self.is_all_matches(&value) {
                dict.remove(key);
                self.texts += 1;
                lost_description |= key != b"E";
            }
        }
        if lost_description
            && dict.get(b"Alt").is_none()
            && dict.get(b"ActualText").is_none()
            && self.needs_description(overlay, &dict)?
        {
            dict.insert("Alt", Object::String(text_string(NEUTRAL_ALT)));
        }
        Ok(Pruned {
            kept: Some(dict),
            lost_content,
        })
    }

    /// Returns `true` when a redaction of the text leaves no word of it.
    fn is_all_matches(&self, value: &Object) -> bool {
        let Object::String(value) = value else {
            return false;
        };
        pattern::scrub(self.removed.patterns, &text::decode(&value.bytes))
            .is_some_and(|rest| rest.trim().is_empty())
    }

    /// PDF/UA-1 needs a description for a figure (ISO 14289-1, 7.3) and for
    /// a formula (7.7).
    fn needs_description(&self, overlay: &Overlay<'_, '_>, element: &Dict) -> Result<bool> {
        let mut role = overlay.object(element.get(b"S"))?;
        for _ in 0..=self.roles.len() {
            let Some(Object::Name(name)) = &role else {
                return Ok(false);
            };
            if matches!(name.as_bytes(), b"Figure" | b"Formula") {
                return Ok(true);
            }
            role = overlay.object(self.roles.get(name.as_bytes()))?;
        }
        Ok(false)
    }
}
