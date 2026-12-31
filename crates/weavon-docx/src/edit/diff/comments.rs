use std::collections::BTreeMap;

use weavon_archive::xml::escape_xml_attr;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Attributes, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::{FreshIds, Package, PartKind, index_part};
use super::super::output::{Budget, Sink, concat_parts, push_parts, push_u64};
use super::super::publish::{Origin, PartEdit};
use super::super::scan::{STRICT_WORD_URI, WORD_URI};
use super::inspect::{find_attr, local};
use super::media::{MediaBinder, insert_before_root_close};
use super::numbering::rewrite_first_attr;

const COMMENTS_PART: &str = "word/comments.xml";

pub(super) struct CommentBinder {
    part_path: String,
    new_comments: BTreeMap<String, String>,
    new_digests: BTreeMap<String, Sha256Digest>,
    old_digests: BTreeMap<String, Sha256Digest>,
    added_xml: Vec<String>,
    new_bindings: Vec<(String, String)>,
}

impl CommentBinder {
    pub(super) fn load(old_pkg: &mut Package<'_>, new_pkg: &mut Package<'_>) -> EditResult<Self> {
        let part_path = old_pkg
            .parts
            .iter()
            .find(|p| p.kind == PartKind::Comments)
            .map(|p| p.path.clone())
            .unwrap_or_else(|| COMMENTS_PART.to_owned());
        let old_entries = parse_comments_part_with_bindings(old_pkg, &part_path)?.entries;
        let parsed_new = parse_comments_part_with_bindings(new_pkg, &part_path)?;
        let new_entries = parsed_new.entries;
        let new_bindings = parsed_new.bindings;
        let old_digests = old_entries
            .into_iter()
            .map(|(id, xml)| (id, comment_content_digest(&xml)))
            .collect();
        let new_digests = new_entries
            .iter()
            .map(|(id, xml)| (id.clone(), comment_content_digest(xml)))
            .collect();
        Ok(Self {
            part_path,
            new_comments: new_entries,
            new_digests,
            old_digests,
            added_xml: Vec::new(),
            new_bindings,
        })
    }

    pub(super) fn old_digest(&self, id: &str) -> Option<Sha256Digest> {
        self.old_digests.get(id).copied()
    }

    pub(super) fn new_digest(&self, id: &str) -> Option<Sha256Digest> {
        self.new_digests.get(id).copied()
    }

    pub(super) fn bind_comment(
        &mut self,
        old_pkg: &Package<'_>,
        new_comment_id: &str,
        ids: &mut FreshIds,
        part_path: &str,
    ) -> EditResult<u32> {
        let Some(raw) = self.new_comments.get(new_comment_id) else {
            return Err(DocxEditError::verify_owned(
                Some(part_path),
                concat_parts(&[
                    "Cannot patch Word comparison: comment ",
                    new_comment_id,
                    " is missing from comments part",
                ]),
            ));
        };
        let fresh = ids.take()?;
        let mut id_str = String::new();
        push_u64(&mut id_str, u64::from(fresh));
        let rewritten = rewrite_first_attr(raw, "id", &id_str)?;
        let old_bindings: Vec<(&str, &str)> = old_pkg
            .parts
            .iter()
            .find(|p| p.kind == PartKind::Comments)
            .map(|p| p.tree.root_bindings())
            .unwrap_or_default();
        let new_bind_refs: Vec<(&str, &str)> = self
            .new_bindings
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let carried =
            carry_missing_namespaces(&self.part_path, &rewritten, &new_bind_refs, &old_bindings)?;
        self.added_xml.push(carried);
        Ok(fresh)
    }

    pub(super) fn prepare_rels(
        &self,
        old_pkg: &mut Package<'_>,
        media: &mut MediaBinder,
    ) -> EditResult<()> {
        if self.added_xml.is_empty()
            || old_pkg
                .parts
                .iter()
                .any(|p| p.path.eq_ignore_ascii_case(&self.part_path))
        {
            return Ok(());
        }
        let strict = old_pkg.main_part()?.tree.strict;
        let main_path = old_pkg.main_part()?.path.clone();
        let rel_type = if strict {
            crate::cold::get(crate::cold::REL_COMMENTS_STRICT)
        } else {
            crate::cold::get(crate::cold::REL_COMMENTS)
        };
        media.bind_part_rel(old_pkg, &main_path, rel_type, &self.part_path)?;
        media.add_content_type_override(
            &concat_parts(&["/", &self.part_path]),
            crate::cold::get(crate::cold::MIME_COMMENTS),
        );
        Ok(())
    }

