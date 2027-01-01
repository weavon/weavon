use weavon_archive::opc::Relationship;
use weavon_archive::xml::{XmlBudget, XmlLimits};
use weavon_archive::zip::ArchiveWriter;
use weavon_ast::SortColdFn as _;

use crate::package::{P, R};

use super::super::reference::{TYPES, append_main_children};
use super::*;

pub(super) fn finish(
    mut reference: Reference,
    slides: &[String],
    doc: &Pandoc,
    stamp: i64,
    context: &Context,
) -> Result<Vec<u8>> {
    reference.prepare_notes_master();
    let next = if reference.imported {
        reference
            .main_rels
            .iter()
            .filter(|rel| rel_kind(rel, "slideMaster"))
            .filter_map(|rel| weavon_data::parse_usize(rel.id.strip_prefix("rId")?))
            .max()
            .and_then(|id| id.checked_add(1))
            .unwrap_or(1)
    } else {
        1
    };
    let mut trailing = Vec::new();
    let mut used = HashSet::new();
    for (index, rel) in reference.main_rels.iter().enumerate() {
        if reference.imported
            && (["presProps", "viewProps", "tableStyles"]
                .iter()
                .any(|kind| rel_kind(rel, kind))
                || rel_kind(rel, "theme"))
            && let Some(number) = rel
                .id
                .strip_prefix("rId")
                .and_then(weavon_data::parse_usize)
            && number >= next
        {
            trailing.push((index, number));
        } else {
            used.insert(rel.id.clone());
        }
    }
    let mut ids = RelIds { next, used };
    let mut slide_rels = Vec::new();
    if reference.imported {
        slide_rels.extend(
            slides
                .iter()
                .map(|path| ids.relationship("slide", relative_target(&reference.main_path, path))),
        );
    }
    let notes_xml = notes_master_xml(&mut reference, &mut ids, &mut slide_rels);
    let slide_xml = slide_id_list(&mut reference, slides, &mut ids, &slide_rels)?;
    if reference.imported {
        // Allocate the property IDs in numeric order and keep their XML order.
        trailing.sort_cold_by_key(|&(_, number)| number);
        for (index, _) in trailing {
            reference.main_rels[index].id = weavon_core::shared::text_owned(
                weavon_data::prefix_u64("rId", (ids.allocate()) as u64),
            );
        }
        slide_rels.append(&mut reference.main_rels);
        reference.main_rels = slide_rels;
    }
    let xml_budget = XmlBudget::new(XmlLimits::from_conversion_limits(
        &context.conversion_limits(),
    ));
    append_main_children(&mut reference, &slide_xml, &notes_xml, &xml_budget)?;
    let rels = super::super::reference::relationship_xml(&reference.main_rels);
    reference.parts.insert(
        weavon_archive::opc::rels_part_for(&reference.main_path),
        rels.into_bytes(),
    );
    properties::add(&mut reference, doc, stamp, slides.len());
    let root_rels = std::mem::take(&mut reference.root_rels);
    reference.add_rels("", &root_rels);
    let types = content_types_xml(&reference);
    reference
        .parts
        .insert("[Content_Types].xml".into(), types.into_bytes());
    let mut entries: Vec<(&str, &[u8])> = reference
        .parts
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .gather();
    entries.sort_cold_fn(|a, b| a.0.cmp(b.0));
    write_entries(&entries, stamp, context)
}

struct RelIds {
    next: usize,
    used: HashSet<weavon_ast::Text>,
}

impl RelIds {
    fn allocate(&mut self) -> usize {
        loop {
            let number = self.next;
            self.next = self.next.checked_add(1).unwrap_or(1);
            let candidate: weavon_ast::Text =
                weavon_core::shared::text_owned(weavon_data::prefix_u64("rId", (number) as u64));
            if self.used.insert(candidate) {
                return number;
            }
        }
    }

