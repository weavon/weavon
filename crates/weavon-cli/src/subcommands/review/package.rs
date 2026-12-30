//! Read and publish the Word custom XML item and its relationships.
use super::{Result, failed, rm};
use rm::{BlockKind, EmbeddedCustomXmlManifest, PackagePart};
use std::collections::{BTreeMap, BTreeSet};
use weavon_archive::{
    xml,
    zip::{Archive, ArchiveLimits, ArchiveWriter},
};

fn parts(bytes: &[u8]) -> Result<Vec<PackagePart>> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).map_err(failed)?;
    let names = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    names
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            Ok(PackagePart {
                name,
                data: archive.read_index(i).map_err(failed)?,
            })
        })
        .collect()
}
fn write(parts: Vec<PackagePart>) -> Result<Vec<u8>> {
    let mut zip = ArchiveWriter::new();
    for p in parts {
        zip.write_deflated(&p.name, &p.data).map_err(failed)?;
    }
    zip.finish().map_err(failed)
}

fn free_relationship_id(rels_xml: &str) -> Result<String> {
    let doc = xml::parse(
        rels_xml,
        &xml::XmlLimits::default(),
        xml::XmlOptions::default(),
    )
    .map_err(failed)?;
    let mut used = BTreeSet::new();
    visit(&doc.root, |n| {
        if n.name.local == "Relationship"
            && let Some((_, id)) = n.attrs.iter().find(|(k, _)| k.local == "Id")
        {
            used.insert(id.clone());
        }
    });
    if !used.contains("rIdWeavonReview") {
        return Ok("rIdWeavonReview".to_owned());
    }
    for n in 2..=u32::MAX {
        let candidate = format!("rIdWeavonReview{n}");
        if !used.contains(candidate.as_str()) {
            return Ok(candidate);
        }
    }
    Err(failed("No available relationship identifier."))
}

pub(super) fn embed(bytes: &[u8], manifest: &EmbeddedCustomXmlManifest) -> Result<Vec<u8>> {
    let mut parts = parts(bytes)?;
    let extras = manifest.custom_xml_parts();
    let rel_id = {
        let rels_part = parts
            .iter()
            .find(|p| p.name == "word/_rels/document.xml.rels")
            .ok_or_else(|| failed("Missing package part."))?;
        free_relationship_id(std::str::from_utf8(&rels_part.data).map_err(failed)?)?
    };
    let mut insert = |name: &str, end: &str, value: &str| -> Result<()> {
        let part = parts
            .iter_mut()
            .find(|p| p.name == name)
            .ok_or_else(|| failed("Missing package part."))?;
        let i = std::str::from_utf8(&part.data)
            .map_err(failed)?
            .rfind(end)
            .ok_or_else(|| failed("Invalid package part."))?;
        part.data.splice(i..i, value.bytes());
        Ok(())
    };
    insert(
        "word/_rels/document.xml.rels",
        "</Relationships>",
        &format!(
            r#"<Relationship Id="{rel_id}" Type="{}" Target="../{}"/>"#,
            rm::CUSTOM_XML_RELATIONSHIP,
            extras.item.name
        ),
    )?;
    insert(
        "[Content_Types].xml",
        "</Types>",
        &format!(
            r#"<Override PartName="/{}" ContentType="{}"/>"#,
            extras.item_props.name,
            rm::CUSTOM_XML_PROPS_CONTENT_TYPE
        ),
    )?;
    parts.extend([extras.item, extras.item_props, extras.item_rels]);
    let bytes = write(parts)?;
    if embedded(&bytes)? != *manifest {
        return Err(failed("The exported manifest changed."));
    }
    Ok(bytes)
}
pub(super) fn embedded(bytes: &[u8]) -> Result<EmbeddedCustomXmlManifest> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).map_err(failed)?;
    let names = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    EmbeddedCustomXmlManifest::from_package(&names, &mut |i| {
        archive.read_index(i).map_err(|e| e.to_string())
    })
    .map_err(failed)
}

