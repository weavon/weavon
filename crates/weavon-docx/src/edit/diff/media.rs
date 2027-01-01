use weavon_archive::media::{hashed_media_path, mime_from_extension};
use weavon_archive::opc::{parse_relationships, rels_part_for, resolve_target};
use weavon_archive::xml::{XmlOptions, escape_xml_attr, parse};
use weavon_archive::zip::ArchiveLimits;
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::{Package, PartKind, xml_limits};
use super::super::output::{Budget, concat_parts, push_parts, push_u64};
use super::super::publish::PartEdit;
use super::inspect::{
    HyperlinkTarget, expand_empty_tag, kv_get, kv_set, push_part_edit, read_token, utf8_str,
};

const CONTENT_TYPES: &str = "[Content_Types].xml";

pub(super) struct MediaBinder {
    limits: ArchiveLimits,
    existing_by_digest: Vec<(Sha256Digest, String)>,
    added_media: Vec<(String, Vec<u8>)>,
    part_rels: Vec<(String, PartRelsState)>,
    added_extensions: Vec<(String, String)>,
    added_overrides: Vec<(String, String)>,
    existing_content_types: Option<Vec<u8>>,
}

struct PartRelsState {
    rels_path: String,
    part_dir: String,
    source_bytes: Option<Vec<u8>>,
    used_ids: Vec<String>,
    by_target: Vec<(String, String)>,
    by_hyperlink: Vec<(bool, String, String)>,
    added_xml: Vec<String>,
    next_id: u64,
}

