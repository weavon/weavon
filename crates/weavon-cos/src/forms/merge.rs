//! The interactive form of a new file (ISO 32000-1, 12.7.2).

use crate::doc::resolve_readable;
use crate::error::Result;
use crate::gather::Put as _;
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, ObjRef, Object};
use crate::rewrite::{Copier, Source};
use crate::text::{self, text_string};

/// The entries that a variable text field takes from the `/AcroForm` when
/// the field and its ancestors do not set them (ISO 32000-1, Table 218 and
/// Table 222). The new file has one `/AcroForm`. So a top-level field of a
/// later source that does not set an entry gets the value of its own
/// source, when the new `/AcroForm` does not have that value.
const FORM_DEFAULTS: [&str; 2] = ["DA", "Q"];

pub(crate) fn acro_form<'a, 's>(
    copier: &mut Copier<'a, 's>,
    sources: &[Source<'a, 's>],
) -> Result<Option<Object>> {
    let mut form = Dict::new();
    let mut fields = Vec::new();
    let mut order = Vec::new();
    let mut resources = Dict::new();
    let mut need_appearances = false;
    let mut sig_flags = 0;
    let mut taken = CosSet::new();
    for &source in sources {
        let catalog = source.doc.catalog()?;
        let Some(Object::Dict(source_form)) =
            resolve_readable(source.doc, catalog.get(b"AcroForm"))?
        else {
            continue;
        };
        let kept = copied_refs(copier, source, &source_form, b"Fields")?;
        if kept.is_empty() {
            continue;
        }
        let mut defaults = Vec::new();
        for key in FORM_DEFAULTS {
            let own = resolve_readable(source.doc, source_form.get(key.as_bytes()))?;
            match (form.get(key.as_bytes()), own) {
                (None, Some(own)) if fields.is_empty() => {
                    form.insert(key, own);
                }
                (first, Some(own)) if first != Some(&own) => defaults.put((key, own)),
                _ => {}
            }
        }
        rewrite_fields(copier, source, &kept, &defaults, &mut taken)?;
        fields.put_all(kept.iter().map(|&(_, to)| Object::Ref(to)));
        order.put_all(
            copied_refs(copier, source, &source_form, b"CO")?
                .into_iter()
                .map(|(_, to)| Object::Ref(to)),
        );
        need_appearances |= resolve_readable(source.doc, source_form.get(b"NeedAppearances"))?
            == Some(Object::Bool(true));
        if let Some(Object::Int(flags)) =
            resolve_readable(source.doc, source_form.get(b"SigFlags"))?
        {
            sig_flags |= flags;
        }
        add_resources(copier, source, &source_form, &mut resources)?;
    }
    if fields.is_empty() {
        return Ok(None);
    }
    form.set("Fields", Object::Array(fields));
    if !order.is_empty() {
        form.set("CO", Object::Array(order));
    }
    if !resources.is_empty() {
        form.set("DR", Object::Dict(resources));
    }
    if need_appearances {
        form.set("NeedAppearances", Object::Bool(true));
    }
    if sig_flags != 0 {
        form.set("SigFlags", Object::Int(sig_flags));
    }
    Ok(Some(Object::Dict(form)))
}

fn copied_refs<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    form: &Dict,
    key: &[u8],
) -> Result<Vec<(ObjRef, ObjRef)>> {
    let Some(Object::Array(items)) = resolve_readable(source.doc, form.get(key))? else {
        return Ok(Vec::new());
    };
    let mut copied = Vec::new();
    for from in items.iter().filter_map(Object::as_reference) {
        if let Some(to) = copier.copied(source, from)? {
            copied.push((from, to));
        }
    }
    Ok(copied)
}

/// Writes the top-level fields of one source with the form `defaults` that
/// they do not set. A field whose name an earlier source has takes the
/// first free name `name_2`, `name_3` and so on, so that the fields of
/// each source keep their own values. The fields of one source with one
/// name take one new name.
fn rewrite_fields<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    kept: &[(ObjRef, ObjRef)],
    defaults: &[(&str, Object)],
    taken: &mut CosSet<String>,
) -> Result<()> {
    let mut fields = Vec::with_capacity(kept.len());
    for &(from, to) in kept {
        if let Some(Object::Dict(field)) = resolve_readable(source.doc, Some(&Object::Ref(from)))? {
            let name = match field.get(b"T") {
                Some(Object::String(name)) => Some(text::decode(&name.bytes)),
                _ => None,
            };
            fields.put((to, field, name));
        }
    }
    let own: CosSet<String> = fields
        .iter()
        .filter_map(|(_, _, name)| name.clone())
        .collect();
    let mut renamed: CosMap<String, String> = CosMap::new();
    for (to, mut field, name) in fields {
        let mut changed = false;
        for (key, value) in defaults {
            if field.get(key.as_bytes()).is_none() {
                field.insert(*key, value.clone());
                changed = true;
            }
        }
        if let Some(name) = name.filter(|name| taken.contains(name)) {
            let new = match renamed.get(&name) {
                Some(existing) => existing.clone(),
                None => {
                    let fresh = (2..=taken.len() + own.len() + 2)
                        .map(|n| format!("{name}_{n}"))
                        .find(|new| !taken.contains(new) && !own.contains(new))
                        .unwrap_or_default();
                    renamed.insert(name, fresh.clone());
                    fresh
                }
            };
            field.set("T", Object::String(text_string(&new)));
            changed = true;
        }
        if changed {
            let field = copier.remap_dict(source, &field)?;
            copier.put(to, &Object::Dict(field))?;
        }
    }
    taken.extend(
        own.iter()
            .filter(|name| !renamed.contains_key(*name))
            .cloned(),
    );
    taken.extend(renamed.into_vec().into_iter().map(|(_, v)| v));
    Ok(())
}

fn add_resources<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    form: &Dict,
    resources: &mut Dict,
) -> Result<()> {
    let Some(Object::Dict(own)) = resolve_readable(source.doc, form.get(b"DR"))? else {
        return Ok(());
    };
    for (kind, value) in own.iter() {
        let Some(Object::Dict(named)) = resolve_readable(source.doc, Some(value))? else {
            continue;
        };
        let mut merged = match resources.get(kind.as_bytes()) {
            Some(Object::Dict(merged)) => merged.clone(),
            _ => Dict::new(),
        };
        for (name, resource) in named.iter() {
            if merged.get(name.as_bytes()).is_none() {
                merged.insert(name.clone(), copier.remap(source, resource)?);
            }
        }
        resources.insert(kind.clone(), Object::Dict(merged));
    }
    Ok(())
}