    pub(super) fn apply_to_edits<'p>(
        self,
        old_pkg: &'p Package<'_>,
        edits: &mut Vec<PartEdit<'p>>,
        budget: &mut Budget,
    ) -> EditResult<()> {
        if self.added_xml.is_empty() {
            return Ok(());
        }
        let joined = self.added_xml.concat();
        let source_id = old_pkg.index.revision.source_id.clone();
        if let Some(existing) = edits
            .iter_mut()
            .find(|edit| edit.path.eq_ignore_ascii_case(&self.part_path))
        {
            let text = std::str::from_utf8(&existing.bytes).map_err(|e| {
                DocxEditError::malformed(&existing.path, e.valid_up_to(), "not UTF-8")
            })?;
            let updated = insert_before_root_close(&existing.path, text, &joined)?;
            let updated_bytes = updated.into_bytes();
            let (_, paras) = index_part(
                &source_id,
                &existing.path,
                PartKind::Comments,
                &updated_bytes,
            )?;
            let old_len = existing.origins.len();
            for p in paras.get(old_len..).unwrap_or_default() {
                existing.origins.push(Origin {
                    source_paragraph: None,
                    text_sha256: p.text_sha256,
                });
            }
            existing.bytes = updated_bytes;
            return Ok(());
        }

        let existing_idx = old_pkg
            .parts
            .iter()
            .position(|p| p.path.eq_ignore_ascii_case(&self.part_path));
        if let Some(part_idx) = existing_idx {
            let part = &old_pkg.parts[part_idx];
            let path = part.path.clone();
            let text = std::str::from_utf8(&part.bytes)
                .map_err(|e| DocxEditError::malformed(&path, e.valid_up_to(), "not UTF-8"))?;
            let updated = insert_before_root_close(&path, text, &joined)?;
            let updated_bytes = updated.into_bytes();
            let (_, paras) = index_part(&source_id, &path, PartKind::Comments, &updated_bytes)?;
            let base = old_pkg.paragraphs(part);
            let mut origins: Vec<Origin> = base
                .iter()
                .enumerate()
                .map(|(at, p)| Origin {
                    source_paragraph: Some(at),
                    text_sha256: p.text_sha256,
                })
                .collect();
            for p in paras.get(base.len()..).unwrap_or_default() {
                origins.push(Origin {
                    source_paragraph: None,
                    text_sha256: p.text_sha256,
                });
            }
            let mut out = budget.part(&path, &part.bytes);
            out.push(&updated_bytes)?;
            let bytes = out.into_bytes();
            edits.push(PartEdit {
                path,
                kind: PartKind::Comments,
                source_bytes: Some(&part.bytes),
                base,
                bytes,
                origins,
            });
        } else {
            let strict = old_pkg.main_part()?.tree.strict;
            let w_uri = if strict { STRICT_WORD_URI } else { WORD_URI };
            let xml = concat_parts(&[
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
                "<w:comments xmlns:w=\"",
                w_uri,
                "\">",
                &joined,
                "</w:comments>",
            ]);
            let raw_bytes = xml.into_bytes();
            let (_, paras) =
                index_part(&source_id, &self.part_path, PartKind::Comments, &raw_bytes)?;
            let origins = paras
                .iter()
                .map(|p| Origin {
                    source_paragraph: None,
                    text_sha256: p.text_sha256,
                })
                .collect();
            let mut out = budget.part(&self.part_path, &[]);
            out.push(&raw_bytes)?;
            let bytes = out.into_bytes();
            edits.push(PartEdit {
                path: self.part_path,
                kind: PartKind::Comments,
                source_bytes: None,
                base: &[],
                bytes,
                origins,
            });
        }
        Ok(())
    }
}

struct ParsedComments {
    entries: BTreeMap<String, String>,
    bindings: Vec<(String, String)>,
}

fn parse_comments_part_with_bindings(
    pkg: &mut Package<'_>,
    fallback_path: &str,
) -> EditResult<ParsedComments> {
    let found = pkg
        .parts
        .iter()
        .find(|p| p.kind == PartKind::Comments)
        .map(|p| {
            (
                p.path.clone(),
                p.bytes.clone(),
                p.tree
                    .root_bindings()
                    .into_iter()
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect::<Vec<_>>(),
            )
        });
    let (path, bytes, bindings) = match found {
        Some(v) => v,
        None => match pkg.read_entry(fallback_path)? {
            Some(bytes) => (fallback_path.to_owned(), bytes, Vec::new()),
            None => {
                return Ok(ParsedComments {
                    entries: BTreeMap::new(),
                    bindings: Vec::new(),
                });
            }
        },
    };
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| DocxEditError::malformed(&path, e.valid_up_to(), "not UTF-8"))?;
    let mut map = BTreeMap::new();
    let mut scanner = Scanner::new(text.as_bytes());
    let mut depth = 0usize;
    let mut cur: Option<(usize, String)> = None;
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(&path, start, e.message()))?;
        let end = scanner.position();
        let body = text.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                if depth == 1
                    && local(qname) == "comment"
                    && let Some((id, _)) = find_attr(body, body_start, qname.len(), "id")
                {
                    if token.kind == Kind::Start {
                        cur = Some((start, id.to_owned()));
                    } else {
                        map.insert(id.to_owned(), text[start..end].to_owned());
                    }
                }
                if token.kind == Kind::Start {
                    depth += 1;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1
                    && let Some((c_start, id)) = cur.take()
                {
                    map.insert(id, text[c_start..end].to_owned());
                }
            }
            _ => {}
        }
    }
    Ok(ParsedComments {
        entries: map,
        bindings,
    })
}

