use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::HashMap;

use weavon_archive::media::{OCTET_STREAM, image_size_and_mime};
use weavon_archive::mime;
use weavon_archive::opc::{Relationship, media_name, rels_part_for, resolve_target};
use weavon_archive::xml::{XmlError, XmlLimits};
use weavon_archive::zip::ArchiveError;
use weavon_ast::{Attr, Block, Inline, Target, Text};
use weavon_core::{Error, MediaItem, Result, TrackChanges};

use super::blocks::is_caption_style;
use super::document::trim_all_block_edges;
use super::formatting::tokenize_plain_inlines;
use super::runs::RunAtom;
use super::{BodyItem, Converter, PartSource, map_read_error, optional_part};
use crate::ns::DocxNs;
use crate::xml::{
    CompactDoc, ElemId, ElemRef, FULL_PARSE_COST_PER_BYTE, KnownTag, MAX_INDEX, decode_owned_utf8,
    first_invalid_xml_char, parse_char_ref, prolog_has_doctype, swar_eq_mask,
};

const MAX_DENSE_RIDS: usize = 16_384;
const REL_EXTERNAL_BIT: u32 = 1 << 30;
const REL_DECODED_BIT: u32 = 1 << 31;
const REL_LEN_MASK: u32 = (1 << 30) - 1;
const REL_EMPTY: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct SpanRef {
    start: u32,
    len_and_src: u32,
}

impl SpanRef {
    #[inline(always)]
    fn from_source(start: usize, len: usize) -> Self {
        Self {
            start: start as u32,
            len_and_src: len as u32,
        }
    }

    #[inline(always)]
    fn from_decoded(start: usize, len: usize) -> Self {
        Self {
            start: start as u32,
            len_and_src: (len as u32) | REL_DECODED_BIT,
        }
    }

    #[inline]
    fn resolve<'a>(self, source: &'a str, decoded: &'a str) -> &'a str {
        let start = self.start as usize;
        let len = (self.len_and_src & REL_LEN_MASK) as usize;
        let buf = if (self.len_and_src & REL_DECODED_BIT) == 0 {
            source
        } else {
            decoded
        };
        buf.get(start..start + len).unwrap_or_default()
    }
}

#[derive(Clone, Copy)]
struct RelSpan {
    target_start: u32,
    target_meta: u32,
}

impl RelSpan {
    const EMPTY: Self = Self {
        target_start: REL_EMPTY,
        target_meta: 0,
    };

    #[inline(always)]
    fn new(target: SpanRef, external: bool) -> Self {
        Self {
            target_start: target.start,
            target_meta: target.len_and_src | if external { REL_EXTERNAL_BIT } else { 0 },
        }
    }

    #[inline(always)]
    fn is_present(self) -> bool {
        self.target_start != REL_EMPTY
    }

    #[inline]
    fn resolve<'a>(self, source: &'a str, decoded: &'a str) -> RelRef<'a> {
        let external = (self.target_meta & REL_EXTERNAL_BIT) != 0;
        let start = self.target_start as usize;
        let len = (self.target_meta & REL_LEN_MASK) as usize;
        let buf = if (self.target_meta & REL_DECODED_BIT) == 0 {
            source
        } else {
            decoded
        };
        RelRef {
            target: buf.get(start..start + len).unwrap_or_default(),
            external,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct RelRef<'a> {
    pub(super) target: &'a str,
    pub(super) external: bool,
}

/// Compact relationship index for an OPC `.rels` part, parsed directly from
/// UTF-8 XML bytes without constructing a DOM tree.
#[derive(Default)]
pub(super) struct RelsIndex {
    source: String,
    decoded: String,
    dense_rids: Vec<RelSpan>,
    sparse: HashMap<Text, RelSpan>,
    internal: Vec<(SpanRef, SpanRef, SpanRef)>,
}

impl RelsIndex {
    #[inline]
    pub(super) fn get(&self, rid: &str) -> Option<RelRef<'_>> {
        if !self.dense_rids.is_empty()
            && let Some(idx) = parse_dense_rid(rid)
            && let Some(&span) = self.dense_rids.get(idx)
            && span.is_present()
        {
            return Some(span.resolve(&self.source, &self.decoded));
        }
        self.sparse
            .get(rid)
            .map(|&span| span.resolve(&self.source, &self.decoded))
    }

    fn find_internal_target(&self, part: &str, suffix: &str) -> Option<String> {
        self.internal
            .iter()
            .find_map(|&(_, kind_span, target_span)| {
                let kind = kind_span.resolve(&self.source, &self.decoded);
                kind.ends_with(suffix).then(|| {
                    let target = target_span.resolve(&self.source, &self.decoded);
                    resolve_target(part, target)
                })?
            })
    }

    fn parse_bytes(bytes: Vec<u8>, limits: &XmlLimits) -> std::result::Result<Self, XmlError> {
        let (source, start_offset) = decode_owned_utf8(bytes)?;
        let content = &source[start_offset..];
        let fast = source.len() <= MAX_INDEX
            && first_invalid_xml_char(content).is_none()
            && !prolog_has_doctype(content)
            && content.len().saturating_mul(FULL_PARSE_COST_PER_BYTE) <= limits.remaining();
        let source = if fast {
            let size = source.len();
            match try_parse_rels_fast(source, start_offset, limits.max_attr_bytes) {
                Ok(index) => {
                    limits.commit(size);
                    return Ok(index);
                }
                Err(source) => source,
            }
        } else {
            source
        };
        CompactDoc::parse_owned(source, start_offset, limits).map(|doc| Self::from_doc(&doc))
    }

    fn from_doc(doc: &CompactDoc) -> Self {
        let root = doc.root();
        let mut out = Self::default();
        for el in root.elements() {
            if let Some(rel) = parse_relationship_el(el) {
                let target_span = push_decoded_span(&mut out.decoded, &rel.target);
                let entry = RelSpan::new(target_span, rel.external);
                let replaced = out.sparse.insert(rel.id.clone(), entry).is_some();
                if replaced {
                    let id_str = rel.id.as_str();
                    out.internal.retain(|&(prev_id, _, _)| {
                        prev_id.resolve(&out.source, &out.decoded) != id_str
                    });
                }
                if !rel.external {
                    let id_span = push_decoded_span(&mut out.decoded, &rel.id);
                    let kind_span = push_decoded_span(&mut out.decoded, &rel.kind);
                    out.internal.push((id_span, kind_span, target_span));
                }
            }
        }
        out
    }
}

#[inline(always)]
fn push_decoded_span(decoded: &mut String, s: &str) -> SpanRef {
    let start = decoded.len();
    decoded.push_str(s);
    SpanRef::from_decoded(start, s.len())
}

#[inline]
fn parse_dense_rid(rid: &str) -> Option<usize> {
    let digits = rid.as_bytes().strip_prefix(b"rId")?;
    if digits.is_empty() || digits.len() > 5 || (digits.len() > 1 && digits[0] == b'0') {
        return None;
    }
    let mut val = 0usize;
    for &b in digits {
        let d = b.wrapping_sub(b'0');
        if d > 9 {
            return None;
        }
        val = val * 10 + usize::from(d);
    }
    (val < MAX_DENSE_RIDS).then_some(val)
}

#[inline(always)]
fn rels_is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

#[inline]
fn rels_skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && rels_is_ws(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn decode_attr_entities(raw: &str, decoded: &mut String, max_attr_bytes: usize) -> Option<SpanRef> {
    let out_start = decoded.len();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut copy_start = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if i > copy_start {
                decoded.push_str(&raw[copy_start..i]);
            }
            let after = &raw[i + 1..];
            let semi = after.find(';')?;
            let name = &after[..semi];
            match name {
                "amp" => decoded.push('&'),
                "lt" => decoded.push('<'),
                "gt" => decoded.push('>'),
                "quot" => decoded.push('"'),
                "apos" => decoded.push('\''),
                _ if name.starts_with('#') => {
                    decoded.push(parse_char_ref(&name[1..])?);
                }
                _ => return None,
            }
            if decoded.len() - out_start > max_attr_bytes {
                return None;
            }
            i += semi + 2;
            copy_start = i;
        } else {
            i += 1;
        }
    }
    if copy_start < bytes.len() {
        decoded.push_str(&raw[copy_start..]);
    }
    let len = decoded.len() - out_start;
    if len > max_attr_bytes || decoded.len() > MAX_INDEX {
        return None;
    }
    Some(SpanRef::from_decoded(out_start, len))
}

