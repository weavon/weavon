use std::borrow::Cow;
use std::ops::Range;

use weavon_archive::opc::{Relationship, rels_part_for, resolve_target};
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Attributes, Scanner, Token};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::{Package, PartKind};
use super::super::output::{Budget, Sink};
use super::super::publish::PartEdit;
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
    pub(super) has_run_ws_elem: bool,
    pub(super) ws_digest: Sha256Digest,
}

impl ParaMeta {
    pub(super) fn same_images(&self, other: &Self) -> bool {
        self.images.len() == other.images.len()
            && self
                .images
                .iter()
                .zip(&other.images)
                .all(|(a, b)| a.digest == b.digest)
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
    rels: Vec<Relationship>,
}

impl RelLookup {
    pub(super) fn load(package: &mut Package<'_>, part_path: &str) -> EditResult<Self> {
        let rels = package
            .relationships(&rels_part_for(part_path))?
            .unwrap_or_default();
        Ok(Self { rels })
    }

    fn get(&self, id: &str) -> Option<&Relationship> {
        self.rels.iter().rev().find(|rel| rel.id == id)
    }

    pub(super) fn hyperlink_target(&self, part_path: &str, id: &str) -> Option<(String, bool)> {
        let rel = self.get(id)?;
        if rel.external {
            Some((rel.target.to_string(), true))
        } else {
            let resolved =
                resolve_target(part_path, &rel.target).unwrap_or_else(|| rel.target.to_string());
            Some((resolved, false))
        }
    }

    pub(super) fn internal_path(&self, part_path: &str, id: &str) -> Option<String> {
        let rel = self.get(id)?;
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
        let part = package.parts.get(part_idx).ok_or_else(|| {
            DocxEditError::verify_box(
                None,
                crate::cold::get(crate::cold::DIFF_MISSING_INDEXED_PART),
            )
        })?;
        (
            part.path.clone(),
            part.kind,
            part.bytes.clone(),
            part.tree.clone(),
        )
    };
    let rels = RelLookup::load(package, &path)?;
    let source = utf8_str(&bytes, &path)?;

    let mut node_to_para: Vec<Option<usize>> = vec![None; tree.nodes.len()];
    let mut para_nodes = Vec::new();
    for (node_idx, node) in tree.nodes.iter().enumerate() {
        if node.kind == NodeKind::Paragraph {
            let p_idx = para_nodes.len();
            node_to_para[node_idx] = Some(p_idx);
            para_nodes.push((node_idx, node));
        }
    }

    let mut media_digests: Vec<(String, Sha256Digest)> = Vec::new();
    let mut paragraphs = Vec::with_capacity(para_nodes.len());
    for (p_idx, (_, node)) in para_nodes.iter().enumerate() {
        let nested_in_para = node
            .enclosing_node
            .and_then(|enc| node_to_para.get(enc).copied().flatten());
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

    let (skeleton, containers) = build_containers(source, &path, kind, &mut paragraphs)?;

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
        out.push_str("</");
        out.push_str(loc);
        out.push('>');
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

#[inline(never)]
pub(super) fn read_token(scanner: &mut Scanner<'_>, path: &str) -> EditResult<Token> {
    let at = scanner.position();
    scanner
        .read()
        .map_err(|e| DocxEditError::malformed(path, at, e.message()))
}

#[inline(never)]
pub(super) fn utf8_str<'a>(bytes: &'a [u8], path: &str) -> EditResult<&'a str> {
    std::str::from_utf8(bytes).map_err(|e| {
        DocxEditError::malformed(
            path,
            e.valid_up_to(),
            crate::cold::get(crate::cold::VER_NOT_UTF8),
        )
    })
}

#[inline(never)]
pub(super) fn slice_utf8<'a>(
    bytes: &'a [u8],
    range: Range<usize>,
    path: &str,
) -> EditResult<&'a str> {
    utf8_str(bytes.get(range).unwrap_or_default(), path)
}

