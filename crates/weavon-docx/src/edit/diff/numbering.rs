use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use weavon_archive::opc::{rels_part_for, resolve_target};
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Attributes, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::{Package, PartKind};
use super::super::output::{Budget, Sink, concat_parts, push_u64};
use super::super::publish::PartEdit;
use super::super::scan::{STRICT_WORD_URI, WORD_URI};
use super::inspect::{find_attr, local, push_xml_ref};
use super::media::MediaBinder;

const NUMBERING_PART: &str = "word/numbering.xml";
const NUMBERING_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
const NUMBERING_REL_STRICT: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/numbering";
const NUMBERING_MIME: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum EffectiveNum {
    None,
    ExplicitZero,
    Defined(Sha256Digest),
    Unresolved(String),
}

#[derive(Debug, Clone)]
struct NumEntry {
    raw_xml: String,
    abstract_num_id: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct NumberingIndex {
    pub(super) part_path: Option<String>,
    pub(super) raw_bytes: Option<Vec<u8>>,
    abstract_nums: BTreeMap<String, String>,
    nums: BTreeMap<String, NumEntry>,
    pic_bullets: BTreeSet<String>,
    max_abstract_id: i64,
    max_num_id: i64,
}

impl NumberingIndex {
    pub(super) fn load(pkg: &mut Package<'_>) -> EditResult<Self> {
        let main = pkg.main_part()?.path.clone();
        let rel_path = pkg
            .relationships(&rels_part_for(&main))?
            .unwrap_or_default()
            .into_iter()
            .find(|rel| !rel.external && rel.kind.ends_with("/numbering"))
            .and_then(|rel| resolve_target(&main, &rel.target));
        let path = match rel_path {
            Some(p) if pkg.has_entry(&p) => Some(p),
            _ if pkg.has_entry(NUMBERING_PART) => Some(NUMBERING_PART.to_owned()),
            _ => None,
        };
        let Some(path) = path else {
            return Ok(Self::default());
        };
        let Some(raw_bytes) = pkg.read_entry(&path)? else {
            return Ok(Self::default());
        };
        let text = std::str::from_utf8(&raw_bytes)
            .map_err(|e| DocxEditError::malformed(&path, e.valid_up_to(), "not UTF-8"))?;
        let mut index = Self {
            part_path: Some(path.clone()),
            raw_bytes: Some(raw_bytes.clone()),
            ..Self::default()
        };
        index.parse(&path, text)?;
        Ok(index)
    }

