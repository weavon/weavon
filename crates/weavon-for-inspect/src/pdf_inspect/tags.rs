//! The roles that the structure tree of a tagged PDF gives to its text.

use weavon_cos::{Dict, Object};

use super::file::{Pdf, obj_integer, obj_items};
use crate::InspectError;
use crate::role::TextRole;

/// The structure elements of the marked content, by the `/StructParents` key of a page or a form.
#[derive(Debug, Default)]
pub(super) struct Tags<'p> {
    parents: Vec<(i64, &'p Object)>,
    role_map: Option<&'p Dict>,
}

impl<'p> Tags<'p> {
    pub(super) fn read(pdf: &'p Pdf<'_>, catalog: &'p Dict) -> Result<Self, InspectError> {
        let mut tags = Self::default();
        if let Some(root) = pdf.dict(catalog, "StructTreeRoot") {
            tags.role_map = pdf.dict(root, "RoleMap");
            if let Some(tree) = pdf.get(root, "ParentTree") {
                tags.add(pdf, tree, 0, &mut Vec::new())?;
            }
        }
        weavon_base::sort::sort_by(&mut tags.parents, |a, b| a.0.cmp(&b.0));
        Ok(tags)
    }

    fn add(
        &mut self,
        pdf: &'p Pdf<'_>,
        node: &'p Object,
        depth: usize,
        seen: &mut Vec<usize>,
    ) -> Result<(), InspectError> {
        let Some(node) = pdf.resolve(node).as_dict() else {
            return Ok(());
        };
        pdf.budget.item()?;
        if depth > pdf.limits.depth.min(64) {
            return Err(InspectError::OverLimit("the depth of the PDF parent tree"));
        }
        let addr = std::ptr::from_ref(node).addr();
        if seen.contains(&addr) {
            return Err(InspectError::Damaged("a repeated PDF parent tree node"));
        }
        seen.push(addr);
        let pairs = pdf.get(node, "Nums").map(obj_items).unwrap_or_default();
        for [key, value] in pairs.as_chunks::<2>().0 {
            if let Some(key) = obj_integer(key) {
                self.parents.push((key, pdf.resolve(value)));
            }
        }
        for kid in pdf.get(node, "Kids").map(obj_items).unwrap_or_default() {
            self.add(pdf, kid, depth + 1, seen)?;
        }
        Ok(())
    }

    pub(super) fn role(
        &self,
        pdf: &Pdf<'_>,
        parents: Option<i64>,
        content: usize,
    ) -> Option<TextRole> {
        let key = parents?;
        let idx = self.parents.binary_search_by_key(&key, |(k, _)| *k).ok()?;
        let element = obj_items(self.parents[idx].1).get(content);
        let mut element = element.and_then(|element| pdf.resolve(element).as_dict());
        for _ in 0..32 {
            let Some(dict) = element else {
                break;
            };
            let kind = pdf.name(dict, "S").unwrap_or_default();
            let mapped = self.role_map.and_then(|map| pdf.name(map, kind));
            if let Some(role) = standard_role(mapped.unwrap_or(kind)) {
                return Some(role);
            }
            element = pdf.dict(dict, "P");
        }
        None
    }
}

pub(super) fn standard_role(kind: &str) -> Option<TextRole> {
    Some(match kind {
        "H" | "H1" | "H2" | "H3" | "H4" | "H5" | "H6" => TextRole::Heading,
        "Title" => TextRole::Title,
        "Note" | "FENote" => TextRole::Footnote,
        "BlockQuote" => TextRole::BlockQuote,
        "Caption" => TextRole::Caption,
        "Table" => TextRole::Table,
        "Figure" => TextRole::Figure,
        "BibEntry" => TextRole::Reference,
        "Artifact" => TextRole::HeaderOrFooter,
        _ => return None,
    })
}
