use std::collections::HashSet;

use weavon_archive::opc::{rels_part_for, resolve_target};
use weavon_archive::xml::Splice;

use super::markup;
use super::session::Parts;
use super::tree::{Tree, Vocab, XmlPart};
use super::types::EditResult;
use crate::gather::Gather as _;
use crate::pptx::relative_target;

pub(super) const CONTENT_TYPES: &str = "[Content_Types].xml";

#[derive(Debug, Clone)]
pub(super) struct Rel {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) external: bool,
    pub(super) node: usize,
}

impl Rel {
    /// Transitional and Strict OOXML use relationship type URIs that
    /// differ but have the same last segment.
    pub(super) fn is(&self, kind: &str) -> bool {
        self.kind.rsplit('/').next() == Some(kind)
    }
}

pub(super) struct Rels {
    pub(super) owner: String,
    pub(super) part: Option<XmlPart>,
    pub(super) list: Vec<Rel>,
}

impl Rels {
    pub(super) fn load(parts: &mut Parts<'_>, owner: &str) -> EditResult<Self> {
        let path = rels_part_for(owner);
        if !parts.has(&path) {
            return Ok(Rels {
                owner: owner.to_owned(),
                part: None,
                list: Vec::new(),
            });
        }
        Ok(Rels::parse(owner.to_owned(), parts.xml(&path)?))
    }

    pub(super) fn load_part(parts: &mut Parts<'_>, name: &str) -> EditResult<Self> {
        Ok(Rels::parse(owner_of(name), parts.xml(name)?))
    }

    #[cold]
    #[inline(never)]
    fn parse(owner: String, part: XmlPart) -> Self {
        let tree = &part.tree;
        let list = tree
            .find(Vocab::PackageRels, "Relationship")
            .filter_map(|node| {
                Some(Rel {
                    id: tree.attr(node, "Id")?.to_owned(),
                    kind: tree.attr(node, "Type")?.to_owned(),
                    target: tree.attr(node, "Target")?.to_owned(),
                    external: tree
                        .attr(node, "TargetMode")
                        .is_some_and(|mode| mode.eq_ignore_ascii_case("External")),
                    node,
                })
            })
            .gather();
        Rels {
            owner,
            part: Some(part),
            list,
        }
    }

    pub(super) fn path(&self) -> String {
        rels_part_for(&self.owner)
    }

    pub(super) fn get(&self, id: &str) -> Option<&Rel> {
        self.list.iter().find(|rel| rel.id == id)
    }

    pub(super) fn target(&self, rel: &Rel) -> Option<String> {
        (!rel.external)
            .then(|| resolve_target(&self.owner, &rel.target))
            .flatten()
    }

    pub(super) fn first(&self, kind: &str) -> Option<(&Rel, String)> {
        self.list
            .iter()
            .filter(|rel| rel.is(kind))
            .find_map(|rel| Some((rel, self.target(rel)?)))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn fresh_id(&self) -> EditResult<String> {
        let next = self
            .list
            .iter()
            .filter_map(|rel| weavon_data::parse_u64(rel.id.strip_prefix("rId")?))
            .max()
            .and_then(|max| max.checked_add(1))
            .unwrap_or(1);
        (next..=u64::MAX)
            .map(|number| weavon_data::prefix_u64("rId", number))
            .find(|id| self.get(id).is_none())
            .ok_or_else(|| {
                edit_err!(
                    Unsupported,
                    "The part {} has no free relationship id",
                    self.owner
                )
            })
    }

    pub(super) fn edit(
        &self,
        parts: &mut Parts<'_>,
        edit: impl FnOnce(&Tree) -> Vec<Splice>,
    ) -> EditResult<()> {
        let part = self
            .part
            .as_ref()
            .ok_or_else(|| edit_err!(Parse, "The part {} has no relationships", self.owner))?;
        parts.splice(part, edit(&part.tree))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn append(
        &self,
        parts: &mut Parts<'_>,
        id: &str,
        kind: &str,
        target: &str,
    ) -> EditResult<()> {
        let target = relative_target(&self.owner, target);
        if self.part.is_some() {
            return self.edit(parts, |tree| {
                vec![markup::append_child(
                    tree,
                    0,
                    &relationship(tree, id, kind, &target),
                )]
            });
        }
        let rels = crate::charts::xml::rels(&[(id, kind, &target)]);
        parts.add(&self.path(), rels.into_bytes())
    }
}

pub(super) fn refuse_strict(part: &XmlPart) -> EditResult<()> {
    let strict = part
        .tree
        .el(0)
        .and_then(|el| el.name.ns.as_deref())
        .is_some_and(|ns| ns.starts_with("http://purl.oclc.org/ooxml/"));
    if strict {
        return Err(edit_err!(
            Unsupported,
            "Chart embedding supports Transitional OOXML only"
        ));
    }
    Ok(())
}

pub(super) fn next_shape_id(tree: &Tree) -> EditResult<u32> {
    (0..)
        .map_while(|idx| tree.node(idx).map(|_| idx))
        .filter(|&idx| tree.local(idx) == "cNvPr")
        .filter_map(|idx| weavon_data::parse_u32(tree.attr(idx, "id")?.trim()))
        .max()
        .unwrap_or(1)
        .checked_add(1)
        .ok_or_else(|| edit_err!(Unsupported, "The part has no free shape id"))
}

pub(super) fn relationship(tree: &Tree, id: &str, kind: &str, target: &str) -> Vec<u8> {
    let name = tree.sibling_name(0, "Relationship");
    markup::element(&name, &[("Id", id), ("Type", kind), ("Target", target)])
}

/// OPC compares part names without the case of ASCII letters, so
/// `_RELS/a.xml.rels` and `_rels/a.xml.RELS` are relationship parts too.
pub(super) fn is_rels_part(name: &str) -> bool {
    rels_part_for(&owner_of(name)).eq_ignore_ascii_case(name)
}

pub(super) fn owner_of(rels: &str) -> String {
    let (folder, file) = rels.rsplit_once('/').unwrap_or(("", rels));
    weavon_data::concat2(without(folder, "_rels"), without(file, ".rels"))
}

fn without<'a>(text: &'a str, suffix: &str) -> &'a str {
    text.len()
        .checked_sub(suffix.len())
        .filter(|&at| {
            text.get(at..)
                .is_some_and(|end| end.eq_ignore_ascii_case(suffix))
        })
        .and_then(|at| text.get(..at))
        .unwrap_or(text)
}