    fn parse(&mut self, path: &str, text: &str) -> EditResult<()> {
        let mut scanner = Scanner::new(text.as_bytes());
        let mut depth = 0usize;
        let mut cur_abstract: Option<(usize, String)> = None;
        let mut cur_num: Option<(usize, String, Option<String>)> = None;
        loop {
            let start = scanner.position();
            let token = scanner
                .read()
                .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
            let end = scanner.position();
            let body = text.get(token.body.clone()).unwrap_or_default();
            let body_start = token.body.start;
            match token.kind {
                Kind::Eof => break,
                Kind::Start | Kind::Empty => {
                    let (qname, _) = xml_scan::split_name(body);
                    let loc = local(qname);
                    let is_start = token.kind == Kind::Start;
                    if depth == 1 {
                        match loc {
                            "numPicBullet" => {
                                if let Some((id, _)) =
                                    find_attr(body, body_start, qname.len(), "numPicBulletId")
                                {
                                    self.pic_bullets.insert(id.to_owned());
                                }
                            }
                            "abstractNum" => {
                                if let Some((id, _)) =
                                    find_attr(body, body_start, qname.len(), "abstractNumId")
                                {
                                    if let Ok(n) = id.parse::<i64>() {
                                        self.max_abstract_id = self.max_abstract_id.max(n);
                                    }
                                    if is_start {
                                        cur_abstract = Some((start, id.to_owned()));
                                    } else {
                                        self.abstract_nums
                                            .insert(id.to_owned(), text[start..end].to_owned());
                                    }
                                }
                            }
                            "num" => {
                                if let Some((id, _)) =
                                    find_attr(body, body_start, qname.len(), "numId")
                                {
                                    if let Ok(n) = id.parse::<i64>() {
                                        self.max_num_id = self.max_num_id.max(n);
                                    }
                                    if is_start {
                                        cur_num = Some((start, id.to_owned(), None));
                                    } else {
                                        self.nums.insert(
                                            id.to_owned(),
                                            NumEntry {
                                                raw_xml: text[start..end].to_owned(),
                                                abstract_num_id: None,
                                            },
                                        );
                                    }
                                }
                            }
                            _ => {}
                        }
                    } else if depth == 2
                        && loc == "abstractNumId"
                        && let Some((_, _, ref mut abs_ref)) = cur_num
                        && let Some((val, _)) = find_attr(body, body_start, qname.len(), "val")
                    {
                        *abs_ref = Some(val.to_owned());
                    }
                    if is_start {
                        depth += 1;
                    }
                }
                Kind::End => {
                    depth = depth.saturating_sub(1);
                    if depth == 1 {
                        if let Some((a_start, id)) = cur_abstract.take() {
                            self.abstract_nums.insert(id, text[a_start..end].to_owned());
                        }
                        if let Some((n_start, id, abstract_num_id)) = cur_num.take() {
                            self.nums.insert(
                                id,
                                NumEntry {
                                    raw_xml: text[n_start..end].to_owned(),
                                    abstract_num_id,
                                },
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn effective(&self, num_id: Option<&str>) -> EffectiveNum {
        let Some(id) = num_id else {
            return EffectiveNum::None;
        };
        if id == "0" {
            return EffectiveNum::ExplicitZero;
        }
        let Some(entry) = self.nums.get(id) else {
            return EffectiveNum::Unresolved(id.to_owned());
        };
        let Some(abs_id) = entry.abstract_num_id.as_deref() else {
            return EffectiveNum::Unresolved(id.to_owned());
        };
        let Some(abs_xml) = self.abstract_nums.get(abs_id) else {
            return EffectiveNum::Unresolved(id.to_owned());
        };
        let mut canonical = String::with_capacity(abs_xml.len() + entry.raw_xml.len() + 4);
        normalize_num_fragment(abs_xml, &mut canonical);
        canonical.push('\0');
        normalize_num_fragment(&entry.raw_xml, &mut canonical);
        EffectiveNum::Defined(Sha256Digest::of(canonical.as_bytes()))
    }
}

fn normalize_num_fragment(xml: &str, out: &mut String) {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut skip_depth: Option<usize> = None;
    let mut depth = 0usize;
    let mut text_buf = String::new();
    let flush_text = |buf: &mut String, dst: &mut String| {
        if buf.is_empty() {
            return;
        }
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            dst.push_str(trimmed);
        }
        buf.clear();
    };
    while let Ok(token) = scanner.read() {
        let body = xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => {
                flush_text(&mut text_buf, out);
                break;
            }
            Kind::Start | Kind::Empty => {
                flush_text(&mut text_buf, out);
                let is_start = token.kind == Kind::Start;
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if skip_depth.is_none()
                    && matches!(loc, "nsid" | "tmpl" | "abstractNumId" | "numId")
                {
                    if is_start {
                        skip_depth = Some(depth);
                    }
                } else if skip_depth.is_none() {
                    out.push('<');
                    out.push_str(loc);
                    let mut attrs = Attributes::new(body, qname.len());
                    let mut pairs: Vec<(&str, &str)> = Vec::new();
                    while let Ok(Some(attr)) = attrs.read() {
                        let al = local(attr.name);
                        if matches!(al, "abstractNumId" | "numId" | "rsid" | "rsidR" | "rsidRPr")
                            || attr.name == "xmlns"
                            || attr.name.starts_with("xmlns:")
                        {
                            continue;
                        }
                        pairs.push((al, attr.value));
                    }
                    pairs.sort_cold();
                    for (k, v) in pairs {
                        out.push(' ');
                        out.push_str(k);
                        out.push('=');
                        out.push_str(v);
                    }
                    out.push('>');
                }
                if is_start {
                    depth += 1;
                }
            }
            Kind::End => {
                flush_text(&mut text_buf, out);
                depth = depth.saturating_sub(1);
                if skip_depth == Some(depth) {
                    skip_depth = None;
                } else if skip_depth.is_none() {
                    out.push_str("</>");
                }
            }
            Kind::Text | Kind::CData if skip_depth.is_none() => text_buf.push_str(body),
            Kind::Reference if skip_depth.is_none() => push_xml_ref(&mut text_buf, body),
            _ => {}
        }
    }
}

pub(super) struct NumberingBinder {
    old_index: NumberingIndex,
    new_index: NumberingIndex,
    bound: BTreeMap<String, String>,
    claimed_old: BTreeSet<String>,
    added_abstracts: Vec<String>,
    added_nums: Vec<String>,
    next_abstract_id: i64,
    next_num_id: i64,
}

impl NumberingBinder {
    pub(super) fn new(old_index: NumberingIndex, new_index: NumberingIndex) -> Self {
        let next_abstract_id = old_index.max_abstract_id.max(0) + 1;
        let next_num_id = old_index.max_num_id.max(0) + 1;
        Self {
            old_index,
            new_index,
            bound: BTreeMap::new(),
            claimed_old: BTreeSet::new(),
            added_abstracts: Vec::new(),
            added_nums: Vec::new(),
            next_abstract_id,
            next_num_id,
        }
    }

    pub(super) fn old(&self) -> &NumberingIndex {
        &self.old_index
    }

    pub(super) fn new_idx(&self) -> &NumberingIndex {
        &self.new_index
    }

    pub(super) fn is_identical(&self) -> bool {
        self.old_index.raw_bytes == self.new_index.raw_bytes
    }

    pub(super) fn plan_bindings(
        &mut self,
        retained_votes: &BTreeMap<(String, String), usize>,
        modify_votes: &BTreeMap<(String, String), usize>,
        active_new_ids: &BTreeSet<String>,
    ) {
        let mut pair_keys: BTreeSet<(&str, &str)> = BTreeSet::new();
        for (new_id, old_id) in retained_votes.keys().chain(modify_votes.keys()) {
            if new_id != "0" && old_id != "0" {
                pair_keys.insert((new_id.as_str(), old_id.as_str()));
            }
        }
        let mut candidates: Vec<(&str, &str, usize, usize)> = Vec::new();
        for (new_id, old_id) in pair_keys {
            let EffectiveNum::Defined(new_digest) = self.new_index.effective(Some(new_id)) else {
                continue;
            };
            if self.old_index.effective(Some(old_id)) != EffectiveNum::Defined(new_digest) {
                continue;
            }
            let key = (new_id.to_owned(), old_id.to_owned());
            let retained_count = retained_votes.get(&key).copied().unwrap_or(0);
            let modify_count = modify_votes.get(&key).copied().unwrap_or(0);
            candidates.push((new_id, old_id, retained_count, modify_count));
        }
        candidates.sort_cold_by(|a, b| {
            (b.0 == b.1)
                .cmp(&(a.0 == a.1))
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| b.3.cmp(&a.3))
                .then_with(|| a.0.cmp(b.0))
                .then_with(|| a.1.cmp(b.1))
        });
        for (new_id, old_id, _, _) in candidates {
            if !self.bound.contains_key(new_id) && !self.claimed_old.contains(old_id) {
                self.bound.insert(new_id.to_owned(), old_id.to_owned());
                self.claimed_old.insert(old_id.to_owned());
            }
        }
        for new_id in active_new_ids {
            if new_id == "0" || self.bound.contains_key(new_id) {
                continue;
            }
            let EffectiveNum::Defined(new_digest) = self.new_index.effective(Some(new_id)) else {
                continue;
            };
            if !self.claimed_old.contains(new_id)
                && self.old_index.effective(Some(new_id)) == EffectiveNum::Defined(new_digest)
            {
                self.bound.insert(new_id.clone(), new_id.clone());
                self.claimed_old.insert(new_id.clone());
            }
        }
    }

    pub(super) fn num_id_changes(&self, old_id: Option<&str>, new_id: Option<&str>) -> bool {
        let (Some(old_id), Some(new_id)) = (old_id, new_id) else {
            return old_id != new_id;
        };
        if old_id == "0" || new_id == "0" {
            return old_id != new_id;
        }
        if !matches!(
            self.new_index.effective(Some(new_id)),
            EffectiveNum::Defined(_)
        ) {
            return old_id != new_id;
        }
        self.bound.get(new_id).map(String::as_str) != Some(old_id)
    }

    pub(super) fn bind_num(&mut self, new_num_id: &str, part_path: &str) -> EditResult<String> {
        if new_num_id == "0" {
            return Ok("0".to_owned());
        }
        if let Some(existing) = self.bound.get(new_num_id) {
            return Ok(existing.clone());
        }
        let new_eff = self.new_index.effective(Some(new_num_id));
        let EffectiveNum::Defined(new_digest) = new_eff else {
            return Err(DocxEditError::verify_owned(
                Some(part_path),
                concat_parts(&[
                    "Cannot patch Word comparison: numbering definition for numId ",
                    new_num_id,
                    " is missing",
                ]),
            ));
        };
        if !self.claimed_old.contains(new_num_id)
            && self.old_index.effective(Some(new_num_id)) == EffectiveNum::Defined(new_digest)
        {
            self.bound
                .insert(new_num_id.to_owned(), new_num_id.to_owned());
            self.claimed_old.insert(new_num_id.to_owned());
            return Ok(new_num_id.to_owned());
        }
        let entry =
            self.new_index.nums.get(new_num_id).ok_or_else(|| {
                DocxEditError::verify_box(Some(part_path), "missing numbering entry")
            })?;
        let abs_id = entry.abstract_num_id.as_deref().ok_or_else(|| {
            DocxEditError::verify_box(Some(part_path), "missing abstractNumId reference")
        })?;
        let abs_xml = self.new_index.abstract_nums.get(abs_id).ok_or_else(|| {
            DocxEditError::verify_box(Some(part_path), "missing abstractNum definition")
        })?;
        if references_missing_pic_bullet(abs_xml, &self.old_index.pic_bullets) {
            return Err(DocxEditError::verify_owned(
                Some(part_path),
                "Cannot patch Word comparison: picture bullet numbering is unsupported".to_owned(),
            ));
        }

        let target_abs = self.next_abstract_id;
        self.next_abstract_id += 1;
        let target_num = self.next_num_id;
        self.next_num_id += 1;

        let mut target_abs_str = String::new();
        push_u64(&mut target_abs_str, u64::try_from(target_abs).unwrap_or(1));
        let mut target_num_str = String::new();
        push_u64(&mut target_num_str, u64::try_from(target_num).unwrap_or(1));

        let rewritten_abs = rewrite_first_attr(abs_xml, "abstractNumId", &target_abs_str)?;
        let rewritten_num = rewrite_num_entry(&entry.raw_xml, &target_num_str, &target_abs_str)?;

        self.added_abstracts.push(rewritten_abs);
        self.added_nums.push(rewritten_num);

        self.bound
            .insert(new_num_id.to_owned(), target_num_str.clone());
        Ok(target_num_str)
    }

    pub(super) fn prepare_rels(
        &self,
        old_pkg: &mut Package<'_>,
        media: &mut MediaBinder,
    ) -> EditResult<()> {
        if self.added_nums.is_empty()
            || (self.old_index.part_path.is_some() && self.old_index.raw_bytes.is_some())
        {
            return Ok(());
        }
        let strict = old_pkg.main_part()?.tree.strict;
        let main_path = old_pkg.main_part()?.path.clone();
        let rel_type = if strict {
            NUMBERING_REL_STRICT
        } else {
            NUMBERING_REL
        };
        media.bind_part_rel(old_pkg, &main_path, rel_type, NUMBERING_PART)?;
        media.add_content_type_override("/word/numbering.xml", NUMBERING_MIME);
        Ok(())
    }

    pub(super) fn into_edits<'p>(
        self,
        old_pkg: &'p Package<'_>,
        budget: &mut Budget,
    ) -> EditResult<Vec<PartEdit<'p>>> {
        if self.added_nums.is_empty() {
            return Ok(Vec::new());
        }
        let abstracts_joined = self.added_abstracts.concat();
        let nums_joined = self.added_nums.concat();
        let (path, existed, bytes) = match (self.old_index.part_path, self.old_index.raw_bytes) {
            (Some(path), Some(orig)) => {
                let text = std::str::from_utf8(&orig)
                    .map_err(|e| DocxEditError::malformed(&path, e.valid_up_to(), "not UTF-8"))?;
                let updated = splice_numbering_xml(&path, text, &abstracts_joined, &nums_joined)?;
                (path, true, updated.into_bytes())
            }
            _ => {
                let strict = old_pkg.main_part()?.tree.strict;
                let w_uri = if strict { STRICT_WORD_URI } else { WORD_URI };
                let xml = concat_parts(&[
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
                    "<w:numbering xmlns:w=\"",
                    w_uri,
                    "\">",
                    &abstracts_joined,
                    &nums_joined,
                    "</w:numbering>",
                ]);
                (NUMBERING_PART.to_owned(), false, xml.into_bytes())
            }
        };
        let mut out = budget.part(&path, &[]);
        out.push(&bytes)?;
        let bytes = out.into_bytes();
        Ok(vec![PartEdit {
            path,
            kind: PartKind::Other,
            source_bytes: existed.then_some(&[][..]),
            base: &[],
            bytes,
            origins: Vec::new(),
        }])
    }
}

fn references_missing_pic_bullet(abs_xml: &str, existing: &BTreeSet<String>) -> bool {
    let mut scanner = Scanner::new(abs_xml.as_bytes());
    while let Ok(token) = scanner.read() {
        let body = abs_xml.get(token.body.clone()).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                if local(qname) == "lvlPicBulletId"
                    && let Some((val, _)) = find_attr(body, token.body.start, qname.len(), "val")
                    && !existing.contains(val)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

pub(super) fn rewrite_first_attr(xml: &str, attr_local: &str, new_val: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let token = scanner
        .read()
        .map_err(|e| DocxEditError::malformed(NUMBERING_PART, 0, e.message()))?;
    let body = xml.get(token.body.clone()).unwrap_or_default();
    let (qname, _) = xml_scan::split_name(body);
    let Some((_, range)) = find_attr(body, token.body.start, qname.len(), attr_local) else {
        return Err(DocxEditError::malformed(
            NUMBERING_PART,
            0,
            "missing numbering identifier attribute",
        ));
    };
    Ok(concat_parts(&[
        xml.get(..range.start).unwrap_or_default(),
        new_val,
        xml.get(range.end..).unwrap_or_default(),
    ]))
}

fn rewrite_num_entry(xml: &str, new_num_id: &str, new_abs_id: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut num_id_range: Option<Range<usize>> = None;
    let mut abs_val_range: Option<Range<usize>> = None;
    let mut depth = 0usize;
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(NUMBERING_PART, start, e.message()))?;
        let body = xml.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 0 && loc == "num" {
                    num_id_range =
                        find_attr(body, body_start, qname.len(), "numId").map(|(_, r)| r);
                } else if depth == 1 && loc == "abstractNumId" {
                    abs_val_range = find_attr(body, body_start, qname.len(), "val").map(|(_, r)| r);
                }
                if token.kind == Kind::Start {
                    depth += 1;
                }
            }
            Kind::End => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let Some(r1) = num_id_range else {
        return Err(DocxEditError::malformed(
            NUMBERING_PART,
            0,
            "missing w:numId",
        ));
    };
    let mut edits = vec![(r1, new_num_id)];
    if let Some(r2) = abs_val_range {
        edits.push((r2, new_abs_id));
    }
    edits.sort_cold_by_key(|(r, _)| r.start);
    let mut out = String::with_capacity(xml.len() + 16);
    let mut cursor = 0usize;
    for (r, val) in edits {
        out.push_str(xml.get(cursor..r.start).unwrap_or_default());
        out.push_str(val);
        cursor = r.end;
    }
    out.push_str(xml.get(cursor..).unwrap_or_default());
    Ok(out)
}

fn splice_numbering_xml(path: &str, text: &str, abstracts: &str, nums: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(text.as_bytes());
    let mut depth = 0usize;
    let mut first_num_start: Option<usize> = None;
    let mut first_mac_start: Option<usize> = None;
    let mut root_end_start: Option<usize> = None;
    let mut root_empty_slash: Option<usize> = None;
    let mut root_name: Option<String> = None;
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
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 0 {
                    root_name = Some(qname.to_owned());
                } else if depth == 1 {
                    if loc == "num" && first_num_start.is_none() {
                        first_num_start = Some(start);
                    } else if loc == "numIdMacAtCleanup" && first_mac_start.is_none() {
                        first_mac_start = Some(start);
                    }
                }
                depth += 1;
            }
            Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 0 {
                    root_name = Some(qname.to_owned());
                    root_empty_slash = Some(end.saturating_sub(2));
                } else if depth == 1 {
                    if loc == "num" && first_num_start.is_none() {
                        first_num_start = Some(start);
                    } else if loc == "numIdMacAtCleanup" && first_mac_start.is_none() {
                        first_mac_start = Some(start);
                    }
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
    if let (Some(slash), Some(name)) = (root_empty_slash, root_name) {
        return Ok(concat_parts(&[
            text.get(..slash).unwrap_or_default(),
            ">",
            abstracts,
            nums,
            "</",
            &name,
            ">",
            text.get(slash + 2..).unwrap_or_default(),
        ]));
    }
    let Some(root_end) = root_end_start else {
        return Err(DocxEditError::malformed(path, 0, "missing numbering root"));
    };
    let nums_pos = first_mac_start.unwrap_or(root_end);
    let abs_pos = first_num_start.unwrap_or(nums_pos);
    let mut out = String::with_capacity(text.len() + abstracts.len() + nums.len());
    out.push_str(text.get(..abs_pos).unwrap_or_default());
    out.push_str(abstracts);
    out.push_str(text.get(abs_pos..nums_pos).unwrap_or_default());
    out.push_str(nums);
    out.push_str(text.get(nums_pos..).unwrap_or_default());
    Ok(out)
}