impl MediaBinder {
    pub(super) fn new(old_pkg: &mut Package<'_>, limits: ArchiveLimits) -> EditResult<Self> {
        let mut existing_by_digest = Vec::new();
        for name in old_pkg.entry_names() {
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("word/media/")
                && let Some(bytes) = old_pkg.read_entry(&name)?
            {
                let digest = Sha256Digest::of(&bytes);
                if let Some((_, slot)) = existing_by_digest.iter_mut().find(|(d, _)| *d == digest) {
                    *slot = name;
                } else {
                    existing_by_digest.push((digest, name));
                }
            }
        }
        let existing_content_types = old_pkg.read_entry(CONTENT_TYPES)?;
        Ok(Self {
            limits,
            existing_by_digest,
            added_media: Vec::new(),
            part_rels: Vec::new(),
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
        if let Some(pos) = self.part_rels.iter().position(|(k, _)| k == part_path) {
            return Ok(&mut self.part_rels[pos].1);
        }
        let rels_path = rels_part_for(part_path);
        let source_bytes = old_pkg.read_entry(&rels_path)?;
        let mut used_ids = Vec::new();
        let mut by_target: Vec<(String, String)> = Vec::new();
        let mut by_hyperlink: Vec<(bool, String, String)> = Vec::new();
        if let Some(bytes) = &source_bytes {
            let text = utf8_str(bytes, &rels_path)?;
            let doc = parse(text, &xml_limits(self.limits), XmlOptions::default())
                .map_err(|e| DocxEditError::malformed(&rels_path, 0, &e.to_string()))?;
            for rel in parse_relationships(&doc) {
                used_ids.push(rel.id.to_string());
                if !rel.external
                    && rel.kind.ends_with("/image")
                    && let Some(resolved) = resolve_target(part_path, &rel.target)
                {
                    kv_set(&mut by_target, resolved, rel.id.to_string());
                } else if rel.kind.ends_with("/hyperlink") {
                    let key_target = if rel.external {
                        rel.target.to_string()
                    } else {
                        resolve_target(part_path, &rel.target)
                            .unwrap_or_else(|| rel.target.to_string())
                    };
                    if let Some((_, _, slot)) = by_hyperlink
                        .iter_mut()
                        .find(|(e, t, _)| *e == rel.external && *t == key_target)
                    {
                        *slot = rel.id.to_string();
                    } else {
                        by_hyperlink.push((rel.external, key_target, rel.id.to_string()));
                    }
                }
            }
        }
        let part_dir = part_path
            .rsplit_once('/')
            .map_or("", |(dir, _)| dir)
            .to_owned();
        let idx = self.part_rels.len();
        self.part_rels.push((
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
        ));
        Ok(&mut self.part_rels[idx].1)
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
        if let Some((_, _, existing)) = state
            .by_hyperlink
            .iter()
            .find(|(e, t, _)| *e == target.external && t == target_str)
        {
            return Ok(Some(existing.clone()));
        }
        let rid = next_rel_id(state);
        let written_target = if target.external {
            target_str.clone()
        } else {
            relative_target(&state.part_dir, target_str)
        };
        push_rel_xml(
            state,
            &rid,
            crate::cold::get(crate::cold::REL_HYPERLINK),
            &written_target,
            target.external,
        );
        state
            .by_hyperlink
            .push((target.external, target_str.clone(), rid.clone()));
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
        push_rel_xml(state, &rid, rel_type, &relative, false);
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
        let target_in_old = if let Some((_, existing)) =
            self.existing_by_digest.iter().find(|(d, _)| *d == digest)
        {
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
            self.existing_by_digest.push((digest, dest.clone()));
            self.added_media.push((dest.clone(), bytes));
            dest
        };

        let state = self.ensure_rels(old_pkg, part_path)?;
        if let Some(existing_rid) = kv_get(&state.by_target, &target_in_old) {
            return Ok(existing_rid.to_owned());
        }
        let rid = next_rel_id(state);
        let relative = relative_target(&state.part_dir, &target_in_old);
        push_rel_xml(
            state,
            &rid,
            crate::cold::get(crate::cold::REL_IMAGE),
            &relative,
            false,
        );
        state.by_target.push((target_in_old, rid.clone()));
        Ok(rid)
    }

    pub(super) fn into_edits<'p>(mut self, budget: &mut Budget) -> EditResult<Vec<PartEdit<'p>>> {
        let mut edits = Vec::new();
        for (path, bytes) in self.added_media {
            push_part_edit(&mut edits, budget, path, PartKind::Binary, None, &bytes)?;
        }
        self.part_rels.sort_cold_by(|a, b| a.0.cmp(&b.0));
        for (_, state) in self.part_rels {
            if state.added_xml.is_empty() {
                continue;
            }
            let joined = state.added_xml.concat();
            let (source_bytes, bytes) = match state.source_bytes {
                Some(ref orig) => {
                    let text = utf8_str(orig, &state.rels_path)?;
                    let updated = insert_before_root_close(&state.rels_path, text, &joined)?;
                    (Some(&[][..]), updated.into_bytes())
                }
                None => {
                    let xml = concat_parts(&[
                        crate::cold::get(crate::cold::XML_DECL_STANDALONE),
                        "<Relationships xmlns=\"",
                        crate::cold::get(crate::cold::REL_NS_PACKAGE),
                        "\">",
                        &joined,
                        "</Relationships>",
                    ]);
                    (None, xml.into_bytes())
                }
            };
            push_part_edit(
                &mut edits,
                budget,
                state.rels_path,
                PartKind::Other,
                source_bytes,
                &bytes,
            )?;
        }
        if (!self.added_extensions.is_empty() || !self.added_overrides.is_empty())
            && let Some(ct_bytes) = self.existing_content_types
        {
            let text = utf8_str(&ct_bytes, CONTENT_TYPES)?;
            let lower = text.to_ascii_lowercase();
            let mut inserts = String::new();
            for (tag, attr, attr_l, items) in [
                ("Default", "Extension", "extension", &self.added_extensions),
                ("Override", "PartName", "partname", &self.added_overrides),
            ] {
                for (val, mime) in items {
                    let val_l = val.to_ascii_lowercase();
                    if !lower.contains(&concat_parts(&[attr_l, "=\"", &val_l, "\""]))
                        && !lower.contains(&concat_parts(&[attr_l, "='", &val_l, "'"]))
                    {
                        push_parts(
                            &mut inserts,
                            &[
                                "<",
                                tag,
                                " ",
                                attr,
                                "=\"",
                                val,
                                "\" ContentType=\"",
                                mime,
                                "\"/>",
                            ],
                        );
                    }
                }
            }
            if !inserts.is_empty() {
                let updated = insert_before_root_close(CONTENT_TYPES, text, &inserts)?;
                push_part_edit(
                    &mut edits,
                    budget,
                    CONTENT_TYPES.to_owned(),
                    PartKind::Other,
                    Some(&[]),
                    updated.as_bytes(),
                )?;
            }
        }
        Ok(edits)
    }
}

#[inline(never)]
fn push_rel_xml(
    state: &mut PartRelsState,
    rid: &str,
    rel_type: &str,
    target: &str,
    external: bool,
) {
    let mut entry = String::new();
    push_parts(
        &mut entry,
        &[
            "<Relationship Id=\"",
            rid,
            "\" Type=\"",
            rel_type,
            "\" Target=\"",
        ],
    );
    escape_xml_attr(target, &mut entry);
    entry.push_str(if external {
        "\" TargetMode=\"External\"/>"
    } else {
        "\"/>"
    });
    state.added_xml.push(entry);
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
        let token = read_token(&mut scanner, path)?;
        let end = scanner.position();
        let body = text.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    root_name = Some(qname.to_owned());
                    if token.kind == Kind::Empty {
                        root_empty_slash = Some(end.saturating_sub(2));
                    }
                }
                if token.kind == Kind::Start {
                    depth += 1;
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
        Ok(concat_parts(&[
            text.get(..at).unwrap_or_default(),
            insert,
            text.get(at..).unwrap_or_default(),
        ]))
    } else if let (Some(slash), Some(name)) = (root_empty_slash, root_name) {
        Ok(expand_empty_tag(text, slash, &name, insert))
    } else {
        Err(DocxEditError::malformed(
            path,
            0,
            crate::cold::get(crate::cold::DIFF_MISSING_ROOT_ELEM),
        ))
    }
}
