//! The interactive form of a new file (ISO 32000-1, 12.7.2).

use crate::doc::resolved;
use crate::error::Result;
use crate::object::{Dict, ObjRef, Object};
use crate::rewrite::{Copier, Source};

/// The entries of a field that its kids inherit from the form when the
/// field does not set them (ISO 32000-1, Table 218 and Table 222).
const FORM_DEFAULTS: [&str; 2] = ["DA", "Q"];

/// Returns the `/AcroForm` of the new file, after the copy of the pages.
///
/// Its `/Fields` are the top-level fields of each source that the copy
/// has, because a kept widget reaches them through `/Parent`. Its
/// `/DA`, `/Q` and default resources come first from the first source. A
/// top-level field of another source that does not set `/DA` or `/Q` gets
/// the value of its own source, so it keeps its appearance. The result is
/// `None` when the copy has no field.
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
    for &source in sources {
        let catalog = source.doc.catalog()?;
        let Some(Object::Dict(source_form)) = resolved(source.doc, catalog.get(b"AcroForm"))?
        else {
            continue;
        };
        let kept = copied_refs(copier, source, &source_form, b"Fields")?;
        if kept.is_empty() {
            continue;
        }
        for key in FORM_DEFAULTS {
            let own = resolved(source.doc, source_form.get(key.as_bytes()))?;
            match (form.get(key.as_bytes()), own) {
                (None, Some(own)) if fields.is_empty() => {
                    form.insert(key, own);
                }
                (first, Some(own)) if first != Some(&own) => {
                    for &(from, to) in &kept {
                        set_default(copier, source, from, to, key, &own)?;
                    }
                }
                _ => {}
            }
        }
        fields.extend(kept.iter().map(|&(_, to)| Object::Ref(to)));
        order.extend(
            copied_refs(copier, source, &source_form, b"CO")?
                .into_iter()
                .map(|(_, to)| Object::Ref(to)),
        );
        need_appearances |=
            resolved(source.doc, source_form.get(b"NeedAppearances"))? == Some(Object::Bool(true));
        if let Some(Object::Int(flags)) = resolved(source.doc, source_form.get(b"SigFlags"))? {
            sig_flags |= flags;
        }
        add_resources(copier, source, &source_form, &mut resources)?;
    }
    if fields.is_empty() {
        return Ok(None);
    }
    form.insert("Fields", Object::Array(fields));
    if !order.is_empty() {
        form.insert("CO", Object::Array(order));
    }
    if !resources.is_empty() {
        form.insert("DR", Object::Dict(resources));
    }
    if need_appearances {
        form.insert("NeedAppearances", Object::Bool(true));
    }
    if sig_flags != 0 {
        form.insert("SigFlags", Object::Int(sig_flags));
    }
    Ok(Some(Object::Dict(form)))
}

/// Returns the references of the array `key` of `form` that the copy has,
/// with their new references.
fn copied_refs(
    copier: &Copier<'_, '_>,
    source: Source<'_, '_>,
    form: &Dict,
    key: &[u8],
) -> Result<Vec<(ObjRef, ObjRef)>> {
    let Some(Object::Array(items)) = resolved(source.doc, form.get(key))? else {
        return Ok(Vec::new());
    };
    Ok(items
        .iter()
        .filter_map(Object::as_reference)
        .filter_map(|from| Some((from, copier.copied(source, from)?)))
        .collect())
}

fn set_default<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    from: ObjRef,
    to: ObjRef,
    key: &str,
    value: &Object,
) -> Result<()> {
    let Some(Object::Dict(mut field)) = resolved(source.doc, Some(&Object::Ref(from)))? else {
        return Ok(());
    };
    if field.get(key.as_bytes()).is_some() {
        return Ok(());
    }
    field.insert(key, value.clone());
    let field = copier.remap_dict(source, &field)?;
    copier.put(to, &Object::Dict(field))
}

/// Adds the default resources of `form` to `resources`. A resource name
/// that an earlier source uses keeps the resource of that source.
fn add_resources<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    form: &Dict,
    resources: &mut Dict,
) -> Result<()> {
    let Some(Object::Dict(own)) = resolved(source.doc, form.get(b"DR"))? else {
        return Ok(());
    };
    for (kind, value) in own.iter() {
        let Some(Object::Dict(named)) = resolved(source.doc, Some(value))? else {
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