fn comment_content_digest(xml: &str) -> Sha256Digest {
    let mut out = String::with_capacity(xml.len());
    let mut scanner = Scanner::new(xml.as_bytes());
    while let Ok(token) = scanner.read() {
        let body = xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                out.push('<');
                out.push_str(local(qname));
                let mut attrs = Attributes::new(body, qname.len());
                while let Ok(Some(attr)) = attrs.read() {
                    let al = local(attr.name);
                    if al == "id"
                        || al.starts_with("rsid")
                        || al == "paraId"
                        || al == "textId"
                        || attr.name == "xmlns"
                        || attr.name.starts_with("xmlns:")
                    {
                        continue;
                    }
                    out.push(' ');
                    out.push_str(al);
                    out.push('=');
                    out.push_str(attr.value);
                }
                out.push('>');
            }
            Kind::End => out.push_str("</>"),
            Kind::Text | Kind::Reference | Kind::CData => out.push_str(body),
            _ => {}
        }
    }
    Sha256Digest::of(out.as_bytes())
}

pub(super) fn carry_missing_namespaces(
    path: &str,
    xml: &str,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
) -> EditResult<String> {
    if new_bindings.is_empty() {
        return Ok(xml.to_owned());
    }
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut local_stack: Vec<Vec<String>> = Vec::new();
    let mut needed: Vec<(String, String)> = Vec::new();
    let mut root_insert_at: Option<usize> = None;

    fn resolve_in<'a>(bindings: &[(&str, &'a str)], prefix: &str) -> Option<&'a str> {
        bindings
            .iter()
            .rev()
            .find(|(p, _)| *p == prefix)
            .map(|(_, uri)| *uri)
    }

    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
        let body = xml.get(token.body.clone()).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                if root_insert_at.is_none() {
                    root_insert_at = Some(token.body.start + qname.len());
                }
                let mut declared_here = Vec::new();
                let mut used_here: Vec<&str> = Vec::new();
                if let Some((prefix, _)) = qname.split_once(':') {
                    used_here.push(prefix);
                }
                let mut attrs = Attributes::new(body, qname.len());
                while let Ok(Some(attr)) = attrs.read() {
                    if let Some(("xmlns", prefix)) = attr.name.split_once(':') {
                        declared_here.push(prefix.to_owned());
                    } else if attr.name != "xmlns"
                        && let Some((prefix, _)) = attr.name.split_once(':')
                        && prefix.as_bytes() != b"xml"
                    {
                        used_here.push(prefix);
                    }
                }
                local_stack.push(declared_here);
                for prefix in used_here {
                    let locally_declared = local_stack
                        .iter()
                        .any(|frame| frame.iter().any(|p| p == prefix));
                    if locally_declared || needed.iter().any(|(p, _)| p == prefix) {
                        continue;
                    }
                    if let Some(new_uri) = resolve_in(new_bindings, prefix)
                        && resolve_in(old_bindings, prefix) != Some(new_uri)
                    {
                        needed.push((prefix.to_owned(), new_uri.to_owned()));
                    }
                }
                if token.kind == Kind::Empty {
                    local_stack.pop();
                }
            }
            Kind::End => {
                local_stack.pop();
            }
            _ => {}
        }
    }

    if needed.is_empty() {
        return Ok(xml.to_owned());
    }
    let Some(at) = root_insert_at else {
        return Ok(xml.to_owned());
    };
    let mut decls = String::new();
    for (prefix, uri) in needed {
        push_parts(&mut decls, &[" xmlns:", &prefix, "=\""]);
        escape_xml_attr(&uri, &mut decls);
        decls.push('"');
    }
    Ok(concat_parts(&[
        xml.get(..at).unwrap_or_default(),
        &decls,
        xml.get(at..).unwrap_or_default(),
    ]))
}
