//! Read and publish the Word custom XML item and its relationships.
use super::super::document::native_context;
use super::{Result, failed, rm};
use rm::{EmbeddedCustomXmlManifest, PackagePart};
use std::collections::BTreeSet;
use weavon::{ReaderOptions, TrackChanges};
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
    let mut used: Vec<String> = Vec::new();
    visit(&doc.root, &mut |n| {
        if n.name.local == "Relationship"
            && let Some((_, id)) = n.attrs.iter().find(|(k, _)| k.local == "Id")
        {
            used.push(id.to_string());
        }
    });
    if !used.iter().any(|id| id == "rIdWeavonReview") {
        return Ok("rIdWeavonReview".to_owned());
    }
    for n in 2..=u32::MAX {
        let candidate = format!("rIdWeavonReview{n}");
        if !used.iter().any(|id| id == &candidate) {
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
    let mut used: Vec<u32> = Vec::new();
    for name in archive.entry_names() {
        if let Some(item) = name.strip_prefix("customXml/") {
            let index = item
                .trim_start_matches(|ch: char| !ch.is_ascii_digit())
                .split('.')
                .next();
            if let Some(i) = index.and_then(|n| n.parse::<u32>().ok()) {
                used.push(i);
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
#[inline(never)]
fn visit(root: &xml::XmlElement, see: &mut dyn FnMut(&xml::XmlElement)) {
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
    visit(&document(bytes)?.root, &mut |n| ids.extend(revision(n)));
    Ok(ids)
}

fn read_comments_part(archive: &mut Archive<'_>) -> Result<Vec<(String, rm::Comment)>> {
    let mut out: Vec<(String, rm::Comment)> = Vec::new();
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
                visit(child, &mut |n| {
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
            visit(node, &mut |n| {
                if n.name.local == "t" {
                    for c in &n.children {
                        if let xml::XmlNode::Text(t) = c {
                            text.push_str(t);
                        }
                    }
                }
            });
        }
        let comment = rm::Comment { author, text };
        if let Some((_, slot)) = out.iter_mut().find(|(k, _)| k == id) {
            *slot = comment;
        } else {
            out.push((id.to_owned(), comment));
        }
    }
    weavon::ast::SortCold::sort_cold_by(out.as_mut_slice(), |a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn normalize_review_doc(doc: &mut weavon::ast::Pandoc, media: &weavon::MediaBag) {
    use weavon::ast::walk::{VisitorMut, query_inlines, walk_mut};
    use weavon::ast::{Block, ColWidth, Inline};

    let mut referenced = BTreeSet::new();
    query_inlines(doc, |inline| {
        if let Inline::Link(link) = inline
            && let Some(fragment) = link.2.url.strip_prefix('#')
        {
            referenced.insert(fragment.to_owned());
        }
    });

    struct Normalizer<'a> {
        media: &'a weavon::MediaBag,
        referenced: &'a BTreeSet<String>,
    }

    impl VisitorMut for Normalizer<'_> {
        fn block(&mut self, block: &mut Block) {
            if let Block::Table(table) = block {
                for colspec in &mut table.col_specs {
                    colspec.width = ColWidth::ColWidthDefault;
                }
            }
        }

        fn inline(&mut self, inline: &mut Inline) {
            if let Inline::Image(img) = inline
                && let Some(item) = self.media.get(img.2.url.as_str())
            {
                img.2.url = format!("sha256:{}", rm::Sha256Digest::of(&item.contents)).into();
            }
        }

        fn inlines(&mut self, inlines: &mut Vec<Inline>) {
            let mut stripped = false;
            inlines.retain(|inline| {
                let is_word_bookmark = matches!(
                    inline,
                    Inline::Span(span)
                        if span.1.is_empty()
                            && span.0.attributes.is_empty()
                            && span.0.classes.len() == 1
                            && span.0.classes[0] == "anchor"
                            && span.0.id.starts_with('_')
                            && !self.referenced.contains(span.0.id.as_str())
                );
                if is_word_bookmark {
                    stripped = true;
                    false
                } else {
                    true
                }
            });
            if !stripped {
                return;
            }
            let mut merged: Vec<Inline> = Vec::with_capacity(inlines.len());
            for inline in inlines.drain(..) {
                match inline {
                    Inline::Str(s) if s.is_empty() => {}
                    Inline::Str(s) => {
                        if let Some(Inline::Str(prev)) = merged.last_mut() {
                            let mut combined = prev.to_string();
                            combined.push_str(&s);
                            *prev = combined.into();
                        } else {
                            merged.push(Inline::Str(s));
                        }
                    }
                    other => merged.push(other),
                }
            }
            *inlines = merged;
        }
    }

    let mut normalizer = Normalizer {
        media,
        referenced: &referenced,
    };
    walk_mut(doc, &mut normalizer);
}

pub(super) struct AnnotatedDocx {
    pub(super) doc: weavon::ast::Pandoc,
    pub(super) blocks: Vec<rm::ReadBackBlock>,
    pub(super) has_revisions: bool,
    pub(super) orphan_comments: Vec<rm::Comment>,
}

pub(super) fn read_annotated(bytes: &[u8], track_changes: TrackChanges) -> Result<AnnotatedDocx> {
    let mut options = ReaderOptions::default();
    options.track_changes = track_changes;
    let mut cx = native_context();
    let mut reviewed = weavon_docx::read_for_review(bytes, &options, &mut cx)?;
    normalize_review_doc(&mut reviewed.doc, &cx.media);
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).map_err(failed)?;
    let comments_map = read_comments_part(&mut archive)?;

    let mut blocks = super::blocks(&reviewed.doc);
    let mut attached = vec![false; comments_map.len()];
    for (block, meta) in blocks.iter_mut().zip(&reviewed.blocks) {
        block.para_id = meta.para_id.and_then(|id| rm::ParaId::new(id).ok());
        block.revision_ids.extend(meta.revision_ids.iter().copied());
        for id in &meta.comment_ids {
            if let Ok(pos) = comments_map.binary_search_by(|(k, _)| k.as_str().cmp(id.as_str()))
                && !attached[pos]
            {
                attached[pos] = true;
                block.comments.push(comments_map[pos].1.clone());
            }
        }
    }

    let orphan_comments = comments_map
        .into_iter()
        .zip(attached)
        .filter_map(|((_, comment), used)| (!used).then_some(comment))
        .collect();
    Ok(AnnotatedDocx {
        doc: reviewed.doc,
        blocks,
        has_revisions: reviewed.has_revisions,
        orphan_comments,
    })
}