pub(super) fn packaging(bytes: &[u8]) -> Result<rm::CustomXmlPackaging> {
    let archive = Archive::open(bytes, ArchiveLimits::default()).map_err(failed)?;
    let mut used = BTreeSet::new();
    for name in archive.entry_names() {
        if let Some(item) = name.strip_prefix("customXml/") {
            let index = item
                .trim_start_matches(|ch: char| !ch.is_ascii_digit())
                .split('.')
                .next();
            if let Some(i) = index.and_then(|n| n.parse::<u32>().ok()) {
                used.insert(i);
            }
        }
    }
    let next = (1..=u32::MAX)
        .find(|n| !used.contains(n))
        .and_then(std::num::NonZeroU32::new)
        .ok_or_else(|| failed("No available custom XML part."))?;
    Ok(rm::CustomXmlPackaging::new(next))
}
pub(super) fn remove(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut parts = parts(bytes)?;
    rm::strip_review_manifests(&mut parts).map_err(failed)?;
    if !rm::review_manifest_stripped(&parts).map_err(failed)? {
        return Err(failed("The Word file still has review metadata."));
    }
    write(parts)
}
fn parse_part(archive: &mut Archive<'_>, name: &str) -> Result<Option<xml::XmlDoc>> {
    let Some(data) = archive.read(name).map_err(failed)? else {
        return Ok(None);
    };
    xml::parse(
        std::str::from_utf8(&data).map_err(failed)?,
        &xml::XmlLimits::default(),
        xml::XmlOptions::default(),
    )
    .map(Some)
    .map_err(failed)
}
fn document(bytes: &[u8]) -> Result<xml::XmlDoc> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).map_err(failed)?;
    parse_part(&mut archive, "word/document.xml")?.ok_or_else(|| failed("Missing Word body."))
}
fn visit(root: &xml::XmlElement, mut see: impl FnMut(&xml::XmlElement)) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        see(node);
        stack.extend(node.children.iter().rev().filter_map(|c| {
            if let xml::XmlNode::Element(e) = c {
                Some(e)
            } else {
                None
            }
        }));
    }
}
fn attr<'a>(node: &'a xml::XmlElement, local: &str) -> Option<&'a str> {
    node.attrs
        .iter()
        .find(|(k, _)| k.local == local)
        .map(|(_, v)| v.as_str())
}
fn element_children(node: &xml::XmlElement) -> impl Iterator<Item = &xml::XmlElement> {
    node.children.iter().filter_map(|c| match c {
        xml::XmlNode::Element(e) => Some(e),
        _ => None,
    })
}
fn revision(node: &xml::XmlElement) -> Option<u32> {
    if !matches!(node.name.local.as_str(), "ins" | "del") {
        return None;
    }
    attr(node, "id")?.parse().ok()
}
pub(super) fn revisions(bytes: &[u8]) -> Result<BTreeSet<u32>> {
    let mut ids = BTreeSet::new();
    visit(&document(bytes)?.root, |n| ids.extend(revision(n)));
    Ok(ids)
}

fn read_comments_part(archive: &mut Archive<'_>) -> Result<BTreeMap<String, rm::Comment>> {
    let mut out = BTreeMap::new();
    let Some(doc) = parse_part(archive, "word/comments.xml")? else {
        return Ok(out);
    };
    for node in element_children(&doc.root) {
        if node.name.local != "comment" {
            continue;
        }
        let Some(id) = attr(node, "id") else {
            continue;
        };
        let author = attr(node, "author").unwrap_or_default().to_owned();
        let mut text = String::new();
        let mut para_count = 0usize;
        for child in element_children(node) {
            if child.name.local == "p" {
                let mut para_text = String::new();
                visit(child, |n| {
                    if n.name.local == "t" {
                        for c in &n.children {
                            if let xml::XmlNode::Text(t) = c {
                                para_text.push_str(t);
                            }
                        }
                    } else if n.name.local == "tab" {
                        para_text.push('\t');
                    } else if matches!(n.name.local.as_str(), "br" | "cr") {
                        para_text.push('\n');
                    }
                });
                if para_count > 0 && !para_text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&para_text);
                para_count += 1;
            }
        }
        if para_count == 0 {
            visit(node, |n| {
                if n.name.local == "t" {
                    for c in &n.children {
                        if let xml::XmlNode::Text(t) = c {
                            text.push_str(t);
                        }
                    }
                }
            });
        }
        out.insert(id.to_owned(), rm::Comment { author, text });
    }
    Ok(out)
}