pub(super) fn retarget(target: &str, path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    match target.rsplit_once('/') {
        Some((dir, _)) => weavon_data::concat3(dir, "/", file),
        None => file.to_owned(),
    }
}

/// OPC finds the relationships of a part at its relationship part name. A
/// new part must not take a name whose relationship part already exists.
#[cold]
#[inline(never)]
pub(super) fn free_number(
    parts: &Parts<'_>,
    types: &ContentTypes,
    names: &dyn Fn(u32) -> Vec<String>,
) -> EditResult<u32> {
    let tree = &types.part.tree;
    let overrides = tree
        .find(Vocab::ContentTypes, "Override")
        .filter_map(|node| tree.attr(node, "PartName"))
        .map(|name| name.trim_start_matches('/').to_ascii_lowercase());
    let taken: HashSet<String> = parts
        .names()
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .chain(overrides)
        .collect();
    (1..=u32::MAX)
        .find(|&number| {
            !names(number).iter().any(|name| {
                taken.contains(&name.to_ascii_lowercase())
                    || taken.contains(&rels_part_for(name).to_ascii_lowercase())
            })
        })
        .ok_or_else(|| edit_err!(Unsupported, "The package has no free part name"))
}

fn override_element(element: &str, name: &str, content_type: &str) -> Vec<u8> {
    let name = weavon_data::concat2("/", name);
    markup::element(
        element,
        &[("PartName", &name), ("ContentType", content_type)],
    )
}

pub(super) struct ContentTypes {
    pub(super) part: XmlPart,
}

impl ContentTypes {
    pub(super) fn load(parts: &mut Parts<'_>) -> EditResult<Self> {
        Ok(ContentTypes {
            part: parts.xml(CONTENT_TYPES)?,
        })
    }

    pub(super) fn override_of(&self, name: &str) -> Option<(usize, String)> {
        let tree = &self.part.tree;
        let wanted = weavon_data::concat2("/", name);
        tree.find(Vocab::ContentTypes, "Override")
            .filter(|&node| {
                tree.attr(node, "PartName")
                    .is_some_and(|part| part.eq_ignore_ascii_case(&wanted))
            })
            .find_map(|node| Some((node, tree.attr(node, "ContentType")?.to_owned())))
    }

    /// A part with no `Override` gets its content type from the `Default`
    /// of its extension, so a copy of such a part needs no new entry.
    pub(super) fn add_like(&self, like: &str, name: &str) -> Option<Splice> {
        let (node, kind) = self.override_of(like)?;
        let tree = &self.part.tree;
        let element = tree.sibling_name(node, "Override");
        let at = tree.outer(node).end;
        Some(markup::insert(at, override_element(&element, name, &kind)))
    }

    pub(super) fn add(&self, new_parts: &[(&str, &str)]) -> Splice {
        let tree = &self.part.tree;
        let element = tree.sibling_name(0, "Override");
        let mut overrides = Vec::new();
        for (name, content_type) in new_parts {
            overrides.extend(override_element(&element, name, content_type));
        }
        markup::append_child(tree, 0, &overrides)
    }

    pub(super) fn remove(&self, name: &str) -> Option<Splice> {
        let (node, _) = self.override_of(name)?;
        Some(markup::remove(&self.part.tree, node))
    }
}
