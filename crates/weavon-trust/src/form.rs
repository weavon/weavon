use std::collections::HashSet;
use std::rc::Rc;

use weavon_cos::{CosDoc, Dict, Name, ObjRef, Object};

use crate::budget::Budget;
use crate::error::Result;
use crate::report::Permission;

const MAX_DEPTH: usize = 64;

/// A node of the tree of form fields, which is a field, a widget of a
/// field, or both.
#[derive(Debug, Clone)]
pub(crate) struct Field {
    pub(crate) r: ObjRef,
    pub(crate) dict: Dict,
    pub(crate) parent: Option<ObjRef>,
    pub(crate) name: Rc<str>,
    pub(crate) kind: Option<Rc<Name>>,
    pub(crate) flags: i64,
    pub(crate) value: Option<Rc<Object>>,
}

impl Field {
    pub(crate) fn is(&self, kind: &[u8]) -> bool {
        self.kind
            .as_ref()
            .is_some_and(|name| name.as_bytes() == kind)
    }
}

pub(crate) fn catalog(doc: &CosDoc<'_>, budget: &mut Budget) -> Result<Dict> {
    let root = doc.root().map(Object::Ref);
    Ok(budget.dict(doc, root.as_ref())?.unwrap_or_default())
}

pub(crate) fn form(doc: &CosDoc<'_>, budget: &mut Budget) -> Result<Option<Dict>> {
    let catalog = catalog(doc, budget)?;
    budget.dict(doc, catalog.get(b"AcroForm"))
}

pub(crate) fn fields(doc: &CosDoc<'_>, budget: &mut Budget) -> Result<Vec<Field>> {
    let Some(form) = form(doc, budget)? else {
        return Ok(Vec::new());
    };
    let mut found: Vec<Field> = Vec::new();
    let mut seen = HashSet::new();
    let roots = budget.array(doc, form.get(b"Fields"))?;
    let mut open: Vec<(Object, Option<usize>, usize)> =
        roots.into_iter().rev().map(|kid| (kid, None, 0)).collect();
    while let Some((object, parent, depth)) = open.pop() {
        let Some(r) = object.as_reference() else {
            continue;
        };
        if depth > MAX_DEPTH || !seen.insert(r) {
            continue;
        }
        let Some(dict) = budget.dict(doc, Some(&object))? else {
            continue;
        };
        let above = parent.map(|at: usize| &found[at]);
        let part = budget.text(doc, dict.get(b"T"))?.map(|text| text.to_text());
        let name: Rc<str> = match (above.map(|field| &field.name), part) {
            (Some(above), Some(part)) if !above.is_empty() => {
                budget.take(above.len())?;
                format!("{above}.{part}").into()
            }
            (Some(above), None) => Rc::clone(above),
            (_, part) => part.unwrap_or_default().into(),
        };
        let own_kind = dict.get_name(b"FT").cloned().map(Rc::new);
        let own_value = dict.get(b"V").cloned().map(Rc::new);
        let field = Field {
            r,
            parent: above.map(|field| field.r),
            name,
            kind: own_kind.or(above.and_then(|field| field.kind.clone())),
            flags: dict
                .get_int(b"Ff")
                .or(above.map(|field| field.flags))
                .unwrap_or(0),
            value: own_value.or(above.and_then(|field| field.value.clone())),
            dict,
        };
        let at = found.len();
        let kids = budget.array(doc, field.dict.get(b"Kids"))?;
        found.push(field);
        open.extend(kids.into_iter().rev().map(|kid| (kid, Some(at), depth + 1)));
    }
    Ok(found)
}

/// The fields that a signature locks (ISO 32000-2, Tables 236 and 259).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lock {
    All,
    Include(Vec<String>),
    Exclude(Vec<String>),
}

impl Lock {
    fn read(doc: &CosDoc<'_>, dict: &Dict, budget: &mut Budget) -> Result<Option<Self>> {
        let mut names = Vec::new();
        for name in budget.array(doc, dict.get(b"Fields"))? {
            names.extend(budget.text(doc, Some(&name))?.map(|name| name.to_text()));
        }
        Ok(match dict.get_name(b"Action").map(Name::as_bytes) {
            Some(b"All") => Some(Lock::All),
            Some(b"Include") => Some(Lock::Include(names)),
            Some(b"Exclude") => Some(Lock::Exclude(names)),
            _ => None,
        })
    }

    pub(crate) fn name_count(&self) -> usize {
        match self {
            Lock::All => 0,
            Lock::Include(names) | Lock::Exclude(names) => names.len(),
        }
    }

    pub(crate) fn holds(&self, field: &str) -> bool {
        let names_it = |names: &[String]| {
            names.iter().any(|name| {
                field
                    .strip_prefix(name.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
        };
        match self {
            Lock::All => true,
            Lock::Include(names) => names_it(names),
            Lock::Exclude(names) => !names_it(names),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Rules {
    pub(crate) permission: Option<Permission>,
    pub(crate) locks: Vec<Lock>,
}

/// Returns the permission of a certification signature, which is the one of
/// its DocMDP transform (ISO 32000-2, 12.8.2.2).
pub(crate) fn certification(
    doc: &CosDoc<'_>,
    signature: &Dict,
    budget: &mut Budget,
) -> Result<Option<Permission>> {
    for reference in budget.array(doc, signature.get(b"Reference"))? {
        let Some(reference) = budget.dict(doc, Some(&reference))? else {
            continue;
        };
        if reference.has_name(b"TransformMethod", b"DocMDP") {
            let parameters = budget
                .dict(doc, reference.get(b"TransformParams"))?
                .unwrap_or_default();
            return Ok(Some(Permission::from_number(parameters.get_int(b"P"))));
        }
    }
    Ok(None)
}

pub(crate) fn rules(
    doc: &CosDoc<'_>,
    fields: &[Field],
    field: ObjRef,
    budget: &mut Budget,
) -> Result<Rules> {
    let mut rules = Rules::default();
    let catalog = catalog(doc, budget)?;
    let permissions = budget.dict(doc, catalog.get(b"Perms"))?.unwrap_or_default();
    if let Some(signature) = budget.dict(doc, permissions.get(b"DocMDP"))? {
        rules.permission =
            Some(certification(doc, &signature, budget)?.unwrap_or(Permission::FillForms));
    }
    for signed in fields.iter().filter(|field| field.is(b"Sig")) {
        let Some(signature) = budget.dict(doc, signed.value.as_deref())? else {
            continue;
        };
        for reference in budget.array(doc, signature.get(b"Reference"))? {
            let Some(reference) = budget.dict(doc, Some(&reference))? else {
                continue;
            };
            if reference.has_name(b"TransformMethod", b"FieldMDP")
                && let Some(parameters) = budget.dict(doc, reference.get(b"TransformParams"))?
            {
                rules.locks.extend(Lock::read(doc, &parameters, budget)?);
            }
        }
        if signed.r == field
            && let Some(lock) = budget.dict(doc, signed.dict.get(b"Lock"))?
        {
            rules.locks.extend(Lock::read(doc, &lock, budget)?);
            if let Some(number) = lock.get_int(b"P") {
                let own = Permission::from_number(Some(number));
                rules.permission = Some(rules.permission.map_or(own, |other| other.min(own)));
            }
        }
    }
    Ok(rules)
}
