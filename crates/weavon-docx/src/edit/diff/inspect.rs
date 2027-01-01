use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use weavon_archive::opc::{Relationship, rels_part_for, resolve_target};
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Attributes};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::Package;
use super::super::scan::NodeKind;
use super::containers::build_containers;
use super::numbering::{EffectiveNum, NumberingIndex};
use super::scan_para::scan_paragraph;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SkeletonItem {
    Segment(usize),
    Table(Vec<Vec<usize>>),
    Entry { kind: String, id: String },
    Opaque(Sha256Digest),
}

#[derive(Debug, Clone)]
pub(super) struct StyleSig {
    pub(super) style: Option<String>,
    pub(super) num_id: Option<String>,
    pub(super) num_id_val_range: Option<Range<usize>>,
    pub(super) ilvl: Option<String>,
    pub(super) effective_num: EffectiveNum,
}

impl PartialEq for StyleSig {
    fn eq(&self, other: &Self) -> bool {
        self.style == other.style
            && self.ilvl == other.ilvl
            && self.effective_num == other.effective_num
    }
}

impl Eq for StyleSig {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HyperlinkTarget {
    pub(super) target: Option<String>,
    pub(super) external: bool,
    pub(super) anchor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HyperlinkSpan {
    pub(super) range: Range<usize>,
    pub(super) rid_val_range: Option<Range<usize>>,
    pub(super) target: HyperlinkTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParaImage {
    pub(super) run_range: Range<usize>,
    pub(super) embed_value_range: Range<usize>,
    pub(super) target_path: String,
    pub(super) digest: Sha256Digest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CommentRangeMeta {
    pub(super) id: String,
    pub(super) start_text: usize,
    pub(super) end_text: usize,
}

#[derive(Debug, Clone)]
pub(super) struct ParaMeta {
    pub(super) index: usize,
    pub(super) range: Range<usize>,
    pub(super) content: Range<usize>,
    pub(super) container: usize,
    pub(super) nested_in_para: Option<usize>,
    pub(super) style: StyleSig,
    pub(super) ppr_range: Option<Range<usize>>,
    pub(super) ppr_digest: Sha256Digest,
    pub(super) has_ppr_change: bool,
    pub(super) inline_digest: Sha256Digest,
    pub(super) inline_structure_digest: Sha256Digest,
    pub(super) has_sect_pr: bool,
    pub(super) field_ranges: Vec<Range<usize>>,
    pub(super) has_simple_field: bool,
    pub(super) has_complex_field: bool,
    pub(super) hyperlinks: Vec<HyperlinkSpan>,
    pub(super) images: Vec<ParaImage>,
    pub(super) comments: Vec<CommentRangeMeta>,
    pub(super) has_math: bool,
    pub(super) has_complex_drawing: bool,
    pub(super) has_ref_or_object: bool,
    pub(super) has_existing_revision: bool,
    pub(super) has_comment_range: bool,
    pub(super) has_raw_t_ws: bool,
}

impl ParaMeta {
    pub(super) fn image_digests(&self) -> Vec<Sha256Digest> {
        self.images.iter().map(|img| img.digest).collect()
    }
}

#[derive(Debug, Clone)]
pub(super) struct Container {
    pub(super) insert_before: usize,
    pub(super) paragraphs: Vec<usize>,
}

#[derive(Debug)]
pub(super) struct PartInspection {
    pub(super) skeleton: Vec<SkeletonItem>,
    pub(super) containers: Vec<Container>,
    pub(super) paragraphs: Vec<ParaMeta>,
}

pub(super) struct RelLookup {
    by_id: HashMap<String, Relationship>,
}

impl RelLookup {
    pub(super) fn load(package: &mut Package<'_>, part_path: &str) -> EditResult<Self> {
        let rels = package
            .relationships(&rels_part_for(part_path))?
            .unwrap_or_default();
        let mut by_id = HashMap::with_capacity(rels.len());
        for rel in rels {
            by_id.insert(rel.id.to_string(), rel);
        }
        Ok(Self { by_id })
    }

    pub(super) fn hyperlink_target(&self, part_path: &str, id: &str) -> Option<(String, bool)> {
        let rel = self.by_id.get(id)?;
        if rel.external {
            Some((rel.target.to_string(), true))
        } else {
            let resolved =
                resolve_target(part_path, &rel.target).unwrap_or_else(|| rel.target.to_string());
            Some((resolved, false))
        }
    }

    pub(super) fn internal_path(&self, part_path: &str, id: &str) -> Option<String> {
        let rel = self.by_id.get(id)?;
        (!rel.external)
            .then(|| resolve_target(part_path, &rel.target))
            .flatten()
    }
}

pub(super) fn inspect_part(
    package: &mut Package<'_>,
    part_idx: usize,
    numbering: &NumberingIndex,
) -> EditResult<PartInspection> {
    let (path, kind, bytes, tree) = {
        let part = package
            .parts
            .get(part_idx)
            .ok_or_else(|| DocxEditError::verify_box(None, "missing indexed part"))?;
        (
            part.path.clone(),
            part.kind,
            part.bytes.clone(),
            part.tree.clone(),
        )
    };
    let rels = RelLookup::load(package, &path)?;
    let source = std::str::from_utf8(&bytes)
        .map_err(|error| DocxEditError::malformed(&path, error.valid_up_to(), "not UTF-8"))?;

    let mut para_index_by_start: HashMap<usize, usize> = HashMap::new();
    let mut node_to_para: HashMap<usize, usize> = HashMap::new();
    let mut para_nodes = Vec::new();
    for (node_idx, node) in tree.nodes.iter().enumerate() {
        if node.kind == NodeKind::Paragraph {
            let p_idx = para_nodes.len();
            para_index_by_start.insert(node.range.start, p_idx);
            node_to_para.insert(node_idx, p_idx);
            para_nodes.push((node_idx, node));
        }
    }

    let mut media_digests: HashMap<String, Sha256Digest> = HashMap::new();
    let mut paragraphs = Vec::with_capacity(para_nodes.len());
    for (p_idx, (_, node)) in para_nodes.iter().enumerate() {
        let nested_in_para = node
            .enclosing_node
            .and_then(|enc| node_to_para.get(&enc).copied());
        let meta = scan_paragraph(
            source,
            &path,
            p_idx,
            node.range.clone(),
            node.content.clone(),
            nested_in_para,
            &rels,
            numbering,
            package,
            &mut media_digests,
        )?;
        paragraphs.push(meta);
    }

    let (skeleton, containers) =
        build_containers(source, &path, kind, &para_index_by_start, &mut paragraphs)?;

    Ok(PartInspection {
        skeleton,
        containers,
        paragraphs,
    })
}

pub(super) fn find_attr<'s>(
    body: &'s str,
    body_start: usize,
    name_len: usize,
    wanted_local: &str,
) -> Option<(&'s str, Range<usize>)> {
    let mut attributes = Attributes::new(body, name_len);
    while let Ok(Some(attribute)) = attributes.read() {
        if local(attribute.name) == wanted_local {
            let after_name = attribute.at + attribute.name.len();
            let quote = body.get(after_name..)?.find(['"', '\''])?;
            let val_start = body_start + after_name + quote + 1;
            return Some((
                attribute.value,
                val_start..val_start + attribute.value.len(),
            ));
        }
    }
    None
}

pub(super) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

pub(super) fn push_xml_ref(out: &mut String, name: &str) {
    if let Some(Ok(ch)) = xml_scan::predefined_or_char_reference(name) {
        out.push(ch);
    } else {
        out.push('&');
        out.push_str(name);
        out.push(';');
    }
}

pub(super) fn push_xml_attr_value(out: &mut String, raw: &str) {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                out.push(' ');
                i += if bytes.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
            }
            b'\n' | b'\t' => {
                out.push(' ');
                i += 1;
            }
            b'&' => {
                let rest = &bytes[i + 1..];
                let end = rest.iter().position(|&b| matches!(b, b';' | b'<' | b'&'));
                if let Some(semi) = end
                    && rest[semi] == b';'
                {
                    push_xml_ref(out, &raw[i + 1..i + 1 + semi]);
                    i += semi + 2;
                } else {
                    out.push('&');
                    i += 1;
                }
            }
            _ => {
                let start = i;
                while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n' | b'\t' | b'&') {
                    i += 1;
                }
                out.push_str(&raw[start..i]);
            }
        }
    }
}