#[derive(Debug, PartialEq, Eq)]
enum UnitKind {
    Para,
    Table,
    List(String),
}

struct BodyUnit {
    kind: UnitKind,
    para_id: Option<rm::ParaId>,
    revs: Vec<u32>,
    note_ids: Vec<String>,
}

fn list_num_id(p: &xml::XmlElement) -> Option<String> {
    let p_pr = element_children(p).find(|c| c.name.local == "pPr")?;
    let num_pr = element_children(p_pr).find(|c| c.name.local == "numPr")?;
    let num_id = element_children(num_pr).find(|c| c.name.local == "numId")?;
    let val = attr(num_id, "val")?;
    (val != "0" && !val.is_empty()).then(|| val.to_owned())
}

fn has_accepted_content(node: &xml::XmlElement) -> bool {
    let mut stack = Vec::new();
    for child in element_children(node) {
        if child.name.local != "pPr" {
            stack.push(child);
        }
    }
    while let Some(el) = stack.pop() {
        match el.name.local.as_str() {
            "del" | "moveFrom" | "rPr" | "pPr" | "commentRangeStart" | "commentRangeEnd"
            | "commentReference" | "bookmarkStart" | "bookmarkEnd" => continue,
            "t" => {
                if el
                    .children
                    .iter()
                    .any(|c| matches!(c, xml::XmlNode::Text(t) if !t.is_empty()))
                {
                    return true;
                }
            }
            "drawing" | "pict" | "object" | "sym" | "oMath" | "oMathPara" | "br" | "cr" | "tab" => {
                return true;
            }
            "checkbox" => return true,
            _ => {}
        }
        for child in element_children(el) {
            stack.push(child);
        }
    }
    false
}

fn collect_comment_ids(node: &xml::XmlElement, out: &mut Vec<String>) {
    visit(node, |n| {
        if matches!(
            n.name.local.as_str(),
            "commentRangeStart" | "commentReference"
        ) && let Some(id) = attr(n, "id")
            && !out.iter().any(|seen| seen == id)
        {
            out.push(id.to_owned());
        }
    });
}

