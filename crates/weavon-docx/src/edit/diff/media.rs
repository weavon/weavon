use std::collections::{BTreeMap, HashMap};

use weavon_archive::media::{hashed_media_path, mime_from_extension};
use weavon_archive::opc::{parse_relationships, rels_part_for, resolve_target};
use weavon_archive::xml::{XmlOptions, escape_xml_attr, parse};
use weavon_archive::zip::ArchiveLimits;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::{Package, PartKind, xml_limits};
use super::super::output::{Budget, Sink, concat_parts, push_parts, push_u64};
use super::super::publish::PartEdit;
use super::inspect::HyperlinkTarget;

const CONTENT_TYPES: &str = "[Content_Types].xml";
const RELATIONSHIPS_URI: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const IMAGE_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
const HYPERLINK_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

pub(super) struct MediaBinder {
    limits: ArchiveLimits,
    existing_by_digest: HashMap<Sha256Digest, String>,
    added_media: Vec<(String, Vec<u8>)>,
    part_rels: BTreeMap<String, PartRelsState>,
    added_extensions: Vec<(String, String)>,
    added_overrides: Vec<(String, String)>,
    existing_content_types: Option<Vec<u8>>,
}

struct PartRelsState {
    rels_path: String,
    part_dir: String,
    source_bytes: Option<Vec<u8>>,
    used_ids: Vec<String>,
    by_target: HashMap<String, String>,
    by_hyperlink: HashMap<(bool, String), String>,
    added_xml: Vec<String>,
    next_id: u64,
}

impl MediaBinder {
    pub(super) fn new(old_pkg: &mut Package<'_>, limits: ArchiveLimits) -> EditResult<Self> {
        let mut existing_by_digest = HashMap::new();
        for name in old_pkg.entry_names() {
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("word/media/")
                && let Some(bytes) = old_pkg.read_entry(&name)?
            {
                existing_by_digest.insert(Sha256Digest::of(&bytes), name);
            }
        }
        let existing_content_types = old_pkg.read_entry(CONTENT_TYPES)?;
        Ok(Self {
            limits,
            existing_by_digest,
            added_media: Vec::new(),
            part_rels: BTreeMap::new(),
            added_extensions: Vec::new(),
            added_overrides: Vec::new(),
            existing_content_types,
        })
    }

    fn ensure_rels(
        &mut self,
        old_pkg: &mut Package<'_>,
        part_path: &str,
    ) -> EditResult<&mut PartRelsState> {
        if !self.part_rels.contains_key(part_path) {
            let rels_path = rels_part_for(part_path);
            let source_bytes = old_pkg.read_entry(&rels_path)?;
            let mut used_ids = Vec::new();
            let mut by_target = HashMap::new();
            let mut by_hyperlink = HashMap::new();
            if let Some(bytes) = &source_bytes {
                let text = std::str::from_utf8(bytes).map_err(|e| {
                    DocxEditError::malformed(&rels_path, e.valid_up_to(), "not UTF-8")
                })?;
                let doc = parse(text, &xml_limits(self.limits), XmlOptions::default())
                    .map_err(|e| DocxEditError::malformed(&rels_path, 0, &e.to_string()))?;
                for rel in parse_relationships(&doc) {
                    used_ids.push(rel.id.to_string());
                    if !rel.external
                        && rel.kind.ends_with("/image")
                        && let Some(resolved) = resolve_target(part_path, &rel.target)
                    {
                        by_target.insert(resolved, rel.id.to_string());
                    } else if rel.kind.ends_with("/hyperlink") {
                        let key_target = if rel.external {
                            rel.target.to_string()
                        } else {
                            resolve_target(part_path, &rel.target)
                                .unwrap_or_else(|| rel.target.to_string())
                        };
                        by_hyperlink.insert((rel.external, key_target), rel.id.to_string());
                    }
                }
            }
            let part_dir = part_path
                .rsplit_once('/')
                .map_or("", |(dir, _)| dir)
                .to_owned();
            self.part_rels.insert(
                part_path.to_owned(),
                PartRelsState {
                    rels_path,
                    part_dir,
                    source_bytes,
                    used_ids,
                    by_target,
                    by_hyperlink,
                    added_xml: Vec::new(),
                    next_id: 1,
                },
            );
        }
        self.part_rels
            .get_mut(part_path)
            .ok_or_else(|| DocxEditError::verify_box(Some(part_path), "missing rels state"))
    }