    fn relationship(&mut self, kind: &str, target: String) -> Relationship {
        relationship(self.allocate(), kind, target, false)
    }
}

fn notes_master_xml(
    reference: &mut Reference,
    ids: &mut RelIds,
    slide_rels: &mut Vec<Relationship>,
) -> String {
    let mut notes_xml = String::new();
    if !reference.notes_master.is_empty() {
        let id = if let Some(rel) = reference
            .main_rels
            .iter()
            .find(|rel| rel_kind(rel, "notesMaster"))
        {
            rel.id.clone()
        } else {
            let rel = ids.relationship(
                "notesMaster",
                relative_target(&reference.main_path, &reference.notes_master),
            );
            let id = rel.id.clone();
            if reference.imported {
                slide_rels.push(rel);
            } else {
                reference.main_rels.push(rel);
            }
            id
        };
        let id = attr(&id);
        weavon_data::push_slices(
            &mut notes_xml,
            &[
                "<p:notesMasterIdLst xmlns:p=\"",
                P,
                "\" xmlns:r=\"",
                R,
                "\"><p:notesMasterId r:id=\"",
                &id,
                "\" /></p:notesMasterIdLst>",
            ],
        );
    }
    notes_xml
}

fn slide_id_list(
    reference: &mut Reference,
    slides: &[String],
    ids: &mut RelIds,
    slide_rels: &[Relationship],
) -> Result<String> {
    let mut source_ids: HashMap<&str, u32> = HashMap::new();
    if let Some(list) = reference.main.root.child(P, "sldIdLst") {
        for (path, slide) in reference
            .source_slides
            .iter()
            .zip(list.children_ns(P, "sldId"))
        {
            if let Some(id) = slide
                .attr_unqualified("id")
                .and_then(weavon_data::parse_u32)
            {
                source_ids.insert(path, id);
            }
        }
    }
    let mut max_slide_id = source_ids.values().copied().fold(255, u32::max);
    let mut retained_ids = Vec::new();
    let mut slide_xml =
        weavon_data::concat5("<p:sldIdLst xmlns:p=\"", P, "\" xmlns:r=\"", R, "\">");
    for (index, path) in slides.iter().enumerate() {
        let rel = if let Some(rel) = slide_rels.get(index) {
            rel.clone()
        } else {
            ids.relationship("slide", relative_target(&reference.main_path, path))
        };
        let id = if let Some(&id) = source_ids.get(path.as_str()) {
            retained_ids.push(id);
            id
        } else {
            max_slide_id = max_slide_id
                .checked_add(1)
                .filter(|&id| id < (1 << 31))
                .ok_or_else(|| crate::app_err(cold!("PPTX slide ID limit exceeded")))?;
            max_slide_id
        };
        {
            weavon_data::push_wrap_u64(
                &mut slide_xml,
                "<p:sldId id=\"",
                u64::from(id),
                "\" r:id=\"",
            );
            slide_xml.push_str(&rel.id);
            slide_xml.push_str("\" />");
        }
        if !reference.imported {
            reference.main_rels.push(rel);
        }
    }
    slide_xml.push_str("</p:sldIdLst>");
    if !source_ids.is_empty() {
        retained_ids.sort_cold();
        super::super::reference::prune_section_slides(&mut reference.main.root, &retained_ids);
    }
    Ok(slide_xml)
}

