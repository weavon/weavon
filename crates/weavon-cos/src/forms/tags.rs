use std::collections::{BTreeMap, BTreeSet};

use crate::error::{CosError, Result};
use crate::forms::fill::update;
use crate::forms::{FieldKind, TerminalField};
use crate::limits::Limit;
use crate::object::{Dict, Name, ObjRef, Object};
use crate::overlay::{Node, Overlay};
use crate::page_edit::PageEdit;
use crate::text::text_string;

/// The structure tree of a document, while a flatten turns the widgets into
/// page content. A widget is in the tree through an object reference of its
/// `Form` element and through its `/StructParent` key. Page content is in
/// the tree through a marked-content ID (ISO 32000-1, 14.7.4).
pub(crate) struct Tags {
    root: ObjRef,
    parents: BTreeMap<i64, Object>,
    next_key: i64,
}

impl Tags {
    /// Returns `None` for a document with no structure tree.
    pub(crate) fn read(overlay: &Overlay<'_, '_>) -> Result<Option<Tags>> {
        let catalog = overlay
            .dict(Some(&Object::Ref(overlay.root()?)))?
            .unwrap_or_default();
        let Some(root) = catalog.get_ref(b"StructTreeRoot") else {
            return Ok(None);
        };
        let Some(tree) = overlay.dict(Some(&Object::Ref(root)))? else {
            return Ok(None);
        };
        let mut parents = BTreeMap::new();
        if let Some(numbers) = tree.get(b"ParentTree") {
            read_numbers(overlay, numbers, &mut parents, &mut BTreeSet::new(), 1)?;
        }
        let after_last = parents
            .last_key_value()
            .map_or(0, |(key, _)| key.saturating_add(1));
        Ok(Some(Tags {
            root,
            parents,
            next_key: tree
                .get_int(b"ParentTreeNextKey")
                .unwrap_or(0)
                .max(after_last),
        }))
    }

    /// Puts the content of `widget` in its structure element and returns the
    /// marked-content ID of the content on the page. A widget that is in no
    /// element gets a new `Form` element at the end of the tree.
    pub(crate) fn place(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        page: &mut PageEdit,
        widget: ObjRef,
        dict: &Dict,
        field: &TerminalField,
    ) -> Result<i64> {
        let element = match self.take_element(dict) {
            Some(element) => element,
            None => self.add_form(overlay)?,
        };
        let key = match page.dict.get_int(b"StructParents") {
            Some(key) => key,
            None => {
                let key = self.next_key;
                self.next_key = key.saturating_add(1);
                page.dict.insert("StructParents", Object::Int(key));
                key
            }
        };
        let mut owners = match self.parents.remove(&key) {
            Some(Object::Array(owners)) => owners,
            value => overlay.array(value.as_ref())?.unwrap_or_default(),
        };
        let mcid = owners.len() as i64;
        owners.push(Object::Ref(element));
        self.parents.insert(key, Object::Array(owners));
        let mut content = Dict::new();
        content.insert("Type", Object::Name(Name::from("MCR")));
        content.insert("Pg", Object::Ref(page.r));
        content.insert("MCID", Object::Int(mcid));
        replace_widget(overlay, element, widget, Some(Object::Dict(content)))?;
        describe(overlay, element, dict, field)?;
        Ok(mcid)
    }

    /// Takes a widget that shows nothing out of the structure tree, with its
    /// element when the element holds nothing else.
    pub(crate) fn remove(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        widget: ObjRef,
        dict: &Dict,
    ) -> Result<()> {
        let Some(element) = self.take_element(dict) else {
            return Ok(());
        };
        if replace_widget(overlay, element, widget, None)? {
            return Ok(());
        }
        let dict = overlay
            .dict(Some(&Object::Ref(element)))?
            .unwrap_or_default();
        let Some(parent) = dict.get_ref(b"P") else {
            return Ok(());
        };
        let mut kids = kids_of(overlay, parent)?;
        kids.retain(|kid| kid.as_reference() != Some(element));
        update(overlay, parent, |dict| {
            dict.insert("K", Object::Array(kids));
        })
    }

    pub(crate) fn write(self, overlay: &mut Overlay<'_, '_>) -> Result<()> {
        let mut numbers = Dict::new();
        numbers.insert(
            "Nums",
            Object::Array(
                self.parents
                    .into_iter()
                    .flat_map(|(key, value)| [Object::Int(key), value])
                    .collect(),
            ),
        );
        let numbers = overlay.add(Node::Object(Object::Dict(numbers)))?;
        update(overlay, self.root, |tree| {
            tree.insert("ParentTree", Object::Ref(numbers));
            tree.insert("ParentTreeNextKey", Object::Int(self.next_key));
        })
    }

    fn take_element(&mut self, widget: &Dict) -> Option<ObjRef> {
        self.parents
            .remove(&widget.get_int(b"StructParent")?)?
            .as_reference()
    }

