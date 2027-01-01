use std::ops::Range;

use weavon_archive::opc::{rels_part_for, resolve_target};
use weavon_archive::xml::{XmlOptions, parse as parse_xml};
use weavon_archive::zip::ArchiveLimits;
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::{Package, PartKind, xml_limits};
use super::super::output::{Budget, concat_parts, push_parts, push_u64};
use super::super::publish::PartEdit;
use super::super::scan::{STRICT_WORD_URI, WORD_URI};
use super::inspect::{
    add_unique_str, append_canonical_tag, apply_str_edits, decode_xml_attr, expand_empty_tag,
    find_attr, has_str, kv_get, kv_set, local, patch_err_cold, patch_err_parts, push_part_edit,
    push_xml_ref, read_token, splice_str, utf8_str,
};
use super::media::MediaBinder;

const NUMBERING_PART: &str = "word/numbering.xml";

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
    abstract_nums: Vec<(String, String)>,
    nums: Vec<(String, NumEntry)>,
    pic_bullets: Vec<String>,
    max_abstract_id: i64,
    max_num_id: i64,
}

impl NumberingIndex {
    pub(super) fn load(pkg: &mut Package<'_>, limits: ArchiveLimits) -> EditResult<Self> {
        let main = pkg.main_part()?.path.clone();
        let mut rel_path = None;
        if let Some(rels) = pkg.relationships(&rels_part_for(&main))? {
            for rel in rels {
                if !rel.external && rel.kind.ends_with("/numbering") {
                    rel_path = resolve_target(&main, &rel.target);
                    break;
                }
            }
        }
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
        let text = utf8_str(&raw_bytes, &path)?;
        parse_xml(text, &xml_limits(limits), XmlOptions::default())
            .map_err(|err| DocxEditError::malformed(&path, 0, &err.to_string()))?;
        let mut index = Self {
            part_path: Some(path.clone()),
            raw_bytes: Some(raw_bytes.clone()),
            ..Self::default()
        };
        index.parse(&path, text)?;
        Ok(index)
    }