fn content_types_xml(reference: &Reference) -> String {
    let mut types = weavon_data::concat4(
        super::super::reference::DECLARATION,
        "<Types xmlns=\"",
        TYPES,
        "\">",
    );
    let mut defaults: Vec<(&str, &str)> = if reference.imported && !reference.from_shadow {
        reference.pandoc_defaults()
    } else {
        reference
            .defaults
            .iter()
            .map(|(ext, mime)| (ext.as_str(), mime.as_str()))
            .gather()
    };
    let mut overrides: Vec<_> = reference.overrides.iter().gather();
    overrides.sort_cold_fn(|a, b| a.0.cmp(b.0));
    if !reference.imported || reference.from_shadow {
        defaults.sort_cold_fn(|a, b| a.0.cmp(b.0));
    }
    if reference.imported {
        if reference.from_shadow {
            defaults.sort_cold_by_key(|&(ext, _)| match ext {
                "xml" => 0,
                "rels" => 1,
                _ => 2,
            });
        }
        overrides.sort_cold_by_key(|(path, mime)| reference.manifest_order(path, mime));
    }
    for (ext, mime) in defaults {
        weavon_data::push_slices(
            &mut types,
            &[
                "<Default Extension=\"",
                &attr(ext),
                "\" ContentType=\"",
                &attr(mime),
                "\" />",
            ],
        );
    }
    for (part, mime) in overrides {
        weavon_data::push_slices(
            &mut types,
            &[
                "<Override PartName=\"/",
                &attr(part),
                "\" ContentType=\"",
                &attr(mime),
                "\" />",
            ],
        );
    }
    types.push_str("</Types>");
    types
}

pub(super) fn write_entries(
    entries: &[(&str, &[u8])],
    stamp: i64,
    context: &Context,
) -> Result<Vec<u8>> {
    if entries.len() > context.limits.max_archive_entries {
        return Err(crate::BoxError::from(crate::app_err(cold!(
            "PPTX exceeds the archive entry limit"
        ))));
    }
    let mut archive = ArchiveWriter::with_input_limit(output_limit(context));
    let error = |error| crate::app_err_fmt(format_args!("Could not write PPTX: {error}"));
    for &(name, bytes) in entries {
        archive
            .write_deflated_checked(name, bytes, Some(stamp), || context.check_deadline())?
            .map_err(error)?;
    }
    (archive.finish().map_err(error)).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use weavon_core::{CancelToken, Error};

    use super::*;

    #[test]
    fn deterministic_manifest_breaks_extension_and_part_ties() {
        let mut context = Context::pure();
        let mut first = None;
        for _ in 0..64 {
            let mut reference = Reference::load(&WriterOptions::default(), &mut context).unwrap();
            reference.imported = true;
            reference.from_shadow = true;
            reference.defaults.insert("png".into(), "image/png".into());
            reference
                .defaults
                .insert("jpeg".into(), "image/jpeg".into());
            for path in ["ppt/media/z.png", "ppt/media/a.png"] {
                reference.overrides.insert(path.into(), "image/png".into());
            }
            let xml = content_types_xml(&reference);
            let at = |name| xml.find(name).unwrap();
            assert!(at("Extension=\"jpeg\"") < at("Extension=\"png\""));
            assert!(at("/ppt/media/a.png") < at("/ppt/media/z.png"));
            let bytes = write_entries(
                &[("[Content_Types].xml", xml.as_bytes())],
                1_700_000_000,
                &context,
            )
            .unwrap();
            assert_eq!(first.get_or_insert_with(|| bytes.clone()), &bytes);
        }
    }

    #[test]
    fn a_cancel_stops_the_archive_in_the_zip_writer() {
        let slide: Vec<u8> = (0u32..)
            .flat_map(|n| format!("<a:t>{n}</a:t>").into_bytes())
            .take(5 << 19)
            .collect();
        let entries = [("ppt/slides/slide1.xml", slide.as_slice())];
        let mut expected = ArchiveWriter::new();
        expected
            .write_deflated_with_time(entries[0].0, &slide, Some(0))
            .unwrap();
        let mut context = Context::pure();
        let token = CancelToken::new();
        context.set_cancel_token(Some(token.clone()));
        let write = |context: &Context| write_entries(&entries, 0, context).map_err(Error::from);
        assert!(write(&context).unwrap() == expected.finish().unwrap());
        token.cancel();
        assert_eq!(write(&context).err(), Some(Error::Cancelled));
    }
}