#[inline(never)]
pub(super) fn has_str(list: &[String], id: &str) -> bool {
    list.iter().any(|item| item == id)
}

#[inline(never)]
pub(super) fn add_unique_str(list: &mut Vec<String>, id: String) {
    if !has_str(list, &id) {
        list.push(id);
    }
}

#[inline(never)]
pub(super) fn kv_get<'a>(list: &'a [(String, String)], key: &str) -> Option<&'a str> {
    list.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[inline(never)]
pub(super) fn kv_set(list: &mut Vec<(String, String)>, key: String, val: String) {
    if let Some((_, slot)) = list.iter_mut().find(|(k, _)| *k == key) {
        *slot = val;
    } else {
        list.push((key, val));
    }
}

#[inline(never)]
pub(super) fn comment_id_attr(body: &str, body_start: usize, name_len: usize) -> Option<String> {
    find_attr(body, body_start, name_len, "id").map(|(v, _)| decode_xml_attr(v).into_owned())
}

#[inline(never)]
pub(super) fn splice_str(s: &str, range: Range<usize>, val: &str) -> String {
    super::super::output::concat_parts(&[
        s.get(..range.start).unwrap_or_default(),
        val,
        s.get(range.end..).unwrap_or_default(),
    ])
}

#[inline(never)]
pub(super) fn push_digest_hex(out: &mut String, digest: &Sha256Digest) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &b in digest.as_bytes() {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0xf)]));
    }
}

#[inline(never)]
pub(super) fn apply_str_edits(xml: &str, edits: Vec<(Range<usize>, String)>) -> String {
    if edits.is_empty() {
        return xml.to_owned();
    }
    let mut out = String::with_capacity(xml.len() + 16);
    let mut cursor = 0usize;
    for (range, val) in edits {
        if range.start >= cursor && range.end <= xml.len() {
            out.push_str(xml.get(cursor..range.start).unwrap_or_default());
            out.push_str(&val);
            cursor = range.end;
        }
    }
    out.push_str(xml.get(cursor..).unwrap_or_default());
    out
}

#[inline(never)]
pub(super) fn expand_empty_tag(xml: &str, slash: usize, name: &str, child: &str) -> String {
    super::super::output::concat_parts(&[
        xml.get(..slash).unwrap_or_default(),
        ">",
        child,
        "</",
        name,
        ">",
        xml.get(slash + 2..).unwrap_or_default(),
    ])
}

#[derive(Clone, Copy)]
pub(super) struct NsPair<'a>(
    pub(super) &'a [(&'a str, &'a str)],
    pub(super) &'a [(&'a str, &'a str)],
);

#[inline(never)]
pub(super) fn push_part_edit<'p>(
    edits: &mut Vec<PartEdit<'p>>,
    budget: &mut Budget,
    path: String,
    kind: PartKind,
    source_bytes: Option<&'p [u8]>,
    raw: &[u8],
) -> EditResult<()> {
    let bytes = {
        let mut out = budget.part(&path, &[]);
        out.push(raw)?;
        out.into_bytes()
    };
    edits.push(PartEdit {
        path,
        kind,
        source_bytes,
        base: &[],
        bytes,
        origins: Vec::new(),
    });
    Ok(())
}

#[cold]
#[inline(never)]
pub(super) fn patch_err_cold(path: &str, slot: usize) -> Box<DocxEditError> {
    patch_err_parts(path, &[crate::cold::get(slot)])
}

#[cold]
#[inline(never)]
pub(super) fn patch_err_parts(path: &str, parts: &[&str]) -> Box<DocxEditError> {
    let mut detail = String::from(crate::cold::get(crate::cold::DIFF_ERR_PREFIX));
    detail.push(' ');
    for part in parts {
        detail.push_str(part);
    }
    DocxEditError::verify_owned(Some(path), detail)
}
