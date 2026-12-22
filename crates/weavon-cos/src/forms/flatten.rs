use std::collections::{BTreeMap, BTreeSet};

use crate::content;
use crate::error::{CosError, Result};
use crate::forms::appearance::Fallback;
use crate::forms::fill::{refresh, update};
use crate::forms::tags::Tags;
use crate::forms::{FieldKind, FieldTree, TerminalField, has_signature};
use crate::geometry::{Bounds, Matrix};
use crate::object::{Dict, Name, ObjRef, Object};
use crate::overlay::{Node, Overlay};
use crate::page_edit::PageEdit;
use crate::sort::insert_all;

/// Bits of the `/F` entry of an annotation (ISO 32000-1, Table 165).
const HIDDEN: i64 = 1 << 1;
const NO_VIEW: i64 = 1 << 5;

pub(crate) fn flatten(
    overlay: &mut Overlay<'_, '_>,
    tree: &FieldTree,
    signatures: bool,
    drawn: &BTreeSet<ObjRef>,
    fallback: &mut Fallback<'_>,
) -> Result<()> {
    if !signatures && has_signature(overlay, Some(tree))? {
        return Err(CosError::Invalid(
            "a flatten breaks the signature of the document",
        ));
    }
    let regenerate = tree.form.get(b"NeedAppearances").and_then(Object::as_bool) == Some(true);
    for field in &tree.fields {
        overlay.limits().check()?;
        if matches!(field.kind, FieldKind::Text | FieldKind::Choice)
            && !drawn.contains(&field.r)
            && (regenerate || !has_appearances(overlay, field)?)
        {
            refresh(overlay, tree, field, fallback)?;
        }
    }
    let widgets: BTreeMap<ObjRef, &TerminalField> = insert_all(
        tree.fields
            .iter()
            .flat_map(|field| field.widgets.iter().map(move |&widget| (widget, field))),
    );
    let resources = tree.form.get(b"DR").cloned();
    let mut tags = Tags::read(overlay)?;
    for page in overlay.doc().pages()? {
        overlay.limits().check()?;
        let mut edit = PageEdit::new(overlay, &page)?;
        let annots = overlay.array(edit.dict.get(b"Annots"))?.unwrap_or_default();
        let count = annots.len();
        let mut kept = Vec::with_capacity(count);
        for annot in annots {
            let widget = annot.as_reference();
            let Some((widget, field)) = widget.and_then(|r| Some((r, *widgets.get(&r)?))) else {
                kept.push(annot);
                continue;
            };
            let dict = overlay.dict(Some(&annot))?.unwrap_or_default();
            let drawing = drawing(overlay, &dict, resources.as_ref())?;
            let mcid = match (&mut tags, &drawing) {
                (Some(tags), Some(_)) => {
                    Some(tags.place(overlay, &mut edit, widget, &dict, field)?)
                }
                (Some(tags), None) => {
                    tags.remove(overlay, widget, &dict)?;
                    None
                }
                (None, _) => None,
            };
            if let Some(drawing) = drawing {
                burn(overlay, &mut edit, &drawing, mcid)?;
            }
        }
        if kept.len() == count {
            continue;
        }
        if kept.is_empty() {
            edit.dict.remove(b"Annots");
        } else {
            edit.dict.insert("Annots", Object::Array(kept));
        }
        edit.finish(overlay)?;
    }
    if let Some(tags) = tags {
        tags.write(overlay)?;
    }
    let nodes: Vec<ObjRef> = tree.fields.iter().map(|field| field.r).collect();
    prune_field_tree(overlay, tree, &nodes)
}