    pub(super) fn bind_hyperlink(
        &mut self,
        old_pkg: &mut Package<'_>,
        part_path: &str,
        target: &HyperlinkTarget,
    ) -> EditResult<Option<String>> {
        let Some(ref target_str) = target.target else {
            return Ok(None);
        };
        let state = self.ensure_rels(old_pkg, part_path)?;
        let key = (target.external, target_str.clone());
        if let Some(existing) = state.by_hyperlink.get(&key) {
            return Ok(Some(existing.clone()));
        }
        let rid = next_rel_id(state);
        let written_target = if target.external {
            target_str.clone()
        } else {
            relative_target(&state.part_dir, target_str)
        };
        let mut entry = String::new();
        push_parts(
            &mut entry,
            &[
                "<Relationship Id=\"",
                &rid,
                "\" Type=\"",
                HYPERLINK_REL_TYPE,
                "\" Target=\"",
            ],
        );
        escape_xml_attr(&written_target, &mut entry);
        if target.external {
            entry.push_str("\" TargetMode=\"External\"/>");
        } else {
            entry.push_str("\"/>");
        }
        state.by_hyperlink.insert(key, rid.clone());
        state.added_xml.push(entry);
        Ok(Some(rid))
    }

    pub(super) fn bind_part_rel(
        &mut self,
        old_pkg: &mut Package<'_>,
        part_path: &str,
        rel_type: &str,
        dest_part: &str,
    ) -> EditResult<String> {
        let state = self.ensure_rels(old_pkg, part_path)?;
        let rid = next_rel_id(state);
        let relative = relative_target(&state.part_dir, dest_part);
        let entry = concat_parts(&[
            "<Relationship Id=\"",
            &rid,
            "\" Type=\"",
            rel_type,
            "\" Target=\"",
            &relative,
            "\"/>",
        ]);
        state.added_xml.push(entry);
        Ok(rid)
    }

    pub(super) fn add_content_type_override(&mut self, part_name: &str, content_type: &str) {
        if !self
            .added_overrides
            .iter()
            .any(|(p, _)| p.eq_ignore_ascii_case(part_name))
        {
            self.added_overrides
                .push((part_name.to_owned(), content_type.to_owned()));
        }
    }

    pub(super) fn bind_image(
        &mut self,
        old_pkg: &mut Package<'_>,
        new_pkg: &mut Package<'_>,
        part_path: &str,
        new_target_path: &str,
        digest: Sha256Digest,
    ) -> EditResult<String> {
        let target_in_old = if let Some(existing) = self.existing_by_digest.get(&digest) {
            existing.clone()
        } else {
            let bytes = new_pkg
                .read_entry(new_target_path)?
                .ok_or_else(|| DocxEditError::missing_part(new_target_path))?;
            let hashed = hashed_media_path(new_target_path, &bytes);
            let name = hashed.rsplit('/').next().unwrap_or(hashed.as_str());
            let mut dest = concat_parts(&["word/media/", name]);
            let mut suffix = 1u64;
            while old_pkg.has_entry(&dest) || self.added_media.iter().any(|(p, _)| p == &dest) {
                let mut candidate = String::from("word/media/img_");
                push_u64(&mut candidate, suffix);
                if let Some((_, ext)) = name.rsplit_once('.') {
                    candidate.push('.');
                    candidate.push_str(ext);
                }
                dest = candidate;
                suffix += 1;
            }
            if let Some((_, ext)) = dest.rsplit_once('.') {
                let ext_lower = ext.to_ascii_lowercase();
                if let Some(mime) = mime_from_extension(&dest)
                    && !self.added_extensions.iter().any(|(e, _)| e == &ext_lower)
                {
                    self.added_extensions.push((ext_lower, mime.to_owned()));
                }
            }
            self.existing_by_digest.insert(digest, dest.clone());
            self.added_media.push((dest.clone(), bytes));
            dest
        };

        let state = self.ensure_rels(old_pkg, part_path)?;
        if let Some(existing_rid) = state.by_target.get(&target_in_old) {
            return Ok(existing_rid.clone());
        }
        let rid = next_rel_id(state);
        let relative = relative_target(&state.part_dir, &target_in_old);
        let entry = concat_parts(&[
            "<Relationship Id=\"",
            &rid,
            "\" Type=\"",
            IMAGE_REL_TYPE,
            "\" Target=\"",
            &relative,
            "\"/>",
        ]);
        state.by_target.insert(target_in_old, rid.clone());
        state.added_xml.push(entry);
        Ok(rid)
    }