pub(super) fn decode_xml_attr(raw: &str) -> Cow<'_, str> {
    if !raw
        .bytes()
        .any(|b| matches!(b, b'\r' | b'\n' | b'\t' | b'&'))
    {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    push_xml_attr_value(&mut out, raw);
    Cow::Owned(out)
}

#[inline(never)]
pub(super) fn append_std_tag(
    out: &mut String,
    loc: &str,
    body: &str,
    name_len: usize,
    is_start: bool,
) {
    append_canonical_tag(
        out,
        loc,
        body,
        name_len,
        &["paraId", "textId"],
        &["rsid"],
        is_start,
    );
}

#[inline(never)]
pub(super) fn append_canonical_tag(
    out: &mut String,
    loc: &str,
    body: &str,
    name_len: usize,
    skip_exact: &[&str],
    skip_prefixes: &[&str],
    is_start: bool,
) {
    out.push('<');
    out.push_str(loc);
    let mut attrs = Attributes::new(body, name_len);
    let mut pairs: Vec<(&str, Cow<'_, str>)> = Vec::new();
    while let Ok(Some(attr)) = attrs.read() {
        if attr.name == "xmlns" || attr.name.starts_with("xmlns:") {
            continue;
        }
        let al = local(attr.name);
        if al == "space" && attr.name == "xml:space" {
            continue;
        }
        if skip_exact.contains(&al) || skip_prefixes.iter().any(|p| al.starts_with(p)) {
            continue;
        }
        pairs.push((al, decode_xml_attr(attr.value)));
    }
    pairs.sort_cold();
    for (k, v) in pairs {
        out.push(' ');
        out.push_str(k);
        out.push('=');
        out.push_str(&v);
    }
    out.push('>');
    if !is_start {
        out.push_str("</>");
    }
}

#[inline(never)]
pub(super) fn parse_hyperlink_target(
    part_path: &str,
    body: &str,
    body_start: usize,
    name_len: usize,
    rels: &RelLookup,
) -> (Option<Range<usize>>, HyperlinkTarget) {
    let rid_found = find_attr(body, body_start, name_len, "id");
    let rid = rid_found.as_ref().map(|(v, _)| decode_xml_attr(v));
    let rid_val_range = rid_found.map(|(_, r)| r);
    let anchor = find_attr(body, body_start, name_len, "anchor")
        .map(|(v, _)| decode_xml_attr(v).into_owned());
    let (target, external) = rid
        .as_deref()
        .and_then(|id| rels.hyperlink_target(part_path, id))
        .map_or((None, false), |(t, ext)| (Some(t), ext));
    (
        rid_val_range,
        HyperlinkTarget {
            target,
            external,
            anchor,
        },
    )
}

#[inline(never)]
pub(super) fn append_hyperlink_target(out: &mut String, target: &HyperlinkTarget) {
    if let Some(t) = &target.target {
        out.push_str(if target.external { "ext:" } else { "int:" });
        out.push_str(t);
    }
    if let Some(a) = &target.anchor {
        out.push('#');
        out.push_str(a);
    }
}

#[cold]
#[inline(never)]
pub(super) fn patch_err(path: &str, detail: &str) -> Box<DocxEditError> {
    patch_err_parts(path, &[detail])
}

#[cold]
#[inline(never)]
pub(super) fn patch_err_parts(path: &str, parts: &[&str]) -> Box<DocxEditError> {
    let mut detail = String::from("Cannot patch Word comparison: ");
    for part in parts {
        detail.push_str(part);
    }
    DocxEditError::verify_owned(Some(path), detail)
}