fn has_appearances(overlay: &Overlay<'_, '_>, field: &TerminalField) -> Result<bool> {
    for &widget in &field.widgets {
        let dict = overlay
            .dict(Some(&Object::Ref(widget)))?
            .unwrap_or_default();
        let normal = overlay
            .dict(dict.get(b"AP"))?
            .and_then(|ap| ap.get(b"N").cloned());
        if overlay.stream(normal.as_ref())?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The normal appearance of a widget on its page.
struct Drawing {
    form: ObjRef,
    fit: Matrix,
    layer: Option<Object>,
}

/// Returns the normal appearance of `widget`, mapped onto the `/Rect` of the
/// widget as ISO 32000-1, 12.5.5 tells. A hidden widget draws nothing.
fn drawing(
    overlay: &mut Overlay<'_, '_>,
    widget: &Dict,
    resources: Option<&Object>,
) -> Result<Option<Drawing>> {
    if widget.get_int(b"F").unwrap_or(0) & (HIDDEN | NO_VIEW) != 0 {
        return Ok(None);
    }
    let normal = overlay
        .dict(widget.get(b"AP"))?
        .and_then(|ap| ap.get(b"N").cloned());
    let found = match overlay.stream(normal.as_ref())? {
        Some(found) => Some(found),
        None => match (overlay.dict(normal.as_ref())?, widget.get_name(b"AS")) {
            (Some(states), Some(state)) => overlay.stream(states.get(state.as_bytes()))?,
            _ => None,
        },
    };
    let Some((form, mut stream)) = found else {
        return Ok(None);
    };
    let rect = overlay
        .array(widget.get(b"Rect"))?
        .and_then(|rect| Bounds::from_objects(&rect));
    let bbox = overlay
        .array(stream.dict.get(b"BBox"))?
        .and_then(|bbox| Bounds::from_objects(&bbox));
    let (Some(rect), Some(bbox)) = (rect, bbox) else {
        return Ok(None);
    };
    let matrix = overlay
        .array(stream.dict.get(b"Matrix"))?
        .and_then(|matrix| Matrix::from_objects(&matrix))
        .unwrap_or(Matrix::IDENTITY);
    let shown = matrix.bounds(bbox);
    if shown.width() <= 0.0 || shown.height() <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0
    {
        return Ok(None);
    }
    let fit = Matrix::translate(-shown.x0, -shown.y0)
        .then(Matrix::scale(
            rect.width() / shown.width(),
            rect.height() / shown.height(),
        ))
        .then(Matrix::translate(rect.x0, rect.y0));
    if !fit.has_pdf_form() {
        return Ok(None);
    }
    if !stream.dict.has_name(b"Subtype", b"Form") || stream.dict.get(b"Resources").is_none() {
        stream
            .dict
            .insert("Type", Object::Name(Name::from("XObject")));
        stream
            .dict
            .insert("Subtype", Object::Name(Name::from("Form")));
        if stream.dict.get(b"Resources").is_none()
            && let Some(resources) = resources
        {
            stream.dict.insert("Resources", resources.clone());
        }
        overlay.set(form, Node::Stream(stream));
    }
    Ok(Some(Drawing {
        form,
        fit,
        layer: widget.get(b"OC").cloned(),
    }))
}

/// Draws `drawing` over the page content, in the marked-content sequence
/// `mcid` of a tagged page.
fn burn(
    overlay: &Overlay<'_, '_>,
    edit: &mut PageEdit,
    drawing: &Drawing,
    mcid: Option<i64>,
) -> Result<()> {
    let name = edit.add_resource(overlay, "XObject", "Fm", Object::Ref(drawing.form))?;
    let mut sequences = Vec::new();
    if let Some(mcid) = mcid {
        let mut properties = Dict::new();
        properties.insert("MCID", Object::Int(mcid));
        sequences.push([Object::Name(Name::from("Form")), Object::Dict(properties)]);
    }
    if let Some(layer) = &drawing.layer {
        let layer = edit.add_resource(overlay, "Properties", "OC", layer.clone())?;
        sequences.push([Object::Name(Name::from("OC")), Object::Name(layer)]);
    }
    let mut out = Vec::new();
    for sequence in &sequences {
        out.extend(content::op_bytes(b"BDC", sequence));
    }
    out.extend_from_slice(b"q\n");
    out.extend(content::op_bytes(b"cm", &drawing.fit.to_objects()));
    out.extend(content::op_bytes(b"Do", &[Object::Name(name)]));
    out.extend_from_slice(b"Q\n");
    out.extend(b"EMC\n".repeat(sequences.len()));
    edit.draw_over(&out);
    Ok(())
}

pub(crate) fn prune_field_tree(
    overlay: &mut Overlay<'_, '_>,
    tree: &FieldTree,
    nodes: &[ObjRef],
) -> Result<()> {
    let mut roots = overlay.array(tree.form.get(b"Fields"))?.unwrap_or_default();
    let mut gone = BTreeSet::new();
    for &node in nodes {
        overlay.limits().check()?;
        let mut current = node;
        loop {
            gone.insert(current);
            let Some(&Some(parent)) = tree.parents.get(&current) else {
                roots.retain(|root| root.as_reference() != Some(current));
                break;
            };
            let dict = overlay
                .dict(Some(&Object::Ref(parent)))?
                .unwrap_or_default();
            let mut kids = overlay.array(dict.get(b"Kids"))?.unwrap_or_default();
            kids.retain(|kid| kid.as_reference() != Some(current));
            if !kids.is_empty() {
                update(overlay, parent, |dict| {
                    dict.insert("Kids", Object::Array(kids));
                })?;
                break;
            }
            current = parent;
        }
    }
    let root = overlay.root()?;
    if roots.is_empty() {
        return update(overlay, root, |catalog| {
            catalog.remove(b"AcroForm");
        });
    }
    let order = overlay.array(tree.form.get(b"CO"))?;
    let change = |form: &mut Dict| {
        form.insert("Fields", Object::Array(roots));
        form.remove(b"XFA");
        form.remove(b"NeedAppearances");
        if let Some(mut order) = order {
            order.retain(|item| item.as_reference().is_none_or(|r| !gone.contains(&r)));
            form.insert("CO", Object::Array(order));
        }
    };
    match tree.form_ref {
        Some(form) => update(overlay, form, change),
        None => update(overlay, root, |catalog| {
            if let Some(Object::Dict(form)) = catalog.get(b"AcroForm") {
                let mut form = form.clone();
                change(&mut form);
                catalog.insert("AcroForm", Object::Dict(form));
            }
        }),
    }
}