    pub(super) fn into_edits<'p>(self, budget: &mut Budget) -> EditResult<Vec<PartEdit<'p>>> {
        let mut edits = Vec::new();
        for (path, bytes) in self.added_media {
            let mut out = budget.part(&path, &[]);
            out.push(&bytes)?;
            let bytes = out.into_bytes();
            edits.push(PartEdit {
                path,
                kind: PartKind::Binary,
                source_bytes: None,
                base: &[],
                bytes,
                origins: Vec::new(),
            });
        }
        for (_, state) in self.part_rels {
            if state.added_xml.is_empty() {
                continue;
            }
            let joined = state.added_xml.concat();
            let (source_bytes, bytes) = match state.source_bytes {
                Some(ref orig) => {
                    let text = std::str::from_utf8(orig).map_err(|e| {
                        DocxEditError::malformed(&state.rels_path, e.valid_up_to(), "not UTF-8")
                    })?;
                    let updated = insert_before_root_close(&state.rels_path, text, &joined)?;
                    (Some(()), updated.into_bytes())
                }
                None => {
                    let xml = concat_parts(&[
                        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
                        "<Relationships xmlns=\"",
                        RELATIONSHIPS_URI,
                        "\">",
                        &joined,
                        "</Relationships>",
                    ]);
                    (None, xml.into_bytes())
                }
            };
            let mut out = budget.part(&state.rels_path, &[]);
            out.push(&bytes)?;
            let bytes = out.into_bytes();
            edits.push(PartEdit {
                path: state.rels_path,
                kind: PartKind::Other,
                source_bytes: source_bytes.map(|()| &[][..]),
                base: &[],
                bytes,
                origins: Vec::new(),
            });
        }
        if (!self.added_extensions.is_empty() || !self.added_overrides.is_empty())
            && let Some(ct_bytes) = self.existing_content_types
        {
            let text = std::str::from_utf8(&ct_bytes).map_err(|e| {
                DocxEditError::malformed(CONTENT_TYPES, e.valid_up_to(), "not UTF-8")
            })?;
            let lower = text.to_ascii_lowercase();
            let mut inserts = String::new();
            for (ext, mime) in &self.added_extensions {
                let needle1 = concat_parts(&["extension=\"", ext, "\""]);
                let needle2 = concat_parts(&["extension='", ext, "'"]);
                if !lower.contains(&needle1) && !lower.contains(&needle2) {
                    inserts.push_str(&concat_parts(&[
                        "<Default Extension=\"",
                        ext,
                        "\" ContentType=\"",
                        mime,
                        "\"/>",
                    ]));
                }
            }
            for (part_name, mime) in &self.added_overrides {
                let part_lower = part_name.to_ascii_lowercase();
                let needle1 = concat_parts(&["partname=\"", &part_lower, "\""]);
                let needle2 = concat_parts(&["partname='", &part_lower, "'"]);
                if !lower.contains(&needle1) && !lower.contains(&needle2) {
                    inserts.push_str(&concat_parts(&[
                        "<Override PartName=\"",
                        part_name,
                        "\" ContentType=\"",
                        mime,
                        "\"/>",
                    ]));
                }
            }
            if !inserts.is_empty() {
                let updated = insert_before_root_close(CONTENT_TYPES, text, &inserts)?;
                let mut out = budget.part(CONTENT_TYPES, &[]);
                out.push(updated.as_bytes())?;
                edits.push(PartEdit {
                    path: CONTENT_TYPES.to_owned(),
                    kind: PartKind::Other,
                    source_bytes: Some(&[]),
                    base: &[],
                    bytes: out.into_bytes(),
                    origins: Vec::new(),
                });
            }
        }
        Ok(edits)
    }
}

fn next_rel_id(state: &mut PartRelsState) -> String {
    loop {
        let mut candidate = String::from("rIdDiff");
        push_u64(&mut candidate, state.next_id);
        state.next_id += 1;
        if !state.used_ids.contains(&candidate) {
            state.used_ids.push(candidate.clone());
            return candidate;
        }
    }
}

fn relative_target(part_dir: &str, dest: &str) -> String {
    if part_dir.is_empty() {
        return dest.to_owned();
    }
    let prefix = concat_parts(&[part_dir, "/"]);
    if let Some(rest) = dest.strip_prefix(&prefix) {
        rest.to_owned()
    } else {
        concat_parts(&["/", dest])
    }
}

pub(super) fn insert_before_root_close(path: &str, text: &str, insert: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(text.as_bytes());
    let mut root_end_start = None;
    let mut root_empty_slash = None;
    let mut root_name: Option<String> = None;
    let mut depth = 0usize;
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
        let end = scanner.position();
        let body = text.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    root_name = Some(qname.to_owned());
                }
                depth += 1;
            }
            Kind::Empty => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    root_name = Some(qname.to_owned());
                    root_empty_slash = Some(end.saturating_sub(2));
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    root_end_start = Some(start);
                }
            }
            _ => {}
        }
    }
    if let Some(at) = root_end_start {
        let mut out = String::with_capacity(text.len() + insert.len());
        out.push_str(text.get(..at).unwrap_or_default());
        out.push_str(insert);
        out.push_str(text.get(at..).unwrap_or_default());
        Ok(out)
    } else if let (Some(slash), Some(name)) = (root_empty_slash, root_name) {
        let mut out = String::with_capacity(text.len() + insert.len() + name.len() + 4);
        out.push_str(text.get(..slash).unwrap_or_default());
        out.push('>');
        out.push_str(insert);
        out.push_str("</");
        out.push_str(&name);
        out.push('>');
        out.push_str(text.get(slash + 2..).unwrap_or_default());
        Ok(out)
    } else {
        Err(DocxEditError::malformed(path, 0, "missing root element"))
    }
}
