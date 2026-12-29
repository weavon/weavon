//! Read and publish the Word custom XML item and its relationships.
use super::{Result, failed, rm};
use rm::{EmbeddedCustomXmlManifest, PackagePart};
use std::collections::BTreeSet;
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
pub(super) fn embed(bytes: &[u8], manifest: &EmbeddedCustomXmlManifest) -> Result<Vec<u8>> {
    let mut parts = parts(bytes)?;
    let extras = manifest.custom_xml_parts();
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
            r#"<Relationship Id="rIdWeavonReview" Type="{}" Target="../{}"/>"#,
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
fn document(bytes: &[u8]) -> Result<xml::XmlDoc> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).map_err(failed)?;
    let data = archive
        .read("word/document.xml")
        .map_err(failed)?
        .ok_or_else(|| failed("Missing Word body."))?;
    xml::parse(
        std::str::from_utf8(&data).map_err(failed)?,
        &xml::XmlLimits::default(),
        xml::XmlOptions::default(),
    )
    .map_err(failed)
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
fn revision(node: &xml::XmlElement) -> Option<u32> {
    if !matches!(node.name.local.as_str(), "ins" | "del") {
        return None;
    }
    node.attrs
        .iter()
        .find(|(k, _)| k.local == "id")?
        .1
        .parse()
        .ok()
}
pub(super) fn revisions(bytes: &[u8]) -> Result<BTreeSet<u32>> {
    let mut ids = BTreeSet::new();
    visit(&document(bytes)?.root, |n| ids.extend(revision(n)));
    Ok(ids)
}
pub(super) fn annotate(bytes: &[u8], blocks: &mut [rm::ReadBackBlock]) -> Result<bool> {
    let doc = document(bytes)?;
    let mut count = 0;
    let mut comments = false;
    visit(&doc.root, |n| {
        count += usize::from(n.name.local == "p");
        comments |= n.name.local == "commentRangeStart" || n.name.local == "commentReference";
    });
    if count != blocks.len() {
        return Ok(comments);
    }
    let mut iter = blocks.iter_mut();
    visit(&doc.root, |n| {
        if n.name.local == "p"
            && let Some(block) = iter.next()
        {
            block.para_id = n
                .attrs
                .iter()
                .find(|(k, _)| k.local == "paraId")
                .and_then(|(_, v)| u32::from_str_radix(v, 16).ok())
                .and_then(|id| rm::ParaId::new(id).ok());
            visit(n, |c| block.revision_ids.extend(revision(c)));
        }
    });
    Ok(comments)
}
