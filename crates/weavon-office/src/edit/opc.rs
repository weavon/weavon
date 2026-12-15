use std::collections::HashSet;

use weavon_archive::opc::{rels_part_for, resolve_target};
use weavon_archive::xml::Splice;

use super::markup;
use super::session::Parts;
use super::tree::{Tree, Vocab, XmlPart};
use super::types::{EditResult, parse_error, unsupported};
use crate::pptx::relative_target;

pub(super) const CONTENT_TYPES: &str = "[Content_Types].xml";
const PACKAGE_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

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

    fn parse(owner: String, part: XmlPart) -> Self {
        let tree = part.tree();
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
            .collect();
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

    pub(super) fn fresh_id(&self) -> EditResult<String> {
        let next = self
            .list
            .iter()
            .filter_map(|rel| rel.id.strip_prefix("rId")?.parse::<u64>().ok())
            .max()
            .and_then(|max| max.checked_add(1))
            .unwrap_or(1);
        (next..=u64::MAX)
            .chain(1..next)
            .map(|number| format!("rId{number}"))
            .find(|id| self.get(id).is_none())
            .ok_or_else(|| {
                unsupported(format!(
                    "The part {} has no free relationship id",
                    self.owner
                ))
            })
    }

    pub(super) fn edit(
        &self,
        parts: &mut Parts<'_>,
        edit: impl FnOnce(&Tree<'_>) -> Vec<Splice>,
    ) -> EditResult<()> {
        let part = self
            .part
            .as_ref()
            .ok_or_else(|| parse_error(format!("The part {} has no relationships", self.owner)))?;
        let bytes = markup::apply(&part.bytes, edit(&part.tree()))?;
        parts.replace(part, bytes)
    }

    /// Adds the relationship `id` of type `kind` to the part `target`, and
    /// makes the relationship part when the owner has none.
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
        let text = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELS}"><Relationship Id="{}" Type="{}" Target="{}"/></Relationships>"#,
            markup::attr(id),
            markup::attr(kind),
            markup::attr(&target)
        );
        parts.add(&self.path(), text.into_bytes())
    }
}

/// Chart embedding writes Transitional namespaces, so it refuses a part
/// whose root has a Strict namespace.
pub(super) fn refuse_strict(part: &XmlPart) -> EditResult<()> {
    let strict = part
        .tree()
        .el(0)
        .and_then(|el| el.name.ns.as_deref())
        .is_some_and(|ns| ns.starts_with("http://purl.oclc.org/ooxml/"));
    if strict {
        return Err(unsupported(
            "Chart embedding supports Transitional OOXML only",
        ));
    }
    Ok(())
}

/// Returns one more than the largest `cNvPr` id of the part, so that a new
/// shape has an id that no other shape has.
pub(super) fn next_shape_id(tree: &Tree<'_>) -> EditResult<u32> {
    (0..)
        .map_while(|idx| tree.node(idx).map(|_| idx))
        .filter(|&idx| tree.local(idx) == "cNvPr")
        .filter_map(|idx| tree.attr(idx, "id")?.trim().parse::<u32>().ok())
        .max()
        .unwrap_or(1)
        .checked_add(1)
        .ok_or_else(|| unsupported("The part has no free shape id"))
}

pub(super) fn relationship(tree: &Tree<'_>, id: &str, kind: &str, target: &str) -> Vec<u8> {
    let name = tree.sibling_name(0, "Relationship");
    format!(
        r#"<{name} Id="{}" Type="{}" Target="{}"/>"#,
        markup::attr(id),
        markup::attr(kind),
        markup::attr(target)
    )
    .into_bytes()
}

/// OPC compares part names without the case of ASCII letters, so
/// `_RELS/a.xml.rels` and `_rels/a.xml.RELS` are relationship parts too.
pub(super) fn is_rels_part(name: &str) -> bool {
    rels_part_for(&owner_of(name)).eq_ignore_ascii_case(name)
}

pub(super) fn owner_of(rels: &str) -> String {
    let (folder, file) = rels.rsplit_once('/').unwrap_or(("", rels));
    format!("{}{}", without(folder, "_rels"), without(file, ".rels"))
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
        Some((dir, _)) => format!("{dir}/{file}"),
        None => file.to_owned(),
    }
}

/// Returns the smallest number `n` for which each name of `names(n)` is
/// free. A name is free when no part has it in any case of ASCII letters
/// and no `Override` names it.
pub(super) fn free_number(
    parts: &Parts<'_>,
    types: &ContentTypes,
    names: impl Fn(u32) -> Vec<String>,
) -> EditResult<u32> {
    let tree = types.part.tree();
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
            !names(number)
                .iter()
                .any(|name| taken.contains(&name.to_ascii_lowercase()))
        })
        .ok_or_else(|| unsupported("The package has no free part name"))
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
        let tree = self.part.tree();
        let wanted = format!("/{name}");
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
        let tree = self.part.tree();
        let element = tree.sibling_name(node, "Override");
        let at = tree.outer(node).end;
        Some(Splice {
            range: at..at,
            bytes: format!(
                r#"<{element} PartName="/{}" ContentType="{}"/>"#,
                markup::attr(name),
                markup::attr(&kind)
            )
            .into_bytes(),
        })
    }

    /// Appends an `Override` for each new part, given by its name and its
    /// content type.
    pub(super) fn add(&self, new_parts: &[(&str, &str)]) -> Splice {
        let tree = self.part.tree();
        let element = tree.sibling_name(0, "Override");
        let overrides: String = new_parts
            .iter()
            .map(|(name, content_type)| {
                format!(
                    r#"<{element} PartName="/{}" ContentType="{}"/>"#,
                    markup::attr(name),
                    markup::attr(content_type)
                )
            })
            .collect();
        markup::append_child(&tree, 0, overrides.as_bytes())
    }

    pub(super) fn remove(&self, name: &str) -> Option<Splice> {
        let (node, _) = self.override_of(name)?;
        Some(markup::remove(&self.part.tree(), node))
    }
}