fn collect_body_units(
    container: &xml::XmlElement,
    units: &mut Vec<BodyUnit>,
    pending_comments: &mut Vec<String>,
    has_revisions: &mut bool,
) {
    for child in element_children(container) {
        match child.name.local.as_str() {
            "sectPr" | "bookmarkStart" | "bookmarkEnd" | "commentRangeEnd" => {}
            "commentRangeStart" => {
                if let Some(id) = attr(child, "id")
                    && !pending_comments.iter().any(|seen| seen == id)
                {
                    pending_comments.push(id.to_owned());
                }
            }
            "sdt" => {
                if let Some(content) =
                    element_children(child).find(|c| c.name.local == "sdtContent")
                {
                    collect_body_units(content, units, pending_comments, has_revisions);
                }
            }
            "customXml" => {
                collect_body_units(child, units, pending_comments, has_revisions);
            }
            "tbl" => {
                let mut rev_ids = BTreeSet::new();
                visit(child, |n| rev_ids.extend(revision(n)));
                *has_revisions |= !rev_ids.is_empty();
                let mut comment_ids = Vec::new();
                std::mem::swap(&mut comment_ids, pending_comments);
                collect_comment_ids(child, &mut comment_ids);
                units.push(BodyUnit {
                    kind: UnitKind::Table,
                    para_id: None,
                    revs: rev_ids.into_iter().collect(),
                    note_ids: comment_ids,
                });
            }
            "p" => {
                let mut rev_ids = BTreeSet::new();
                visit(child, |n| rev_ids.extend(revision(n)));
                *has_revisions |= !rev_ids.is_empty();
                let mut comment_ids = Vec::new();
                std::mem::swap(&mut comment_ids, pending_comments);
                collect_comment_ids(child, &mut comment_ids);
                if !has_accepted_content(child) {
                    continue;
                }
                let para_id = attr(child, "paraId")
                    .and_then(|v| u32::from_str_radix(v, 16).ok())
                    .and_then(|id| rm::ParaId::new(id).ok());
                if let Some(num_id) = list_num_id(child) {
                    if let Some(prev) = units.last_mut()
                        && prev.kind == UnitKind::List(num_id.clone())
                    {
                        if prev.para_id.is_none() {
                            prev.para_id = para_id;
                        }
                        prev.revs.extend(rev_ids);
                        for id in comment_ids {
                            if !prev.note_ids.iter().any(|seen| seen == &id) {
                                prev.note_ids.push(id);
                            }
                        }
                        continue;
                    }
                    units.push(BodyUnit {
                        kind: UnitKind::List(num_id),
                        para_id,
                        revs: rev_ids.into_iter().collect(),
                        note_ids: comment_ids,
                    });
                } else {
                    units.push(BodyUnit {
                        kind: UnitKind::Para,
                        para_id,
                        revs: rev_ids.into_iter().collect(),
                        note_ids: comment_ids,
                    });
                }
            }
            _ => {}
        }
    }
}

fn kind_matches(unit: &UnitKind, block: BlockKind) -> bool {
    match unit {
        UnitKind::Table => block == BlockKind::Table,
        UnitKind::List(_) => matches!(block, BlockKind::BulletList | BlockKind::OrderedList),
        UnitKind::Para => !matches!(
            block,
            BlockKind::Table | BlockKind::BulletList | BlockKind::OrderedList
        ),
    }
}

pub(super) struct Annotations {
    pub(super) has_revisions: bool,
    pub(super) orphan_comments: Vec<rm::Comment>,
}

pub(super) fn annotate(bytes: &[u8], blocks: &mut [rm::ReadBackBlock]) -> Result<Annotations> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).map_err(failed)?;
    let doc = parse_part(&mut archive, "word/document.xml")?
        .ok_or_else(|| failed("Missing Word body."))?;
    let comments_map = read_comments_part(&mut archive)?;
    let body = element_children(&doc.root)
        .find(|c| c.name.local == "body")
        .unwrap_or(&doc.root);
    let mut units = Vec::new();
    let mut pending_comments = Vec::new();
    let mut has_revisions = false;
    collect_body_units(body, &mut units, &mut pending_comments, &mut has_revisions);

    let mut attached_comments = BTreeSet::new();
    let mut apply_unit = |unit: &BodyUnit, block: &mut rm::ReadBackBlock| {
        block.para_id = unit.para_id;
        block.revision_ids.extend(unit.revs.iter().copied());
        for id in &unit.note_ids {
            if let Some(comment) = comments_map.get(id)
                && attached_comments.insert(id.clone())
            {
                block.comments.push(comment.clone());
            }
        }
    };

    if units.len() == blocks.len() {
        for (unit, block) in units.iter().zip(blocks.iter_mut()) {
            apply_unit(unit, block);
        }
    } else {
        let mut block_idx = 0usize;
        for unit in &units {
            while block_idx < blocks.len() && !kind_matches(&unit.kind, blocks[block_idx].kind) {
                block_idx += 1;
            }
            if block_idx < blocks.len() {
                apply_unit(unit, &mut blocks[block_idx]);
                block_idx += 1;
            }
        }
    }

    let orphan_comments = comments_map
        .into_iter()
        .filter(|(id, _)| !attached_comments.contains(id))
        .map(|(_, comment)| comment)
        .collect();
    Ok(Annotations {
        has_revisions,
        orphan_comments,
    })
}