    fn add_form(&self, overlay: &mut Overlay<'_, '_>) -> Result<ObjRef> {
        let mut parent = self.root;
        if let Some(top) = kids_of(overlay, self.root)?
            .first()
            .and_then(Object::as_reference)
            && overlay
                .dict(Some(&Object::Ref(top)))?
                .is_some_and(|dict| dict.get(b"S").is_some())
        {
            parent = top;
        }
        let mut form = Dict::new();
        form.insert("Type", Object::Name(Name::from("StructElem")));
        form.insert("S", Object::Name(Name::from("Form")));
        form.insert("P", Object::Ref(parent));
        let form = overlay.add(Node::Object(Object::Dict(form)))?;
        let mut kids = kids_of(overlay, parent)?;
        kids.push(Object::Ref(form));
        update(overlay, parent, |dict| {
            dict.insert("K", Object::Array(kids));
        })?;
        Ok(form)
    }
}

fn read_numbers(
    overlay: &Overlay<'_, '_>,
    node: &Object,
    numbers: &mut BTreeMap<i64, Object>,
    seen: &mut BTreeSet<ObjRef>,
    depth: usize,
) -> Result<()> {
    overlay.limits().check()?;
    if depth > overlay.limits().max_depth {
        return Err(CosError::Limit(Limit::Depth));
    }
    if node.as_reference().is_some_and(|r| !seen.insert(r)) {
        return Ok(());
    }
    let Some(node) = overlay.dict(Some(node))? else {
        return Ok(());
    };
    let pairs = overlay.array(node.get(b"Nums"))?.unwrap_or_default();
    for pair in pairs.as_chunks::<2>().0 {
        if let [Object::Int(key), value] = pair {
            numbers.insert(*key, value.clone());
        }
    }
    for kid in overlay.array(node.get(b"Kids"))?.unwrap_or_default() {
        read_numbers(overlay, &kid, numbers, seen, depth + 1)?;
    }
    Ok(())
}

fn kids_of(overlay: &Overlay<'_, '_>, element: ObjRef) -> Result<Vec<Object>> {
    let dict = overlay
        .dict(Some(&Object::Ref(element)))?
        .unwrap_or_default();
    Ok(match (overlay.array(dict.get(b"K"))?, dict.get(b"K")) {
        (Some(kids), _) => kids,
        (None, kid) => kid.cloned().into_iter().collect(),
    })
}

/// Puts `content` in the place of the object reference to `widget` in the
/// kids of `element`, and returns `true` when the element has a kid after
/// the change.
fn replace_widget(
    overlay: &mut Overlay<'_, '_>,
    element: ObjRef,
    widget: ObjRef,
    content: Option<Object>,
) -> Result<bool> {
    let mut content = content;
    let mut kids = Vec::new();
    for kid in kids_of(overlay, element)? {
        let is_widget = overlay
            .dict(Some(&kid))?
            .is_some_and(|kid| kid.get_ref(b"Obj") == Some(widget));
        if is_widget {
            kids.extend(content.take());
        } else {
            kids.push(kid);
        }
    }
    kids.extend(content);
    let has_kids = !kids.is_empty();
    update(overlay, element, |dict| {
        dict.insert("K", Object::Array(kids));
    })?;
    Ok(has_kids)
}

/// Gives a `Form` element the attributes of a form field that is page
/// content (ISO 32000-1, Table 348).
fn describe(
    overlay: &mut Overlay<'_, '_>,
    element: ObjRef,
    widget: &Dict,
    field: &TerminalField,
) -> Result<()> {
    let dict = overlay
        .dict(Some(&Object::Ref(element)))?
        .unwrap_or_default();
    if !dict.has_name(b"S", b"Form") {
        return Ok(());
    }
    let role = match field.kind {
        FieldKind::Text | FieldKind::Choice | FieldKind::Signature => "tv",
        FieldKind::Checkbox => "cb",
        FieldKind::Radio => "rb",
        FieldKind::Button => "pb",
    };
    let own = overlay
        .dict(Some(&Object::Ref(field.r)))?
        .unwrap_or_default();
    let name = match overlay.object(own.get(b"TU"))? {
        Some(Object::String(name)) => name,
        _ => text_string(&field.name),
    };
    let mut attributes = Dict::new();
    attributes.insert("O", Object::Name(Name::from("PrintField")));
    attributes.insert("Role", Object::Name(Name::from(role)));
    if matches!(field.kind, FieldKind::Checkbox | FieldKind::Radio) {
        let is_on = widget
            .get_name(b"AS")
            .is_some_and(|state| state.as_bytes() != b"Off");
        let state = if is_on { "on" } else { "off" };
        attributes.insert("checked", Object::Name(Name::from(state)));
    }
    attributes.insert("Desc", Object::String(name));
    let mut attributes = Object::Dict(attributes);
    if let Some(old) = dict.get(b"A") {
        let mut all = overlay
            .array(Some(old))?
            .unwrap_or_else(|| vec![old.clone()]);
        all.push(attributes);
        attributes = Object::Array(all);
    }
    update(overlay, element, |dict| {
        dict.insert("A", attributes);
    })
}