fn try_parse_rels_fast(
    source: String,
    start_offset: usize,
    max_attr_bytes: usize,
) -> std::result::Result<RelsIndex, String> {
    let mut decoded = String::new();
    let mut dense_rids: Vec<RelSpan> = Vec::new();
    let mut sparse: HashMap<Text, RelSpan> = HashMap::new();
    let mut internal: Vec<(SpanRef, SpanRef, SpanRef)> = Vec::new();

    let ok = parse_rels_body(
        &source,
        start_offset,
        max_attr_bytes,
        &mut decoded,
        &mut dense_rids,
        &mut sparse,
        &mut internal,
    );
    if ok {
        Ok(RelsIndex {
            source,
            decoded,
            dense_rids,
            sparse,
            internal,
        })
    } else {
        Err(source)
    }
}

fn parse_rels_body(
    source: &str,
    start_offset: usize,
    max_attr_bytes: usize,
    decoded: &mut String,
    dense_rids: &mut Vec<RelSpan>,
    sparse: &mut HashMap<Text, RelSpan>,
    internal: &mut Vec<(SpanRef, SpanRef, SpanRef)>,
) -> bool {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut pos = start_offset;
    let max_dense_idx = (len / 32).clamp(64, MAX_DENSE_RIDS);

    // Skip leading whitespace and XML declaration / PIs.
    loop {
        pos = rels_skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' {
            return false;
        }
        if bytes[pos + 1] == b'?' {
            let Some(rel) = source[pos + 2..].find("?>") else {
                return false;
            };
            pos += 4 + rel;
            continue;
        }
        break;
    }

    // Parse root `<Relationships ...>` tag (unprefixed only; prefixed falls back).
    let root_start = pos + 1;
    let mut p = root_start;
    while p < len && !matches!(bytes[p], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>') {
        if bytes[p] == b':' || bytes[p] == b'<' {
            return false;
        }
        p += 1;
    }
    let root_name = &bytes[root_start..p];
    if root_name.is_empty() {
        return false;
    }
    // Validate root attributes (duplicate names and `max_attr_bytes`) up to `>` or `/>`.
    let mut root_empty = false;
    let mut root_attrs: [&[u8]; 8] = [b""; 8];
    let mut root_attr_count = 0usize;
    loop {
        p = rels_skip_ws(bytes, p);
        if p >= len {
            return false;
        }
        if bytes[p] == b'>' {
            p += 1;
            break;
        }
        if bytes[p] == b'/' {
            if p + 1 < len && bytes[p + 1] == b'>' {
                p += 2;
                root_empty = true;
                break;
            }
            return false;
        }
        let ks = p;
        while p < len
            && !matches!(
                bytes[p],
                b' ' | b'\t' | b'\r' | b'\n' | b'=' | b'/' | b'>' | b'<'
            )
        {
            p += 1;
        }
        if p == ks {
            return false;
        }
        let attr_name = &bytes[ks..p];
        if root_attrs[..root_attr_count].contains(&attr_name) || root_attr_count == root_attrs.len()
        {
            return false;
        }
        root_attrs[root_attr_count] = attr_name;
        root_attr_count += 1;
        p = rels_skip_ws(bytes, p);
        if p >= len || bytes[p] != b'=' {
            return false;
        }
        p = rels_skip_ws(bytes, p + 1);
        if p >= len || !matches!(bytes[p], b'"' | b'\'') {
            return false;
        }
        let quote = bytes[p];
        p += 1;
        let vs = p;
        while p < len && bytes[p] != quote {
            if bytes[p] == b'<' || bytes[p] == b'&' {
                return false;
            }
            p += 1;
        }
        if p >= len || p - vs > max_attr_bytes {
            return false;
        }
        p += 1;
    }
    if root_empty {
        return rels_skip_ws(bytes, p) == len;
    }

    pos = p;
    loop {
        pos = rels_skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' {
            return false;
        }
        if bytes[pos + 1] == b'/' {
            let close_start = pos + 2;
            let close_end = close_start + root_name.len();
            if close_end >= len || &bytes[close_start..close_end] != root_name {
                return false;
            }
            let after = rels_skip_ws(bytes, close_end);
            if after >= len || bytes[after] != b'>' {
                return false;
            }
            return rels_skip_ws(bytes, after + 1) == len;
        }
        if bytes[pos + 1] == b'!' || bytes[pos + 1] == b'?' {
            return false;
        }

        let name_start = pos + 1;
        let mut np = name_start;
        while np < len && !matches!(bytes[np], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>') {
            if bytes[np] == b'<' {
                return false;
            }
            np += 1;
        }
        let tag_name = &bytes[name_start..np];
        if tag_name.len() != 12
            || crate::xml::load_u64_slice(&tag_name[..8]) != u64::from_ne_bytes(*b"Relation")
            || crate::xml::load_u64_slice(&tag_name[4..12]) != u64::from_ne_bytes(*b"tionship")
        {
            return false;
        }

        let mut id_span: Option<SpanRef> = None;
        let mut kind_span: Option<SpanRef> = None;
        let mut target_span: Option<SpanRef> = None;
        let mut external = false;
        let mut seen_target_mode = false;
        let empty;

        pos = np;
        loop {
            pos = rels_skip_ws(bytes, pos);
            if pos >= len {
                return false;
            }
            let b = bytes[pos];
            if b == b'>' {
                pos += 1;
                empty = false;
                break;
            }
            if b == b'/' {
                if pos + 1 < len && bytes[pos + 1] == b'>' {
                    pos += 2;
                    empty = true;
                    break;
                }
                return false;
            }
            let ks = pos;
            while pos < len
                && !matches!(
                    bytes[pos],
                    b' ' | b'\t' | b'\r' | b'\n' | b'=' | b'/' | b'>' | b'<'
                )
            {
                pos += 1;
            }
            let ke = pos;
            if ke == ks {
                return false;
            }
            let key = &bytes[ks..ke];
            // Bail to full XML parser if `xmlns` or prefixed attributes appear on `<Relationship>`.
            if key.contains(&b':') || key == b"xmlns" {
                return false;
            }
            pos = rels_skip_ws(bytes, pos);
            if pos >= len || bytes[pos] != b'=' {
                return false;
            }
            pos = rels_skip_ws(bytes, pos + 1);
            if pos >= len {
                return false;
            }
            let quote = bytes[pos];
            if quote != b'"' && quote != b'\'' {
                return false;
            }
            pos += 1;
            let vs = pos;
            let mut has_amp = false;
            if len - pos >= 8 {
                let q_splat = u64::from_ne_bytes([quote; 8]);
                let (chunks, _) = bytes[pos..].as_chunks::<8>();
                for &chunk in chunks {
                    let w = u64::from_ne_bytes(chunk);
                    let m = swar_eq_mask(w, q_splat)
                        | swar_eq_mask(w, 0x2626_2626_2626_2626)
                        | swar_eq_mask(w, 0x3C3C_3C3C_3C3C_3C3C);
                    if m != 0 {
                        if cfg!(target_endian = "little") {
                            pos += (m.trailing_zeros() >> 3) as usize;
                        }
                        break;
                    }
                    pos += 8;
                }
            }
            while pos < len {
                let vb = bytes[pos];
                if vb <= b'<' {
                    if vb == quote {
                        break;
                    }
                    if vb == b'&' {
                        has_amp = true;
                    } else if vb == b'<' {
                        return false;
                    }
                }
                pos += 1;
            }
            if pos >= len {
                return false;
            }
            let ve = pos;
            pos += 1;

            let span = if !has_amp {
                let vlen = ve - vs;
                if vlen > max_attr_bytes {
                    return false;
                }
                SpanRef::from_source(vs, vlen)
            } else {
                let Some(sp) = decode_attr_entities(&source[vs..ve], decoded, max_attr_bytes)
                else {
                    return false;
                };
                sp
            };

            match key.len() {
                2 if key[0] == b'I' && key[1] == b'd' => {
                    if id_span.is_some() {
                        return false;
                    }
                    id_span = Some(span);
                }
                4 if key[0] == b'T' && key[1] == b'y' && key[2] == b'p' && key[3] == b'e' => {
                    if kind_span.is_some() {
                        return false;
                    }
                    kind_span = Some(span);
                }
                6 if key[0] == b'T'
                    && key[1] == b'a'
                    && key[2] == b'r'
                    && key[3] == b'g'
                    && key[4] == b'e'
                    && key[5] == b't' =>
                {
                    if target_span.is_some() {
                        return false;
                    }
                    target_span = Some(span);
                }
                10 if crate::xml::load_u64_slice(&key[..8]) == u64::from_ne_bytes(*b"TargetMo")
                    && key[8] == b'd'
                    && key[9] == b'e' =>
                {
                    if seen_target_mode {
                        return false;
                    }
                    seen_target_mode = true;
                    external = span
                        .resolve(source, decoded)
                        .eq_ignore_ascii_case("External");
                }
                _ => return false,
            }
        }

        if !empty {
            pos = rels_skip_ws(bytes, pos);
            const CLOSE: &[u8] = b"</Relationship";
            if pos + CLOSE.len() >= len || &bytes[pos..pos + CLOSE.len()] != CLOSE {
                return false;
            }
            pos = rels_skip_ws(bytes, pos + CLOSE.len());
            if pos >= len || bytes[pos] != b'>' {
                return false;
            }
            pos += 1;
        }

        if let (Some(id_sp), Some(kind_sp), Some(target_sp)) = (id_span, kind_span, target_span) {
            let entry = RelSpan::new(target_sp, external);
            let id_str = id_sp.resolve(source, decoded);
            let replaced = if let Some(idx) = parse_dense_rid(id_str)
                && idx < max_dense_idx
            {
                if idx >= dense_rids.len() {
                    dense_rids.resize(idx + 1, RelSpan::EMPTY);
                }
                let prev = dense_rids[idx];
                dense_rids[idx] = entry;
                prev.is_present()
            } else {
                sparse.insert(Text::from(id_str), entry).is_some()
            };
            if replaced {
                internal.retain(|&(prev_id, _, _)| prev_id.resolve(source, decoded) != id_str);
            }
            if !external {
                internal.push((id_sp, kind_sp, target_sp));
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum PartRels<'a> {
    Loaded(&'a RelsIndex),
    Lazy(&'a OnceCell<RelsIndex>),
}

impl<'a> PartRels<'a> {
    pub(super) fn get(
        self,
        rid: &str,
        part_path: &str,
        archive: &mut PartSource<'_>,
        context: &weavon_core::Context,
    ) -> Result<Option<RelRef<'a>>> {
        let rels = match self {
            Self::Loaded(rels) => rels,
            Self::Lazy(cell) => match cell.get() {
                Some(rels) => rels,
                None => {
                    let limits = XmlLimits::for_document(context);
                    let rels = load_part_rels(archive, part_path, &limits)?;
                    cell.get_or_init(|| rels)
                }
            },
        };
        Ok(rels.get(rid))
    }
}

fn parse_relationship_el(el: ElemRef<'_>) -> Option<Relationship> {
    if el.local() != "Relationship" {
        return None;
    }
    let mut id = None;
    let mut kind = None;
    let mut target = None;
    let mut external = false;
    for (name, val) in el.attrs_local() {
        match name {
            "Id" if id.is_none() => id = Some(val),
            "Type" if kind.is_none() => kind = Some(val),
            "Target" if target.is_none() => target = Some(val),
            "TargetMode" => external = val.eq_ignore_ascii_case("External"),
            _ => {}
        }
    }
    Some(Relationship {
        id: Text::from(id?),
        kind: Text::from(kind?),
        target: Text::from(target?),
        external,
    })
}

pub(super) fn parse_relationships(doc: &CompactDoc) -> Vec<Relationship> {
    let mut out = Vec::new();
    for el in doc.root().elements() {
        if let Some(rel) = parse_relationship_el(el) {
            out.push(rel);
        }
    }
    out
}

pub(super) fn load_part_rels(
    archive: &mut PartSource<'_>,
    part: &str,
    limits: &XmlLimits,
) -> Result<RelsIndex> {
    let rels_path = rels_part_for(part);
    let Ok(Some(bytes)) = archive.read(&rels_path) else {
        return Ok(RelsIndex::default());
    };
    Ok(optional_part(RelsIndex::parse_bytes(bytes, limits))?.unwrap_or_default())
}

/// Returns the path of the part of type `kind` (for example `/styles`) of
/// the main part. Native mode follows the relationship. Compat mode takes the
/// fixed path in `word/` that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads, whatever the
/// relationships say.
pub(super) fn main_child_part(
    main_part: &str,
    rels: &RelsIndex,
    kind: &str,
    native: bool,
) -> Option<String> {
    if native {
        rels.find_internal_target(main_part, kind)
    } else {
        Some(format!("word{kind}.xml"))
    }
}

pub(super) fn load_optional_part_bytes(
    archive: &mut PartSource<'_>,
    path: Option<String>,
) -> Option<Vec<u8>> {
    archive.read(&path?).ok()?
}

pub(super) fn load_optional_part(
    archive: &mut PartSource<'_>,
    path: Option<String>,
    limits: &XmlLimits,
) -> Result<Option<CompactDoc>> {
    let Some(bytes) = load_optional_part_bytes(archive, path) else {
        return Ok(None);
    };
    optional_part(CompactDoc::parse_bytes(bytes, limits))
}

const NOTE_EMPTY: ElemId = u32::MAX;
const MAX_DENSE_NOTE_IDS: usize = 16_384;

#[inline]
fn parse_dense_note_id(id: &str) -> Option<usize> {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 5 || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }
    let mut val = 0usize;
    for &b in bytes {
        let d = b.wrapping_sub(b'0');
        if d > 9 {
            return None;
        }
        val = val * 10 + usize::from(d);
    }
    (val < MAX_DENSE_NOTE_IDS).then_some(val)
}

#[derive(Default)]
pub(super) struct NotesPart {
    part_path: String,
    rels: OnceCell<RelsIndex>,
    ns: DocxNs,
    doc: Option<CompactDoc>,
    dense_notes: Vec<ElemId>,
    notes: HashMap<Text, ElemId>,
}

impl NotesPart {
    pub(super) fn has_tables(&self) -> bool {
        self.doc.as_ref().is_some_and(|doc| doc.has_local("tbl"))
    }

    #[inline]
    fn get_note(&self, id: &str) -> Option<ElemId> {
        if !self.dense_notes.is_empty()
            && let Some(idx) = parse_dense_note_id(id)
            && let Some(&elem_id) = self.dense_notes.get(idx)
            && elem_id != NOTE_EMPTY
        {
            return Some(elem_id);
        }
        self.notes.get(id).copied()
    }
}

pub(super) fn load_notes_part(
    archive: &mut PartSource<'_>,
    path: Option<String>,
    elem_local: &str,
    limits: &XmlLimits,
) -> Result<NotesPart> {
    let Some(part_path) = path else {
        return Ok(NotesPart::default());
    };
    let Ok(Some(bytes)) = archive.read(&part_path) else {
        return Ok(NotesPart::default());
    };
    let Some(doc) = optional_part(CompactDoc::parse_bytes(bytes, limits))? else {
        return Ok(NotesPart::default());
    };
    let ns = DocxNs::from_doc(&doc);
    let mut dense_notes: Vec<ElemId> = Vec::new();
    let mut notes = HashMap::new();
    let mut count = 0usize;
    for el in ns.w_children(doc.root(), elem_local) {
        if let Some(ty) = ns.w_attr(el, "type")
            && matches!(
                ty,
                "separator" | "continuationSeparator" | "continuationNotice"
            )
        {
            continue;
        }
        if let Some(id) = ns.w_attr(el, "id") {
            count += 1;
            if let Some(idx) = parse_dense_note_id(id) {
                if idx >= dense_notes.len() {
                    dense_notes.resize(idx + 1, NOTE_EMPTY);
                }
                dense_notes[idx] = el.id();
            } else {
                notes.insert(Text::from(id), el.id());
            }
        }
    }
    if count == 0 {
        return Ok(NotesPart::default());
    }
    Ok(NotesPart {
        part_path,
        rels: OnceCell::new(),
        ns,
        doc: Some(doc),
        dense_notes,
        notes,
    })
}

pub(super) struct CommentDef {
    pub(super) author: Text,
    pub(super) date: Text,
    element: ElemId,
}

#[derive(Default)]
pub(super) struct CommentsPart {
    part_path: String,
    rels: OnceCell<RelsIndex>,
    ns: DocxNs,
    doc: Option<CompactDoc>,
    pub(super) comments: HashMap<Text, CommentDef>,
}

impl CommentsPart {
    pub(super) fn has_tables(&self) -> bool {
        self.doc.as_ref().is_some_and(|doc| doc.has_local("tbl"))
    }
}

pub(super) fn load_comments_part(
    archive: &mut PartSource<'_>,
    path: Option<String>,
    limits: &XmlLimits,
) -> Result<CommentsPart> {
    let Some(part_path) = path else {
        return Ok(CommentsPart::default());
    };
    let Ok(Some(bytes)) = archive.read(&part_path) else {
        return Ok(CommentsPart::default());
    };
    let Some(doc) = optional_part(CompactDoc::parse_bytes(bytes, limits))? else {
        return Ok(CommentsPart::default());
    };
    let ns = DocxNs::from_doc(&doc);
    let mut comments = HashMap::new();
    for el in ns.w_children(doc.root(), "comment") {
        let Some(id) = ns.w_attr(el, "id") else {
            continue;
        };
        let author = Text::new(ns.w_attr(el, "author").unwrap_or(""));
        let date = Text::new(ns.w_attr(el, "date").unwrap_or(""));
        comments.insert(
            Text::from(id),
            CommentDef {
                author,
                date,
                element: el.id(),
            },
        );
    }
    if comments.is_empty() {
        return Ok(CommentsPart::default());
    }
    Ok(CommentsPart {
        part_path,
        rels: OnceCell::new(),
        ns,
        doc: Some(doc),
        comments,
    })
}

#[derive(Clone, Copy)]
pub(super) enum NoteKind {
    Footnote,
    Endnote,
}

impl<'a, 'b> Converter<'a, 'b> {
    #[inline]
    pub(super) fn in_expanded_note_or_comment(&self) -> bool {
        !self.active_notes[0].is_empty()
            || !self.active_notes[1].is_empty()
            || !self.active_comments.is_empty()
    }

    pub(super) fn charge_expanded_node(&mut self) -> Result<()> {
        self.expanded_nodes_used = self.expanded_nodes_used.saturating_add(1);
        if self.expanded_nodes_used > self.max_expanded_nodes {
            return Err(Error::Parse(
                format!(
                    "DOCX note/comment expansion exceeded limit of {} nodes",
                    self.max_expanded_nodes
                )
                .into(),
            ));
        }
        Ok(())
    }

    #[inline]
    pub(super) fn run_text<'d>(&mut self, element: ElemRef<'d>) -> Result<Cow<'d, str>> {
        if self.in_expanded_note_or_comment() {
            self.charge_expanded_text(element)?;
        }
        Ok(element.text_cow())
    }

    #[cold]
    #[inline(never)]
    fn charge_expanded_text(&mut self, element: ElemRef<'_>) -> Result<()> {
        for text in element.text_chunks() {
            self.expanded_text_bytes_used = self
                .expanded_text_bytes_used
                .saturating_add(text.len() as u64);
            if self.expanded_text_bytes_used > self.max_expanded_text_bytes {
                return Err(Error::Parse(
                    format!(
                        "DOCX note/comment expansion exceeded limit of {} text bytes",
                        self.max_expanded_text_bytes
                    )
                    .into(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn expand_note(&mut self, kind: NoteKind, id: &str) -> Result<Inline> {
        self.charge_expanded_node()?;
        let part = match kind {
            NoteKind::Footnote => self.footnotes,
            NoteKind::Endnote => self.endnotes,
        };
        let active = &mut self.active_notes[kind as usize];
        if active.iter().any(|existing| existing.as_str() == id) {
            return Ok(Inline::Note(Vec::new()));
        }
        let Some(note_id) = part.get_note(id) else {
            return Ok(Inline::Note(Vec::new()));
        };
        let Some(doc) = part.doc.as_ref() else {
            return Ok(Inline::Note(Vec::new()));
        };

        let note_el = doc.elem(note_id);
        if let Some(fast_note) = self.try_expand_simple_note(note_el, &part.ns)? {
            return Ok(fast_note);
        }

        self.active_notes[kind as usize].push(Text::from(id));
        let parsed = self.parse_body_children(
            note_el,
            &part.ns,
            &part.part_path,
            PartRels::Lazy(&part.rels),
        );
        self.active_notes[kind as usize].pop();
        let mut blocks = self.build_blocks(parsed?, false, false)?;
        trim_all_block_edges(&mut blocks, self.keep_heading_edges());
        if !blocks.is_empty() {
            self.has_notes = true;
        }
        Ok(Inline::Note(blocks))
    }

    /// Fast path for the ubiquitous single-paragraph plain-text footnote/endnote
    /// (with optional leading `<w:footnoteRef/>`/`<w:endnoteRef/>`), avoiding
    /// `BodyItem`, `RawInline`, `ListCounters`, and `build_blocks` allocations.
    fn try_expand_simple_note(
        &mut self,
        note_el: ElemRef<'_>,
        ns: &DocxNs,
    ) -> Result<Option<Inline>> {
        if self.keep_styles()
            || self.empty_paragraphs()
            || self.shadow.is_some()
            || self.depth + 2 > self.context.limits.max_nesting_depth
            || self.loose_comments.as_ref().is_some_and(|l| !l.is_empty())
        {
            return Ok(None);
        }
        let mut children = note_el.elements();
        let Some(p_el) = children.next() else {
            return Ok(Some(Inline::Note(Vec::new())));
        };
        if children.next().is_some() || !ns.is_w_tag(p_el, KnownTag::P) {
            return Ok(None);
        }

        let saved_nodes = self.expanded_nodes_used;
        let saved_bytes = self.expanded_text_bytes_used;
        // Charge `parse_body_children` (note) + `parse_body_element` (`<w:p>`).
        self.charge_expanded_node()?;
        self.charge_expanded_node()?;

        let mut p_children = p_el.elements().peekable();
        let mut style_id: Option<&str> = None;
        if let Some(&first) = p_children.peek()
            && ns.is_w_tag(first, KnownTag::PPr)
        {
            p_children.next();
            for pc in first.elements() {
                if !ns.in_w(pc) {
                    continue;
                }
                if pc.known_tag() == KnownTag::PStyle {
                    style_id = ns.w_attr_val(pc);
                } else {
                    self.expanded_nodes_used = saved_nodes;
                    self.expanded_text_bytes_used = saved_bytes;
                    return Ok(None);
                }
            }
        }

        let is_plain_para = self
            .styles
            .with_para_style(style_id, |cached| match cached {
                Some((p, names, _)) => {
                    !p.drop_cap
                        && !super::blocks::is_caption_style(names)
                        && !super::blocks::is_source_code_style(names)
                        && p.indent_left.is_none()
                        && !names.is_blockquote()
                        && !names.is_def_term()
                        && !names.is_def_body()
                        && !names.is_compact()
                        && !names.is_heading()
                }
                None => style_id.is_none(),
            });
        if !is_plain_para {
            self.expanded_nodes_used = saved_nodes;
            self.expanded_text_bytes_used = saved_bytes;
            return Ok(None);
        }

        let mut inlines = Vec::with_capacity(8);
        for child in p_children {
            if !ns.is_w_tag(child, KnownTag::R) {
                self.expanded_nodes_used = saved_nodes;
                self.expanded_text_bytes_used = saved_bytes;
                return Ok(None);
            }
            self.charge_expanded_node()?; // `<w:r>`
            let mut r_children = child.elements();
            let Some(first) = r_children.next() else {
                continue;
            };
            if ns.is_w_tag(first, KnownTag::T) && r_children.next().is_none() {
                self.charge_expanded_node()?;
                self.charge_expanded_text(first)?;
                let text = first.text_cow();
                if !text.is_empty() {
                    if !text.is_ascii()
                        && text
                            .chars()
                            .any(|c| (0xF000..=0xF0FF).contains(&u32::from(c)))
                    {
                        self.expanded_nodes_used = saved_nodes;
                        self.expanded_text_bytes_used = saved_bytes;
                        return Ok(None);
                    }
                    super::formatting::push_text_tokens(&text, &mut inlines, 0);
                }
                continue;
            }
            // Skip `<w:r>[<w:rPr>...</w:rPr>]<w:footnoteRef/></w:r>` or `<w:endnoteRef/>`.
            let ref_el = if ns.is_w_tag(first, KnownTag::RPr) {
                match r_children.next() {
                    Some(second) if r_children.next().is_none() => second,
                    _ => {
                        self.expanded_nodes_used = saved_nodes;
                        self.expanded_text_bytes_used = saved_bytes;
                        return Ok(None);
                    }
                }
            } else if r_children.next().is_none() {
                first
            } else {
                self.expanded_nodes_used = saved_nodes;
                self.expanded_text_bytes_used = saved_bytes;
                return Ok(None);
            };
            if ns.in_w(ref_el) && matches!(ref_el.local(), "footnoteRef" | "endnoteRef") {
                self.charge_expanded_node()?;
                continue;
            }
            self.expanded_nodes_used = saved_nodes;
            self.expanded_text_bytes_used = saved_bytes;
            return Ok(None);
        }

        super::formatting::trim_para_edges_in_place(&mut inlines);
        if inlines.is_empty() {
            Ok(Some(Inline::Note(Vec::new())))
        } else {
            self.has_notes = true;
            Ok(Some(Inline::Note(vec![Block::Para(inlines)])))
        }
    }

    /// Returns the `comment-start` span of a `w:commentRangeStart`, with the
    /// comment text. Only `--track-changes=all` keeps comments, and only a
    /// comment that `word/comments.xml` has gives a span.
    pub(super) fn comment_start(&mut self, el: ElemRef<'_>, ns: &DocxNs) -> Result<Option<Inline>> {
        let Some(id) = ns.w_attr(el, "id") else {
            return Ok(None);
        };
        let Some(comment) = self.comments.comments.get(id) else {
            return Ok(None);
        };
        if self.options.track_changes != TrackChanges::AllChanges {
            return Ok(None);
        }
        let author = comment.author.clone();
        let date = comment.date.clone();
        let content = self.expand_comment(id)?;
        let mut pairs = vec![("comment-id".into(), Text::from(id))];
        if !author.is_empty() {
            pairs.push(("author".into(), author));
        }
        if !date.is_empty() {
            pairs.push(("date".into(), date));
        }
        Ok(Some(Inline::span(
            Attr::new("", vec!["comment-start".into()], pairs),
            content,
        )))
    }

    /// Returns the empty `comment-end` span of a `w:commentRangeEnd`, with
    /// the rules of [`Converter::comment_start`].
    pub(super) fn comment_end(&self, el: ElemRef<'_>, ns: &DocxNs) -> Option<Inline> {
        let id = ns.w_attr(el, "id")?;
        // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> keeps the end of a comment that has no definition.
        (self.options.track_changes == TrackChanges::AllChanges
            && (!self.context.compat_mode().is_native() || self.comments.comments.contains_key(id)))
        .then(|| {
            Inline::span(
                Attr::new(
                    "",
                    vec!["comment-end".into()],
                    vec![("comment-id".into(), Text::from(id))],
                ),
                Vec::new(),
            )
        })
    }

    pub(super) fn expand_comment(&mut self, id: &str) -> Result<Vec<Inline>> {
        self.charge_expanded_node()?;
        if self.active_comments.contains(id) {
            return Ok(Vec::new());
        }
        let comments = self.comments;
        let Some(comment) = comments.comments.get(id) else {
            return Ok(Vec::new());
        };
        let Some(doc) = comments.doc.as_ref() else {
            return Ok(Vec::new());
        };

        self.active_comments.insert(Text::from(id));
        let res = self.parse_body_children(
            doc.elem(comment.element),
            &comments.ns,
            &comments.part_path,
            PartRels::Lazy(&comments.rels),
        );
        self.active_comments.remove(id);
        let items = res?;

        let mut blocks = self.build_blocks(items, false, true)?;
        trim_all_block_edges(&mut blocks, self.keep_heading_edges());
        let mut out = Vec::new();
        for (idx, block) in blocks.into_iter().enumerate() {
            if idx > 0 && !out.is_empty() {
                out.push(Inline::LineBreak);
            }
            match block {
                Block::Para(inlines) | Block::Plain(inlines) => out.extend(inlines),
                _ => {}
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn parse_drawing(
        &mut self,
        drawing: ElemRef<'_>,
        ns: &DocxNs,
        part_path: &str,
        rels: PartRels<'_>,
        atoms: &mut Vec<RunAtom>,
        extra_blocks: &mut Vec<Block>,
        caption_blocks: &mut Vec<Block>,
    ) -> Result<()> {
        for container in drawing.elements() {
            if !ns.is_wp(container, "inline") && !ns.is_wp(container, "anchor") {
                continue;
            }
            let (width, height) = container
                .elements()
                .find(|&c| ns.is_wp(c, "extent"))
                .map(|ext| {
                    let cx = ext
                        .attr_local("cx")
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|&v| v > 0.0)
                        .map(emu_to_inches);
                    let cy = ext
                        .attr_local("cy")
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|&v| v > 0.0)
                        .map(emu_to_inches);
                    (cx, cy)
                })
                .unwrap_or((None, None));

            let doc_pr = container.elements().find(|&c| ns.is_wp(c, "docPr"));
            let descr = doc_pr.and_then(|d| d.attr_local("descr")).unwrap_or("");
            let title = doc_pr.and_then(|d| d.attr_local("title")).unwrap_or("");
            let link_rid = doc_pr
                .and_then(|d| d.elements().find(|&c| ns.is_a(c, "hlinkClick")))
                .and_then(|h| ns.r_attr(h, "id"));

            let blip_rid = find_blip_rid(container, ns);
            if let Some(rid) = blip_rid
                && let Some(img) =
                    self.load_image(rid, part_path, rels, width, height, descr, title)?
            {
                let wrapped = if let Some(lrid) = link_rid
                    && let Some(rel) = rels.get(lrid, part_path, self.archive, self.context)?
                {
                    if rel.target.starts_with('#') {
                        self.has_hash_links = true;
                    }
                    Inline::link(
                        Attr::default(),
                        vec![img],
                        Target::new(Text::from(rel.target), ""),
                    )
                } else {
                    img
                };
                atoms.push(RunAtom::Inline(Box::new(wrapped)));
                continue;
            }

            if let Some(txbx) = find_txbx_content(container, ns) {
                let items = self.parse_body_children(txbx, ns, part_path, rels)?;
                let is_cap = items.iter().any(|it| {
                    matches!(it, BodyItem::Para(p) if is_caption_style(&p.style_names) || p.has_seq_any)
                });
                let blocks = self.build_blocks(items, false, true)?;
                if is_cap {
                    caption_blocks.extend(blocks);
                } else {
                    extra_blocks.extend(blocks);
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn parse_vml_pict(
        &mut self,
        pict: ElemRef<'_>,
        ns: &DocxNs,
        part_path: &str,
        rels: PartRels<'_>,
        atoms: &mut Vec<RunAtom>,
        extra_blocks: &mut Vec<Block>,
        caption_blocks: &mut Vec<Block>,
    ) -> Result<()> {
        let mut stack = vec![pict];
        while let Some(el) = stack.pop() {
            if ns.is_v(el, "imagedata") {
                if let Some(rid) = ns.r_attr(el, "id") {
                    let title = el.attr_local("title").unwrap_or("");
                    if let Some(img) =
                        self.load_image(rid, part_path, rels, None, None, "", title)?
                    {
                        atoms.push(RunAtom::Inline(Box::new(img)));
                    }
                }
                continue;
            }
            if ns.is_w(el, "txbxContent") {
                let items = self.parse_body_children(el, ns, part_path, rels)?;
                let is_cap = items.iter().any(|it| {
                    matches!(it, BodyItem::Para(p) if is_caption_style(&p.style_names) || p.has_seq_any)
                });
                let blocks = self.build_blocks(items, false, true)?;
                if is_cap {
                    caption_blocks.extend(blocks);
                } else {
                    extra_blocks.extend(blocks);
                }
                continue;
            }
            let start = stack.len();
            stack.extend(el.elements());
            stack[start..].reverse();
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn load_image(
        &mut self,
        rid: &str,
        part_path: &str,
        rels: PartRels<'_>,
        width: Option<Text>,
        height: Option<Text>,
        descr: &str,
        title: &str,
    ) -> Result<Option<Inline>> {
        let Some(rel) = rels.get(rid, part_path, self.archive, self.context)? else {
            return Ok(None);
        };
        let mut kvs = Vec::new();
        if let Some(w) = width {
            kvs.push(("width".into(), w));
        }
        if let Some(h) = height {
            kvs.push(("height".into(), h));
        }
        let alt = tokenize_plain_inlines(descr);

        if rel.external {
            return Ok(Some(Inline::image(
                Attr::new("", vec![], kvs),
                alt,
                Target::new(Text::from(rel.target), title),
            )));
        }

        let Some(resolved) = resolve_target(part_path, rel.target) else {
            return Ok(None);
        };
        if let Some(cached) = self.media_cache.get(&resolved) {
            return Ok(cached.as_ref().map(|key| {
                Inline::image(
                    Attr::new("", vec![], kvs),
                    alt,
                    Target::new(key.clone(), title),
                )
            }));
        }
        let bytes = match self.archive.read(&resolved) {
            Ok(Some(bytes)) => bytes,
            Ok(None) | Err(ArchiveError::Corrupt { .. }) => {
                self.media_cache.insert(resolved, None);
                return Ok(None);
            }
            Err(err) => {
                self.media_cache.insert(resolved, None);
                return Err(map_read_error(err));
            }
        };
        // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> names the type from the extension of the part.
        let mime = if self.context.compat_mode().is_native() {
            image_size_and_mime(&bytes, Some(&resolved)).1
        } else {
            mime::by_path(&resolved)
        };
        let key = media_name(&resolved, "word/", &bytes);
        let mime_type = Text::from(mime.unwrap_or(OCTET_STREAM));
        self.context.media.insert(
            key.clone(),
            MediaItem {
                mime_type,
                contents: bytes,
            },
        );
        self.media_cache.insert(resolved, Some(key.clone()));
        Ok(Some(Inline::image(
            Attr::new("", vec![], kvs),
            alt,
            Target::new(key, title),
        )))
    }
}

/// Returns `true` for the paragraph that Pandoc writes for a horizontal rule:
/// no paragraph properties, and one run that holds one `w:pict` with one
/// `v:rect`.
pub(super) fn is_vml_rule(el: ElemRef<'_>, ns: &DocxNs) -> bool {
    only_element(el)
        .filter(|&run| ns.is_w(run, "r"))
        .and_then(only_element)
        .filter(|&pict| ns.is_w(pict, "pict"))
        .and_then(only_element)
        .is_some_and(|rect| ns.is_v(rect, "rect"))
}

fn only_element(el: ElemRef<'_>) -> Option<ElemRef<'_>> {
    let mut elements = el.elements();
    elements.next().filter(|_| elements.next().is_none())
}

pub(super) fn choose_alternate_content<'a>(el: ElemRef<'a>, ns: &DocxNs) -> Option<ElemRef<'a>> {
    el.elements()
        .find(|&c| ns.is_mc(c, "Choice"))
        .or_else(|| el.elements().find(|&c| ns.is_mc(c, "Fallback")))
}

fn find_blip_rid<'a>(el: ElemRef<'a>, ns: &DocxNs) -> Option<&'a str> {
    let mut stack = vec![el];
    while let Some(cur) = stack.pop() {
        if ns.is_a(cur, "blip")
            && let Some(rid) = ns.r_attr(cur, "embed").or_else(|| ns.r_attr(cur, "link"))
        {
            return Some(rid);
        }
        let start = stack.len();
        stack.extend(cur.elements().filter(|&c| !ns.is_wps(c, "txbx")));
        stack[start..].reverse();
    }
    None
}

fn find_txbx_content<'a>(el: ElemRef<'a>, ns: &DocxNs) -> Option<ElemRef<'a>> {
    let mut stack = vec![el];
    while let Some(cur) = stack.pop() {
        if ns.is_w(cur, "txbxContent") {
            return Some(cur);
        }
        if ns.is_pic(cur, "pic") {
            continue;
        }
        let start = stack.len();
        stack.extend(cur.elements());
        stack[start..].reverse();
    }
    None
}

fn emu_to_inches(emu: f64) -> Text {
    use std::fmt::Write;
    let inches = emu / 914_400.0;
    let mut out = Text::default();
    let _ = write!(out, "{inches}");
    if !out.contains('.') && !out.contains('e') && !out.contains('E') {
        out.push_str(".0");
    }
    out.push_str("in");
    out
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn replaced_relationship_overwrites_internal_target_in_fast_and_fallback_paths() {
        let rels_replaced_by_external = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/>
</Relationships>"#;
        let limits = XmlLimits::default();
        let fast = RelsIndex::parse_bytes(rels_replaced_by_external.as_bytes().to_vec(), &limits)
            .expect("valid rels");
        assert!(
            fast.find_internal_target("word/document.xml", "/styles")
                .is_none()
        );
        let r1 = fast.get("rId1").expect("rId1 present");
        assert!(r1.external);
        assert_eq!(r1.target, "https://example.com");

        let doc = CompactDoc::parse_bytes(rels_replaced_by_external.as_bytes().to_vec(), &limits)
            .expect("doc");
        let fallback = RelsIndex::from_doc(&doc);
        assert!(
            fallback
                .find_internal_target("word/document.xml", "/styles")
                .is_none()
        );
        let r1_fb = fallback.get("rId1").expect("rId1 present");
        assert!(r1_fb.external);
        assert_eq!(r1_fb.target, "https://example.com");

        // Replacing an internal relationship with a newer internal target also wins.
        let rels_replaced_by_internal = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="old_styles.xml"/>
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="new_styles.xml"/>
</Relationships>"#;
        let fast2 = RelsIndex::parse_bytes(rels_replaced_by_internal.as_bytes().to_vec(), &limits)
            .expect("valid rels");
        assert_eq!(
            fast2.find_internal_target("word/document.xml", "/styles"),
            Some("word/new_styles.xml".to_string())
        );
        let doc2 = CompactDoc::parse_bytes(rels_replaced_by_internal.as_bytes().to_vec(), &limits)
            .expect("doc2");
        let fb2 = RelsIndex::from_doc(&doc2);
        assert_eq!(
            fb2.find_internal_target("word/document.xml", "/styles"),
            Some("word/new_styles.xml".to_string())
        );
    }

    #[test]
    fn rels_root_rejects_duplicate_and_oversized_attributes() {
        let dup_xml = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships" a="1" a="2"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/" TargetMode="External"/></Relationships>"#;
        assert!(
            RelsIndex::parse_bytes(dup_xml.as_bytes().to_vec(), &XmlLimits::default()).is_err()
        );

        let tight = XmlLimits {
            max_attr_bytes: 16,
            ..XmlLimits::default()
        };
        let oversized_xml = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/" TargetMode="External"/></Relationships>"#;
        assert!(RelsIndex::parse_bytes(oversized_xml.as_bytes().to_vec(), &tight).is_err());
    }
}