    #[inline(never)]
    fn parse(&mut self, path: &str, text: &str) -> EditResult<()> {
        let mut scanner = Scanner::new(text.as_bytes());
        let mut depth = 0usize;
        let mut cur_abstract: Option<(usize, String)> = None;
        let mut cur_num: Option<(usize, String, Option<String>)> = None;
        loop {
            let start = scanner.position();
            let token = read_token(&mut scanner, path)?;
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
                                    add_unique_str(
                                        &mut self.pic_bullets,
                                        decode_xml_attr(id).into_owned(),
                                    );
                                }
                            }
                            "abstractNum" => {
                                if let Some((id, _)) =
                                    find_attr(body, body_start, qname.len(), "abstractNumId")
                                {
                                    let id = decode_xml_attr(id);
                                    if let Ok(n) = id.parse::<i64>() {
                                        self.max_abstract_id = self.max_abstract_id.max(n);
                                    }
                                    if is_start {
                                        cur_abstract = Some((start, id.into_owned()));
                                    } else {
                                        kv_set(
                                            &mut self.abstract_nums,
                                            id.into_owned(),
                                            text[start..end].to_owned(),
                                        );
                                    }
                                }
                            }
                            "num" => {
                                if let Some((id, _)) =
                                    find_attr(body, body_start, qname.len(), "numId")
                                {
                                    let id = decode_xml_attr(id);
                                    if let Ok(n) = id.parse::<i64>() {
                                        self.max_num_id = self.max_num_id.max(n);
                                    }
                                    if is_start {
                                        cur_num = Some((start, id.into_owned(), None));
                                    } else {
                                        self.insert_num(
                                            id.into_owned(),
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
                        *abs_ref = Some(decode_xml_attr(val).into_owned());
                    }
                    if is_start {
                        depth += 1;
                    }
                }
                Kind::End => {
                    depth = depth.saturating_sub(1);
                    if depth == 1 {
                        if let Some((a_start, id)) = cur_abstract.take() {
                            kv_set(&mut self.abstract_nums, id, text[a_start..end].to_owned());
                        }
                        if let Some((n_start, id, abstract_num_id)) = cur_num.take() {
                            self.insert_num(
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

    fn insert_num(&mut self, id: String, entry: NumEntry) {
        if let Some((_, slot)) = self.nums.iter_mut().find(|(k, _)| *k == id) {
            *slot = entry;
        } else {
            self.nums.push((id, entry));
        }
    }

    fn get_num(&self, id: &str) -> Option<&NumEntry> {
        self.nums.iter().find(|(k, _)| k == id).map(|(_, v)| v)
    }

    pub(super) fn effective(&self, num_id: Option<&str>) -> EffectiveNum {
        let Some(id) = num_id else {
            return EffectiveNum::None;
        };
        if id == "0" {
            return EffectiveNum::ExplicitZero;
        }
        let Some(entry) = self.get_num(id) else {
            return EffectiveNum::Unresolved(id.to_owned());
        };
        let Some(abs_id) = entry.abstract_num_id.as_deref() else {
            return EffectiveNum::Unresolved(id.to_owned());
        };
        let Some(abs_xml) = kv_get(&self.abstract_nums, abs_id) else {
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
                    append_canonical_tag(
                        out,
                        loc,
                        body,
                        qname.len(),
                        &["abstractNumId", "numId"],
                        &["rsid"],
                        is_start,
                    );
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
                    let loc = local(xml_scan::end_name(body));
                    push_parts(out, &["</", loc, ">"]);
                }
            }
            Kind::Text | Kind::CData if skip_depth.is_none() => {
                text_buf.push_str(&xml_scan::normalize_text(body));
            }
            Kind::Reference if skip_depth.is_none() => push_xml_ref(&mut text_buf, body),
            _ => {}
        }
    }
}

pub(super) struct NumberingBinder {
    old_index: NumberingIndex,
    new_index: NumberingIndex,
    bound: Vec<(String, String)>,
    claimed_old: Vec<String>,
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
            bound: Vec::new(),
            claimed_old: Vec::new(),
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

    #[inline(never)]
    pub(super) fn plan_bindings(
        &mut self,
        votes: &[(&str, &str, usize, usize)],
        active_new_ids: &[&str],
    ) {
        let mut candidates: Vec<(&str, &str, usize, usize)> = Vec::new();
        for &(new_id, old_id, retained_count, modify_count) in votes {
            if new_id == "0" || old_id == "0" {
                continue;
            }
            let EffectiveNum::Defined(new_digest) = self.new_index.effective(Some(new_id)) else {
                continue;
            };
            if self.old_index.effective(Some(old_id)) != EffectiveNum::Defined(new_digest) {
                continue;
            }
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
            if kv_get(&self.bound, new_id).is_none() && !has_str(&self.claimed_old, old_id) {
                kv_set(&mut self.bound, new_id.to_owned(), old_id.to_owned());
                add_unique_str(&mut self.claimed_old, old_id.to_owned());
            }
        }
        for &new_id in active_new_ids {
            if new_id == "0" || kv_get(&self.bound, new_id).is_some() {
                continue;
            }
            let EffectiveNum::Defined(new_digest) = self.new_index.effective(Some(new_id)) else {
                continue;
            };
            if !has_str(&self.claimed_old, new_id)
                && self.old_index.effective(Some(new_id)) == EffectiveNum::Defined(new_digest)
            {
                kv_set(&mut self.bound, new_id.to_owned(), new_id.to_owned());
                add_unique_str(&mut self.claimed_old, new_id.to_owned());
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
        kv_get(&self.bound, new_id) != Some(old_id)
    }

    #[inline(never)]
    pub(super) fn bind_num(&mut self, new_num_id: &str, part_path: &str) -> EditResult<String> {
        if new_num_id == "0" {
            return Ok("0".to_owned());
        }
        if let Some(existing) = kv_get(&self.bound, new_num_id) {
            return Ok(existing.to_owned());
        }
        let new_eff = self.new_index.effective(Some(new_num_id));
        let EffectiveNum::Defined(new_digest) = new_eff else {
            return Err(patch_err_parts(
                part_path,
                &[
                    crate::cold::get(crate::cold::DIFF_NUM_MISSING),
                    " ",
                    new_num_id,
                    " is missing",
                ],
            ));
        };
        if !has_str(&self.claimed_old, new_num_id)
            && self.old_index.effective(Some(new_num_id)) == EffectiveNum::Defined(new_digest)
        {
            kv_set(
                &mut self.bound,
                new_num_id.to_owned(),
                new_num_id.to_owned(),
            );
            add_unique_str(&mut self.claimed_old, new_num_id.to_owned());
            return Ok(new_num_id.to_owned());
        }
        let entry = self.new_index.get_num(new_num_id).ok_or_else(|| {
            DocxEditError::verify_box(
                Some(part_path),
                crate::cold::get(crate::cold::DIFF_MISSING_NUM_ENTRY),
            )
        })?;
        let abs_id = entry.abstract_num_id.as_deref().ok_or_else(|| {
            DocxEditError::verify_box(
                Some(part_path),
                crate::cold::get(crate::cold::DIFF_MISSING_ABS_REF),
            )
        })?;
        let abs_xml = kv_get(&self.new_index.abstract_nums, abs_id).ok_or_else(|| {
            DocxEditError::verify_box(
                Some(part_path),
                crate::cold::get(crate::cold::DIFF_MISSING_ABS_DEF),
            )
        })?;
        if references_missing_pic_bullet(abs_xml, &self.old_index.pic_bullets) {
            return Err(patch_err_cold(part_path, crate::cold::DIFF_PIC_BULLET));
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

        kv_set(
            &mut self.bound,
            new_num_id.to_owned(),
            target_num_str.clone(),
        );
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
        let rel_type = crate::cold::get(if strict {
            crate::cold::REL_NUMBERING_STRICT
        } else {
            crate::cold::REL_NUMBERING
        });
        media.bind_part_rel(old_pkg, &main_path, rel_type, NUMBERING_PART)?;
        media.add_content_type_override(
            "/word/numbering.xml",
            crate::cold::get(crate::cold::MIME_NUMBERING),
        );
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
                let text = utf8_str(&orig, &path)?;
                let updated = splice_numbering_xml(&path, text, &abstracts_joined, &nums_joined)?;
                (path, true, updated.into_bytes())
            }
            _ => {
                let strict = old_pkg.main_part()?.tree.strict;
                let w_uri = if strict { STRICT_WORD_URI } else { WORD_URI };
                let xml = concat_parts(&[
                    crate::cold::get(crate::cold::XML_DECL_STANDALONE),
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
        let mut edits = Vec::with_capacity(1);
        push_part_edit(
            &mut edits,
            budget,
            path,
            PartKind::Other,
            existed.then_some(&[][..]),
            &bytes,
        )?;
        Ok(edits)
    }
}

fn references_missing_pic_bullet(abs_xml: &str, existing: &[String]) -> bool {
    let mut scanner = Scanner::new(abs_xml.as_bytes());
    while let Ok(token) = scanner.read() {
        let body = abs_xml.get(token.body.clone()).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                if local(qname) == "lvlPicBulletId"
                    && let Some((val, _)) = find_attr(body, token.body.start, qname.len(), "val")
                    && !has_str(existing, decode_xml_attr(val).as_ref())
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
    let token = read_token(&mut scanner, NUMBERING_PART)?;
    let body = xml.get(token.body.clone()).unwrap_or_default();
    let (qname, _) = xml_scan::split_name(body);
    let Some((_, range)) = find_attr(body, token.body.start, qname.len(), attr_local) else {
        return Err(DocxEditError::malformed(
            NUMBERING_PART,
            0,
            crate::cold::get(crate::cold::DIFF_MISSING_NUM_ATTR),
        ));
    };
    Ok(splice_str(xml, range, new_val))
}

fn rewrite_num_entry(xml: &str, new_num_id: &str, new_abs_id: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut num_id_range: Option<Range<usize>> = None;
    let mut abs_val_range: Option<Range<usize>> = None;
    let mut depth = 0usize;
    loop {
        let token = read_token(&mut scanner, NUMBERING_PART)?;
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
            crate::cold::get(crate::cold::DIFF_MISSING_NUM_ID),
        ));
    };
    let mut edits = vec![(r1, new_num_id.to_owned())];
    if let Some(r2) = abs_val_range {
        edits.push((r2, new_abs_id.to_owned()));
    }
    edits.sort_cold_by_key(|(r, _)| r.start);
    Ok(apply_str_edits(xml, edits))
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
        let token = read_token(&mut scanner, path)?;
        let end = scanner.position();
        let body = text.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 0 {
                    root_name = Some(qname.to_owned());
                    if token.kind == Kind::Empty {
                        root_empty_slash = Some(end.saturating_sub(2));
                    }
                } else if depth == 1 {
                    if loc == "num" && first_num_start.is_none() {
                        first_num_start = Some(start);
                    } else if loc == "numIdMacAtCleanup" && first_mac_start.is_none() {
                        first_mac_start = Some(start);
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
    if let (Some(slash), Some(name)) = (root_empty_slash, root_name) {
        return Ok(expand_empty_tag(
            text,
            slash,
            &name,
            &concat_parts(&[abstracts, nums]),
        ));
    }
    let Some(root_end) = root_end_start else {
        return Err(DocxEditError::malformed(
            path,
            0,
            crate::cold::get(crate::cold::DIFF_MISSING_NUM_ROOT),
        ));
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
