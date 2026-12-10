//! OOXML `numbering.xml` parsing for bullet, task, and ordered lists.

use std::cell::RefCell;
use std::collections::HashMap;

use weavon_archive::xml::{XmlError, XmlLimits};
use weavon_ast::{ListNumberDelim, ListNumberStyle, Text};

use crate::ns::DocxNs;
use crate::symbol::decode_symbol;
use crate::xml::{
    CompactDoc, ElemRef, FULL_PARSE_COST_PER_BYTE, MAX_INDEX, decode_owned_utf8,
    first_invalid_xml_char, load_u64_slice, prolog_has_doctype,
};

/// Maximum dense lookup table size for numeric `w:numId` values before falling back to a map.
const MAX_DENSE_NUM_IDS: usize = 16_384;

/// Definition of a single numbering level (`w:lvl`).
#[derive(Debug, Clone)]
pub struct LevelDef {
    /// Starting number (`w:start/@w:val`, default `1`).
    pub start: i64,
    /// Number format (`w:numFmt/@w:val`, e.g. `bullet`, `decimal`, `lowerRoman`).
    pub num_fmt: Option<Text>,
    /// Level format text (`w:lvlText/@w:val`, e.g. `%1.`, `(%1)`, `%1)`).
    pub lvl_text: Text,
    /// Optional font on the level marker (`w:rPr/w:rFonts`).
    pub font: Option<Text>,
    /// Optional paragraph style linked to this level (`w:pStyle/@w:val`).
    pub p_style: Option<Text>,
    /// Left indent of the level (`w:pPr/w:ind/@w:left`), in twips.
    pub indent: Option<i64>,
}

/// Concrete list marker kind resolved from `numbering.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    /// Unordered bullet list (with optional task-list checkbox prefix `☐` / `☒`).
    Bullet {
        /// Optional task-list checkbox string (`☐` or `☒`).
        checkbox: Option<&'static str>,
    },
    /// Ordered list with `(start, style, delim)`.
    Ordered {
        /// Starting number.
        start: i64,
        /// Numbering style.
        style: ListNumberStyle,
        /// Delimiter style.
        delim: ListNumberDelim,
    },
}

/// Complete list-level info resolved in a single lookup.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ResolvedListItem<'a> {
    pub kind: ListKind,
    pub abstract_id: &'a str,
    pub indent: Option<i64>,
    pub has_start_override: bool,
}

#[derive(Debug, Clone)]
struct NumOverride {
    start_override: Option<i64>,
    lvl_override: Option<LevelDef>,
}

#[derive(Debug, Clone)]
struct NumDef {
    abstract_num_id: Text,
    overrides: Vec<(i64, NumOverride)>,
}

impl NumDef {
    #[inline]
    fn get_override(&self, ilvl: i64) -> Option<&NumOverride> {
        self.overrides
            .iter()
            .find_map(|(k, v)| (*k == ilvl).then_some(v))
    }
}

#[derive(Debug, Clone, Default)]
struct EagerNumbering {
    abstract_nums: HashMap<Text, Vec<(i64, LevelDef)>>,
    nums: HashMap<Text, NumDef>,
    style_to_num: HashMap<Text, (Text, i64)>,
}

const NO_FAST_START_OV: i32 = i32::MIN;

#[derive(Debug, Clone, Copy)]
struct NumIndexEntry {
    abs_start: u32,
    abs_end: u32,
    ov_start: u32,
    ov_end: u32,
    fast_starts: [i32; 2],
    simple_overrides: bool,
}

impl NumIndexEntry {
    const EMPTY: Self = Self {
        abs_start: u32::MAX,
        abs_end: 0,
        ov_start: 0,
        ov_end: 0,
        fast_starts: [NO_FAST_START_OV; 2],
        simple_overrides: false,
    };

    #[inline(always)]
    fn is_present(self) -> bool {
        self.abs_start != u32::MAX
    }
}

#[derive(Debug, Clone, Default)]
struct ParsedOverrides {
    start_0_8: [Option<i64>; 9],
    has_lvl_mask: u16,
    extra: Vec<(i64, NumOverride)>,
}

impl ParsedOverrides {
    #[inline]
    fn start_override(&self, ilvl: i64) -> Option<i64> {
        if (0..=8).contains(&ilvl) {
            self.start_0_8[ilvl as usize]
        } else {
            self.extra
                .iter()
                .find_map(|(k, v)| (*k == ilvl).then_some(v.start_override))
                .flatten()
        }
    }

    #[inline]
    fn lvl_override(&self, ilvl: i64) -> Option<&LevelDef> {
        if (0..=8).contains(&ilvl) && (self.has_lvl_mask & (1u16 << ilvl)) == 0 {
            return None;
        }
        self.extra
            .iter()
            .find_map(|(k, v)| (*k == ilvl).then_some(v.lvl_override.as_ref()))
            .flatten()
    }

    fn insert(&mut self, ilvl: i64, start_override: Option<i64>, lvl_override: Option<LevelDef>) {
        if (0..=8).contains(&ilvl) {
            let idx = ilvl as usize;
            self.start_0_8[idx] = start_override;
            let bit = 1u16 << idx;
            if let Some(lvl) = lvl_override {
                self.has_lvl_mask |= bit;
                let entry = NumOverride {
                    start_override,
                    lvl_override: Some(lvl),
                };
                if let Some((_, existing)) = self.extra.iter_mut().find(|(k, _)| *k == ilvl) {
                    *existing = entry;
                } else {
                    self.extra.push((ilvl, entry));
                }
            } else if (self.has_lvl_mask & bit) != 0 {
                self.has_lvl_mask &= !bit;
                if let Some(pos) = self.extra.iter().position(|(k, _)| *k == ilvl) {
                    self.extra.swap_remove(pos);
                }
            }
        } else {
            let entry = NumOverride {
                start_override,
                lvl_override,
            };
            if let Some((_, existing)) = self.extra.iter_mut().find(|(k, _)| *k == ilvl) {
                *existing = entry;
            } else {
                self.extra.push((ilvl, entry));
            }
        }
    }
}

#[derive(Debug, Default)]
struct LazyOverrideCache {
    dense_slots: Vec<u32>,
    sparse_slots: HashMap<u32, u32>,
    parsed: Vec<ParsedOverrides>,
}

#[derive(Debug)]
struct LazyNumbering {
    source: String,
    abstract_nums: HashMap<Text, Vec<(i64, LevelDef)>>,
    dense_base: u32,
    dense_nums: Vec<NumIndexEntry>,
    sparse_nums: HashMap<Text, NumIndexEntry>,
    style_to_num: HashMap<Text, (Text, i64)>,
    cache: RefCell<LazyOverrideCache>,
}

impl LazyNumbering {
    #[inline]
    fn lookup_entry(&self, num_id: &str) -> Option<(Option<usize>, NumIndexEntry)> {
        if !self.dense_nums.is_empty()
            && let Some(id) = parse_ascii_u32(num_id)
            && id >= self.dense_base
        {
            let idx = (id - self.dense_base) as usize;
            if let Some(&entry) = self.dense_nums.get(idx)
                && entry.is_present()
            {
                return Some((Some(idx), entry));
            }
        }
        self.sparse_nums.get(num_id).copied().map(|e| (None, e))
    }

    fn resolve_full(&self, num_id: &str, ilvl: i64) -> Option<ResolvedListItem<'_>> {
        if num_id.len() == 1 && num_id.as_bytes()[0] == b'0' {
            return None;
        }
        let (dense_idx, entry) = self.lookup_entry(num_id)?;
        let abs_id = &self.source[entry.abs_start as usize..entry.abs_end as usize];
        let abs_levels = self.abstract_nums.get(abs_id)?;
        if (ilvl == 0 || ilvl == 1) && entry.simple_overrides {
            let lvl = find_abs_level(abs_levels, ilvl)?;
            let raw = entry.fast_starts[ilvl as usize];
            let start_ov = (raw != NO_FAST_START_OV).then_some(i64::from(raw));
            let start = start_ov.unwrap_or(lvl.start);
            let kind = resolve_level_kind(lvl, start)?;
            return Some(ResolvedListItem {
                kind,
                abstract_id: abs_id,
                indent: lvl.indent,
                has_start_override: start_ov.is_some(),
            });
        }
        let mut cache = self.cache.borrow_mut();
        let ov_slot = if entry.ov_start < entry.ov_end {
            Some(self.ensure_overrides_cached(&mut cache, dense_idx, entry))
        } else {
            None
        };
        let ov = ov_slot.map(|idx| &cache.parsed[idx]);
        let start_ov = ov.and_then(|o| o.start_override(ilvl));
        let lvl = ov
            .and_then(|o| o.lvl_override(ilvl))
            .or_else(|| find_abs_level(abs_levels, ilvl))?;
        let start = start_ov.unwrap_or(lvl.start);
        let kind = resolve_level_kind(lvl, start)?;
        Some(ResolvedListItem {
            kind,
            abstract_id: abs_id,
            indent: lvl.indent,
            has_start_override: start_ov.is_some(),
        })
    }

    fn ensure_overrides_cached(
        &self,
        cache: &mut LazyOverrideCache,
        dense_idx: Option<usize>,
        entry: NumIndexEntry,
    ) -> usize {
        if let Some(idx) = dense_idx {
            if cache.dense_slots.is_empty() {
                cache.dense_slots.resize(self.dense_nums.len(), u32::MAX);
            }
            let existing = cache.dense_slots[idx];
            if existing != u32::MAX {
                existing as usize
            } else {
                let parsed = parse_overrides_slice(
                    &self.source[entry.ov_start as usize..entry.ov_end as usize],
                );
                let pos = cache.parsed.len() as u32;
                cache.parsed.push(parsed);
                cache.dense_slots[idx] = pos;
                pos as usize
            }
        } else if let Some(&existing) = cache.sparse_slots.get(&entry.ov_start) {
            existing as usize
        } else {
            let parsed =
                parse_overrides_slice(&self.source[entry.ov_start as usize..entry.ov_end as usize]);
            let pos = cache.parsed.len() as u32;
            cache.parsed.push(parsed);
            cache.sparse_slots.insert(entry.ov_start, pos);
            pos as usize
        }
    }

    #[cfg(test)]
    fn abstract_id(&self, num_id: &str) -> Option<&str> {
        let (_, entry) = self.lookup_entry(num_id)?;
        Some(&self.source[entry.abs_start as usize..entry.abs_end as usize])
    }

    #[cfg(test)]
    fn indent(&self, num_id: &str, ilvl: i64) -> Option<i64> {
        if num_id.len() == 1 && num_id.as_bytes()[0] == b'0' {
            return None;
        }
        let (dense_idx, entry) = self.lookup_entry(num_id)?;
        let abs_id = &self.source[entry.abs_start as usize..entry.abs_end as usize];
        let abs_levels = self.abstract_nums.get(abs_id)?;
        let mut cache = self.cache.borrow_mut();
        if entry.ov_start < entry.ov_end {
            let slot = self.ensure_overrides_cached(&mut cache, dense_idx, entry);
            if let Some(lvl) = cache.parsed[slot].lvl_override(ilvl) {
                return lvl.indent;
            }
        }
        find_abs_level(abs_levels, ilvl)?.indent
    }

    #[cfg(test)]
    fn has_start_override(&self, num_id: &str, ilvl: i64) -> bool {
        let Some((dense_idx, entry)) = self.lookup_entry(num_id) else {
            return false;
        };
        if (ilvl == 0 || ilvl == 1) && entry.simple_overrides {
            return entry.fast_starts[ilvl as usize] != NO_FAST_START_OV;
        }
        if entry.ov_start >= entry.ov_end {
            return false;
        }
        let mut cache = self.cache.borrow_mut();
        let slot = self.ensure_overrides_cached(&mut cache, dense_idx, entry);
        cache.parsed[slot].start_override(ilvl).is_some()
    }
}

#[derive(Debug, Default)]
enum NumberingInner {
    #[default]
    Empty,
    Eager(EagerNumbering),
    Lazy(Box<LazyNumbering>),
}

/// Parsed `word/numbering.xml` definitions.
#[derive(Debug, Default)]
pub struct Numbering {
    inner: NumberingInner,
}

impl Numbering {
    /// Parses `word/numbering.xml` directly from UTF-8 XML bytes using a lazy
    /// byte-range index for `<w:num>` entries, falling back to full DOM parsing
    /// for DTDs, entities, tight budgets, or non-standard namespace prefixes.
    pub fn parse_bytes(bytes: Vec<u8>, limits: &XmlLimits) -> Result<Self, XmlError> {
        let (source, start_offset) = decode_owned_utf8(bytes)?;
        let content = &source[start_offset..];
        let fast = source.len() <= MAX_INDEX
            && first_invalid_xml_char(content).is_none()
            && !prolog_has_doctype(content)
            && content.len() <= limits.max_attr_bytes
            && content.len().saturating_mul(FULL_PARSE_COST_PER_BYTE) <= limits.remaining();
        let source = if fast {
            let size = source.len();
            match try_parse_lazy(source, start_offset, limits) {
                Ok(inner) => {
                    limits.commit(size);
                    return Ok(Self { inner });
                }
                Err(source) => source,
            }
        } else {
            source
        };
        CompactDoc::parse_owned(source, start_offset, limits).map(|doc| Self::parse(&doc))
    }

    /// Parses `numbering.xml` from an already-parsed [`CompactDoc`].
    pub fn parse(doc: &CompactDoc) -> Self {
        let ns = DocxNs::from_doc(doc);
        let root = doc.root();
        let mut out = EagerNumbering::default();

        for abs in ns.w_children(root, "abstractNum") {
            let Some(abs_id) = ns.w_attr(abs, "abstractNumId") else {
                continue;
            };
            let mut levels: Vec<(i64, LevelDef)> = Vec::new();
            for lvl in ns.w_children(abs, "lvl") {
                if let Some((ilvl, def)) = parse_lvl(lvl, &ns) {
                    if let Some((_, existing)) = levels.iter_mut().find(|(k, _)| *k == ilvl) {
                        *existing = def;
                    } else {
                        levels.push((ilvl, def));
                    }
                }
            }
            out.abstract_nums.insert(Text::from(abs_id), levels);
        }

        for num in ns.w_children(root, "num") {
            let Some(num_id) = ns.w_attr(num, "numId") else {
                continue;
            };
            let mut abs_id: Option<&str> = None;
            let mut overrides: Vec<(i64, NumOverride)> = Vec::new();
            for child in num.elements() {
                if !ns.in_w(child) {
                    continue;
                }
                match child.local() {
                    "abstractNumId" if abs_id.is_none() => {
                        abs_id = ns.w_attr(child, "val");
                    }
                    "lvlOverride" => {
                        let Some(ilvl) =
                            ns.w_attr(child, "ilvl").and_then(|s| s.parse::<i64>().ok())
                        else {
                            continue;
                        };
                        let mut start_override = None;
                        let mut lvl_override = None;
                        for oc in child.elements() {
                            if !ns.in_w(oc) {
                                continue;
                            }
                            match oc.local() {
                                "startOverride" if start_override.is_none() => {
                                    start_override =
                                        ns.w_attr(oc, "val").and_then(|s| s.parse::<i64>().ok());
                                }
                                "lvl" if lvl_override.is_none() => {
                                    lvl_override = parse_lvl(oc, &ns).map(|(_, d)| d);
                                }
                                _ => {}
                            }
                        }
                        let entry = NumOverride {
                            start_override,
                            lvl_override,
                        };
                        if let Some((_, existing)) = overrides.iter_mut().find(|(k, _)| *k == ilvl)
                        {
                            *existing = entry;
                        } else {
                            overrides.push((ilvl, entry));
                        }
                    }
                    _ => {}
                }
            }
            let Some(abs_id) = abs_id else {
                continue;
            };
            if let Some(levels) = out.abstract_nums.get(abs_id) {
                for (ilvl, lvl) in levels {
                    if let Some(ps) = &lvl.p_style {
                        out.style_to_num
                            .entry(ps.clone())
                            .or_insert_with(|| (Text::from(num_id), *ilvl));
                    }
                }
            }
            out.nums.insert(
                Text::from(num_id),
                NumDef {
                    abstract_num_id: Text::from(abs_id),
                    overrides,
                },
            );
        }
        Self {
            inner: NumberingInner::Eager(out),
        }
    }

    /// Looks up a `(numId, ilvl)` linked to a paragraph style via `w:lvl/w:pStyle`.
    #[inline]
    pub fn by_style_id(&self, style_id: &str) -> Option<(&str, i64)> {
        let map = match &self.inner {
            NumberingInner::Empty => return None,
            NumberingInner::Eager(e) => &e.style_to_num,
            NumberingInner::Lazy(l) => &l.style_to_num,
        };
        if map.is_empty() {
            return None;
        }
        map.get(style_id).map(|(n, i)| (n.as_str(), *i))
    }

    /// Returns the left indent of the level `(num_id, ilvl)`, in twips.
    #[cfg(test)]
    pub fn indent(&self, num_id: &str, ilvl: i64) -> Option<i64> {
        match &self.inner {
            NumberingInner::Empty => None,
            NumberingInner::Eager(e) => e.level(num_id, ilvl)?.0.indent,
            NumberingInner::Lazy(l) => l.indent(num_id, ilvl),
        }
    }

    /// Resolves `(num_id, ilvl)` to full list info (`kind`, `abstract_id`, `indent`,
    /// `has_start_override`) in a single lookup.
    #[inline]
    pub(crate) fn resolve_full(&self, num_id: &str, ilvl: i64) -> Option<ResolvedListItem<'_>> {
        match &self.inner {
            NumberingInner::Empty => None,
            NumberingInner::Eager(e) => {
                if num_id == "0" {
                    return None;
                }
                let num = e.nums.get(num_id)?;
                let abs = e.abstract_nums.get(&num.abstract_num_id)?;
                let ov = num.get_override(ilvl);
                let lvl = ov
                    .and_then(|o| o.lvl_override.as_ref())
                    .or_else(|| find_abs_level(abs, ilvl))?;
                let start_ov = ov.and_then(|o| o.start_override);
                let start = start_ov.unwrap_or(lvl.start);
                let kind = resolve_level_kind(lvl, start)?;
                Some(ResolvedListItem {
                    kind,
                    abstract_id: num.abstract_num_id.as_str(),
                    indent: lvl.indent,
                    has_start_override: start_ov.is_some(),
                })
            }
            NumberingInner::Lazy(l) => l.resolve_full(num_id, ilvl),
        }
    }

    /// Resolves `(num_id, ilvl)` to a [`ListKind`]. Returns `None` if `num_id`
    /// is `"0"` (explicitly no list), unknown, or has `numFmt="none"`.
    #[cfg(test)]
    pub fn resolve(&self, num_id: &str, ilvl: i64) -> Option<ListKind> {
        self.resolve_full(num_id, ilvl).map(|r| r.kind)
    }

    /// Returns `true` if `(num_id, ilvl)` has an explicit `startOverride`.
    #[cfg(test)]
    pub fn has_start_override(&self, num_id: &str, ilvl: i64) -> bool {
        match &self.inner {
            NumberingInner::Empty => false,
            NumberingInner::Eager(e) => e
                .nums
                .get(num_id)
                .and_then(|n| n.get_override(ilvl))
                .is_some_and(|o| o.start_override.is_some()),
            NumberingInner::Lazy(l) => l.has_start_override(num_id, ilvl),
        }
    }

    /// Returns the shared numbering definition for a numbering instance.
    #[cfg(test)]
    pub fn abstract_id(&self, num_id: &str) -> Option<&str> {
        match &self.inner {
            NumberingInner::Empty => None,
            NumberingInner::Eager(e) => e.nums.get(num_id).map(|n| n.abstract_num_id.as_str()),
            NumberingInner::Lazy(l) => l.abstract_id(num_id),
        }
    }
}

#[cfg(test)]
impl EagerNumbering {
    fn level(&self, num_id: &str, ilvl: i64) -> Option<(&LevelDef, Option<&NumOverride>)> {
        if num_id.len() == 1 && num_id.as_bytes()[0] == b'0' {
            return None;
        }
        let num = self.nums.get(num_id)?;
        let abs = self.abstract_nums.get(&num.abstract_num_id)?;
        let ov = num.get_override(ilvl);
        let lvl = ov
            .and_then(|o| o.lvl_override.as_ref())
            .or_else(|| find_abs_level(abs, ilvl))?;
        Some((lvl, ov))
    }
}

#[inline]
fn find_abs_level(abs: &[(i64, LevelDef)], ilvl: i64) -> Option<&LevelDef> {
    abs.iter()
        .find_map(|(k, v)| (*k == ilvl).then_some(v))
        .or_else(|| {
            (0..=8)
                .contains(&ilvl)
                .then(|| abs.iter().find_map(|(k, v)| (*k == 0).then_some(v)))
                .flatten()
        })
}

fn resolve_level_kind(lvl: &LevelDef, start: i64) -> Option<ListKind> {
    match lvl.num_fmt.as_deref()? {
        "none" => None,
        "bullet" => {
            // Whitespace-only bullet markers (e.g. `lvlText=" "`) represent
            // dummy/continuation items inside a list rather than new bullets.
            if lvl.lvl_text.trim().is_empty() {
                return None;
            }
            let checkbox = detect_checkbox(&lvl.lvl_text, lvl.font.as_deref());
            Some(ListKind::Bullet { checkbox })
        }
        fmt => {
            let style = match fmt {
                "decimal" | "decimalZero" => ListNumberStyle::Decimal,
                "lowerLetter" => ListNumberStyle::LowerAlpha,
                "upperLetter" => ListNumberStyle::UpperAlpha,
                "lowerRoman" => ListNumberStyle::LowerRoman,
                "upperRoman" => ListNumberStyle::UpperRoman,
                _ => ListNumberStyle::DefaultStyle,
            };
            let delim = parse_delimiter(&lvl.lvl_text);
            Some(ListKind::Ordered {
                start,
                style,
                delim,
            })
        }
    }
}

// ---------------------------------------------------------------------------
// Fast byte-range indexer and lazy `<w:num>` parser
// ---------------------------------------------------------------------------

#[inline(always)]
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

#[inline]
fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && is_ws(bytes[pos]) {
        pos += 1;
    }
    pos
}

#[inline]
fn parse_ascii_u32(s: &str) -> Option<u32> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 10 {
        return None;
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        // Leading zeros distinguish `"01"` from `"1"` as string keys.
        return None;
    }
    let mut val = 0u64;
    for &b in bytes {
        let d = b.wrapping_sub(b'0');
        if d > 9 {
            return None;
        }
        val = val * 10 + u64::from(d);
    }
    u32::try_from(val).ok()
}

#[inline]
fn parse_ascii_i64(s: &str) -> Option<i64> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 18 {
        return s.parse::<i64>().ok();
    }
    let (neg, digits) = match bytes[0] {
        b'-' => (true, &bytes[1..]),
        b'+' => (false, &bytes[1..]),
        _ => (false, bytes),
    };
    if digits.is_empty() {
        return None;
    }
    let mut val = 0i64;
    for &b in digits {
        let d = b.wrapping_sub(b'0');
        if d > 9 {
            return None;
        }
        val = val * 10 + i64::from(d);
    }
    Some(if neg { -val } else { val })
}

/// Scans an XML start tag's attributes starting at `pos` (just after the tag name).
/// Invokes `on_attr(name, val_start, val_end)` for each attribute.
/// Returns `Some((after_tag_pos, is_self_closing))` on clean attribute syntax without
/// `&` entities or `xmlns` (unless `allow_xmlns`), or `None` to trigger fallback.
fn scan_tag_attrs(
    bytes: &[u8],
    mut pos: usize,
    allow_xmlns: bool,
    mut on_attr: impl FnMut(&[u8], usize, usize) -> bool,
) -> Option<(usize, bool)> {
    let len = bytes.len();
    let mut first_key: Option<&[u8]> = None;
    let mut seen_inline: [&[u8]; 8] = [&[]; 8];
    let mut seen_len = 0usize;
    let mut seen_overflow: Vec<&[u8]> = Vec::new();
    loop {
        pos = skip_ws(bytes, pos);
        if pos >= len {
            return None;
        }
        let b = bytes[pos];
        if b == b'>' {
            return Some((pos + 1, false));
        }
        if b == b'/' {
            if pos + 1 < len && bytes[pos + 1] == b'>' {
                return Some((pos + 2, true));
            }
            return None;
        }
        let ks = pos;
        while pos < len {
            let kb = bytes[pos];
            if kb <= b'>' && matches!(kb, b' ' | b'\t' | b'\r' | b'\n' | b'=' | b'/' | b'>' | b'<')
            {
                break;
            }
            pos += 1;
        }
        let ke = pos;
        if ke == ks {
            return None;
        }
        let key = &bytes[ks..ke];
        if let Some(first) = first_key {
            if key == first
                || (seen_len > 0
                    && (seen_inline[..seen_len].contains(&key) || seen_overflow.contains(&key)))
            {
                return None;
            }
            if seen_len < seen_inline.len() {
                seen_inline[seen_len] = key;
                seen_len += 1;
            } else {
                seen_overflow.push(key);
            }
        } else {
            first_key = Some(key);
        }
        if !allow_xmlns
            && key.len() >= 5
            && key[0] == b'x'
            && &key[..5] == b"xmlns"
            && (key.len() == 5 || key[5] == b':')
        {
            return None;
        }
        pos = skip_ws(bytes, pos);
        if pos >= len || bytes[pos] != b'=' {
            return None;
        }
        pos = skip_ws(bytes, pos + 1);
        if pos >= len {
            return None;
        }
        let quote = bytes[pos];
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        pos += 1;
        let vs = pos;
        while pos < len {
            let vb = bytes[pos];
            if vb == quote {
                break;
            }
            if vb == b'&' || vb == b'<' {
                return None;
            }
            pos += 1;
        }
        if pos >= len {
            return None;
        }
        let ve = pos;
        pos += 1;
        if !on_attr(key, vs, ve) {
            return None;
        }
    }
}

type ByteSpan = (usize, usize);

/// Reads a single `w:local` (or unqualified `local`) attribute value span from a start tag.
#[inline]
fn scan_single_w_attr(
    bytes: &[u8],
    pos: usize,
    w_key: &[u8],
    plain_key: &[u8],
) -> Option<(usize, bool, Option<ByteSpan>)> {
    let mut qualified: Option<(usize, usize)> = None;
    let mut unqualified: Option<(usize, usize)> = None;
    let (after, empty) = scan_tag_attrs(bytes, pos, false, |key, vs, ve| {
        if key == w_key && qualified.is_none() {
            qualified = Some((vs, ve));
        } else if key == plain_key && unqualified.is_none() {
            unqualified = Some((vs, ve));
        }
        true
    })?;
    Some((after, empty, qualified.or(unqualified)))
}

#[inline]
fn read_tag_name(bytes: &[u8], start: usize) -> Option<(&[u8], usize)> {
    let len = bytes.len();
    if start >= len || matches!(bytes[start], b'!' | b'?') {
        return None;
    }
    let mut pos = start;
    while pos < len {
        let b = bytes[pos];
        if b <= b'>' {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>') {
                break;
            }
            if b == b'<' {
                return None;
            }
        }
        pos += 1;
    }
    (pos > start).then(|| (&bytes[start..pos], pos))
}

#[inline]
fn consume_close_tag(bytes: &[u8], pos: usize, expected: &[u8]) -> Option<usize> {
    let end = pos + expected.len();
    if end >= bytes.len() || &bytes[pos..end] != expected {
        return None;
    }
    let after = skip_ws(bytes, end);
    (after < bytes.len() && bytes[after] == b'>').then_some(after + 1)
}

/// Skips an arbitrary balanced element whose opening tag has already been consumed.
fn skip_balanced_element<'a>(
    bytes: &'a [u8],
    mut pos: usize,
    open_name: &'a [u8],
    max_depth: usize,
) -> Option<usize> {
    let limit = max_depth.min(32);
    if limit == 0 {
        return None;
    }
    let mut stack: [&'a [u8]; 32] = [b""; 32];
    stack[0] = open_name;
    let mut depth = 1usize;
    let len = bytes.len();
    while pos < len {
        // Advance to next '<'. Bail out on '&' so malformed entity references fall back.
        while pos < len && bytes[pos] != b'<' {
            if bytes[pos] == b'&' {
                return None;
            }
            pos += 1;
        }
        if pos + 1 >= len {
            return None;
        }
        if bytes[pos + 1] == b'/' {
            let (close_name, after_name) = read_tag_name(bytes, pos + 2)?;
            let after_ws = skip_ws(bytes, after_name);
            if after_ws >= len || bytes[after_ws] != b'>' {
                return None;
            }
            depth -= 1;
            if close_name != stack[depth] {
                return None;
            }
            pos = after_ws + 1;
            if depth == 0 {
                return Some(pos);
            }
        } else {
            let (child_name, after_name) = read_tag_name(bytes, pos + 1)?;
            let (after_tag, empty) = scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
            pos = after_tag;
            if !empty {
                if depth >= limit {
                    return None;
                }
                stack[depth] = child_name;
                depth += 1;
            }
        }
    }
    None
}

fn try_parse_lazy(
    source: String,
    start_offset: usize,
    limits: &XmlLimits,
) -> Result<NumberingInner, String> {
    let parsed = try_parse_lazy_borrowed(&source, start_offset, limits);
    match parsed {
        Some(LazyParts::Empty) => Ok(NumberingInner::Empty),
        Some(LazyParts::Populated {
            abstract_nums,
            dense_base,
            dense_nums,
            sparse_nums,
            style_to_num,
        }) => Ok(NumberingInner::Lazy(Box::new(LazyNumbering {
            source,
            abstract_nums,
            dense_base,
            dense_nums,
            sparse_nums,
            style_to_num,
            cache: RefCell::new(LazyOverrideCache::default()),
        }))),
        None => Err(source),
    }
}

enum LazyParts {
    Empty,
    Populated {
        abstract_nums: HashMap<Text, Vec<(i64, LevelDef)>>,
        dense_base: u32,
        dense_nums: Vec<NumIndexEntry>,
        sparse_nums: HashMap<Text, NumIndexEntry>,
        style_to_num: HashMap<Text, (Text, i64)>,
    },
}

fn try_parse_lazy_borrowed(
    source: &str,
    start_offset: usize,
    limits: &XmlLimits,
) -> Option<LazyParts> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut pos = start_offset;

    // Skip leading whitespace and XML declaration / PIs.
    loop {
        pos = skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' {
            return None;
        }
        if bytes[pos + 1] == b'?' {
            let rel = source[pos + 2..].find("?>")?;
            pos += 4 + rel;
            continue;
        }
        break;
    }

    let (root_name, after_root_name) = read_tag_name(bytes, pos + 1)?;
    if root_name != b"w:numbering" {
        return None;
    }

    let mut w_uri: Option<&[u8]> = None;
    let mut other_ns_uris: Vec<&[u8]> = Vec::new();
    let (after_root, root_empty) = scan_tag_attrs(bytes, after_root_name, true, |key, vs, ve| {
        if key == b"xmlns:w" {
            if w_uri.is_some() {
                return false;
            }
            w_uri = Some(&bytes[vs..ve]);
        } else if key == b"xmlns" || key.starts_with(b"xmlns:") {
            other_ns_uris.push(&bytes[vs..ve]);
        }
        true
    })?;
    let Some(w_uri) = w_uri else {
        return Some(LazyParts::Empty);
    };
    // If another prefix or default ns aliases `w_uri`, fall back to full namespace-aware DOM.
    if other_ns_uris.contains(&w_uri) {
        return None;
    }
    if root_empty {
        return Some(LazyParts::Empty);
    }

    if limits.max_depth < 4 {
        return None;
    }

    let child_max_depth = limits.max_depth.saturating_sub(2);
    let mut abstract_nums: HashMap<Text, Vec<(i64, LevelDef)>> = HashMap::new();
    let mut raw_nums: Vec<(&str, NumIndexEntry)> = Vec::new();
    let mut any_p_style = false;
    let mut min_numeric: u32 = u32::MAX;
    let mut max_numeric: u32 = 0;
    let mut numeric_count: usize = 0;

    pos = after_root;
    loop {
        pos = skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' {
            return None;
        }
        if bytes[pos + 1] == b'/' {
            pos = consume_close_tag(bytes, pos + 2, b"w:numbering")?;
            pos = skip_ws(bytes, pos);
            if pos != len {
                return None;
            }
            break;
        }

        // Fast path for `<w:num w:numId="...">` (99%+ of top-level children in large numbering.xml).
        if let Some(h) = bytes.get(pos..pos + 16)
            && load_u64_slice(&h[..8]) == u64::from_ne_bytes(*b"<w:num w")
            && load_u64_slice(&h[8..16]) == u64::from_ne_bytes(*b":numId=\"")
        {
            let id_start = pos + 16;
            let mut p = id_start;
            while p < len && bytes[p] != b'"' {
                if bytes[p] == b'<' || bytes[p] == b'&' {
                    return None;
                }
                p += 1;
            }
            let id_end = p;
            p += 1;
            if p < len && bytes[p] == b'>' {
                let (next_pos, entry_opt) = parse_num_body(bytes, p + 1, child_max_depth)?;
                pos = next_pos;
                if let Some(entry) = entry_opt {
                    let num_id = &source[id_start..id_end];
                    if let Some(id) = parse_ascii_u32(num_id) {
                        min_numeric = min_numeric.min(id);
                        max_numeric = max_numeric.max(id);
                        numeric_count += 1;
                    }
                    raw_nums.push((num_id, entry));
                }
                continue;
            }
        }

        let (tag_name, after_name) = read_tag_name(bytes, pos + 1)?;
        if tag_name == b"w:abstractNum" {
            let (after_open, empty, abs_id_span) =
                scan_single_w_attr(bytes, after_name, b"w:abstractNumId", b"abstractNumId")?;
            pos = after_open;
            let mut levels = Vec::new();
            if !empty {
                pos = parse_abstract_num_body(
                    source,
                    pos,
                    child_max_depth,
                    &mut levels,
                    &mut any_p_style,
                )?;
            }
            if let Some((s, e)) = abs_id_span {
                abstract_nums.insert(Text::from(&source[s..e]), levels);
            }
        } else if tag_name == b"w:num" {
            let (after_open, empty, num_id_span) =
                scan_single_w_attr(bytes, after_name, b"w:numId", b"numId")?;
            pos = after_open;
            if empty {
                continue;
            }
            let (next_pos, entry_opt) = parse_num_body(bytes, pos, child_max_depth)?;
            pos = next_pos;
            let Some((ns_s, ns_e)) = num_id_span else {
                continue;
            };
            if let Some(entry) = entry_opt {
                let num_id = &source[ns_s..ns_e];
                if let Some(id) = parse_ascii_u32(num_id) {
                    min_numeric = min_numeric.min(id);
                    max_numeric = max_numeric.max(id);
                    numeric_count += 1;
                }
                raw_nums.push((num_id, entry));
            }
        } else {
            let (after_open, empty) = scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
            pos = after_open;
            if !empty {
                pos = skip_balanced_element(bytes, pos, tag_name, child_max_depth)?;
            }
        }
    }

    let mut style_to_num: HashMap<Text, (Text, i64)> = HashMap::new();
    if any_p_style {
        for &(num_id, entry) in &raw_nums {
            let abs_id = &source[entry.abs_start as usize..entry.abs_end as usize];
            if let Some(levels) = abstract_nums.get(abs_id) {
                for (ilvl, lvl) in levels {
                    if let Some(ps) = &lvl.p_style {
                        style_to_num
                            .entry(ps.clone())
                            .or_insert_with(|| (Text::from(num_id), *ilvl));
                    }
                }
            }
        }
    }

    let use_dense = numeric_count > 0
        && max_numeric
            .checked_sub(min_numeric)
            .is_some_and(|span| (span as usize) < MAX_DENSE_NUM_IDS);
    let (dense_base, mut dense_nums, mut sparse_nums) = if use_dense {
        let span = (max_numeric - min_numeric) as usize + 1;
        (
            min_numeric,
            vec![NumIndexEntry::EMPTY; span],
            HashMap::new(),
        )
    } else {
        (0, Vec::new(), HashMap::with_capacity(raw_nums.len()))
    };

    for (num_id, entry) in raw_nums {
        if use_dense
            && let Some(id) = parse_ascii_u32(num_id)
            && id >= dense_base
            && let Some(slot) = dense_nums.get_mut((id - dense_base) as usize)
        {
            *slot = entry;
            continue;
        }
        sparse_nums.insert(Text::from(num_id), entry);
    }

    Some(LazyParts::Populated {
        abstract_nums,
        dense_base,
        dense_nums,
        sparse_nums,
        style_to_num,
    })
}

/// Matches `<w:lvlOverride w:ilvl="N"><w:startOverride w:val="M" /></w:lvlOverride>`
/// (with `/>` or ` />`). Returns `Some((ilvl_slice, start_slice, next_pos))`.
#[inline]
fn scan_fast_start_override(bytes: &[u8], pos: usize) -> Option<(&[u8], &[u8], usize)> {
    const OPEN_LEN: usize = 23; // b"<w:lvlOverride w:ilvl=\""
    const MID_LEN: usize = 25; // b"\"><w:startOverride w:val=\""
    const CLOSE_LEN: usize = 16; // b"</w:lvlOverride>"
    let oh = bytes.get(pos..pos + OPEN_LEN)?;
    if load_u64_slice(&oh[..8]) != u64::from_ne_bytes(*b"<w:lvlOv")
        || load_u64_slice(&oh[8..16]) != u64::from_ne_bytes(*b"erride w")
        || load_u64_slice(&oh[15..23]) != u64::from_ne_bytes(*b"w:ilvl=\"")
    {
        return None;
    }
    let ilvl_start = pos + OPEN_LEN;
    let mut p = ilvl_start;
    while p < bytes.len() && bytes[p] != b'"' {
        if bytes[p] == b'<' || bytes[p] == b'&' {
            return None;
        }
        p += 1;
    }
    let ilvl = &bytes[ilvl_start..p];
    let mh = bytes.get(p..p + MID_LEN)?;
    if load_u64_slice(&mh[..8]) != u64::from_ne_bytes(*b"\"><w:sta")
        || load_u64_slice(&mh[8..16]) != u64::from_ne_bytes(*b"rtOverri")
        || load_u64_slice(&mh[16..24]) != u64::from_ne_bytes(*b"de w:val")
        || mh[24] != b'='
    {
        return None;
    }
    // Check opening quote after `=` (MID is 26 bytes: `"><w:startOverride w:val="`).
    if *bytes.get(p + MID_LEN)? != b'"' {
        return None;
    }
    let val_start = p + MID_LEN + 1;
    p = val_start;
    while p < bytes.len() && bytes[p] != b'"' {
        if bytes[p] == b'<' || bytes[p] == b'&' {
            return None;
        }
        p += 1;
    }
    let val = &bytes[val_start..p];
    p += 1;
    let tail = bytes.get(p..)?;
    if tail.len() >= 2 && tail[0] == b'/' && tail[1] == b'>' {
        p += 2;
    } else if tail.len() >= 3 && tail[0] == b' ' && tail[1] == b'/' && tail[2] == b'>' {
        p += 3;
    } else {
        return None;
    }
    let ch = bytes.get(p..p + CLOSE_LEN)?;
    if load_u64_slice(&ch[..8]) != u64::from_ne_bytes(*b"</w:lvlO")
        || load_u64_slice(&ch[8..16]) != u64::from_ne_bytes(*b"verride>")
    {
        return None;
    }
    Some((ilvl, val, p + CLOSE_LEN))
}

/// Parses `<w:num>...</w:num>` in a single forward pass up to `</w:num>`.
/// Returns `Some((pos_after_close, Option<NumIndexEntry>))`, or `None` on unexpected XML syntax.
fn parse_num_body(
    bytes: &[u8],
    body_start: usize,
    max_depth: usize,
) -> Option<(usize, Option<NumIndexEntry>)> {
    let len = bytes.len();
    let mut pos = skip_ws(bytes, body_start);

    // Fast path: `<w:abstractNumId w:val="..." />` as first child, followed by zero or more
    // `<w:lvlOverride w:ilvl="N"><w:startOverride w:val="M" /></w:lvlOverride>` and `</w:num>`.
    const ABS_OPEN_LEN: usize = 24; // b"<w:abstractNumId w:val=\""
    if let Some(ah) = bytes.get(pos..pos + ABS_OPEN_LEN)
        && load_u64_slice(&ah[..8]) == u64::from_ne_bytes(*b"<w:abstr")
        && load_u64_slice(&ah[8..16]) == u64::from_ne_bytes(*b"actNumId")
        && load_u64_slice(&ah[16..24]) == u64::from_ne_bytes(*b" w:val=\"")
    {
        let abs_start = pos + ABS_OPEN_LEN;
        let mut p = abs_start;
        while p < len && bytes[p] != b'"' {
            if bytes[p] == b'<' || bytes[p] == b'&' {
                return None;
            }
            p += 1;
        }
        let abs_end = p;
        p += 1;
        let tail = bytes.get(p..)?;
        let after_abs = if tail.len() >= 2 && tail[0] == b'/' && tail[1] == b'>' {
            Some(p + 2)
        } else if tail.len() >= 3 && tail[0] == b' ' && tail[1] == b'/' && tail[2] == b'>' {
            Some(p + 3)
        } else {
            None
        };
        if let Some(mut check_pos) = after_abs {
            let ov_start = skip_ws(bytes, check_pos);
            check_pos = ov_start;
            let mut has_override = false;
            let mut simple_overrides = true;
            let mut fast_starts = [NO_FAST_START_OV; 2];
            loop {
                check_pos = skip_ws(bytes, check_pos);
                if check_pos + 1 >= len || bytes[check_pos] != b'<' {
                    return None;
                }
                if bytes[check_pos + 1] == b'/' {
                    let close_end = consume_close_tag(bytes, check_pos + 2, b"w:num")?;
                    let (ov_s, ov_e) = if has_override {
                        (ov_start as u32, check_pos as u32)
                    } else {
                        (0, 0)
                    };
                    return Some((
                        close_end,
                        Some(NumIndexEntry {
                            abs_start: abs_start as u32,
                            abs_end: abs_end as u32,
                            ov_start: ov_s,
                            ov_end: ov_e,
                            fast_starts,
                            simple_overrides,
                        }),
                    ));
                }
                if let Some((ilvl_b, val_b, next_pos)) = scan_fast_start_override(bytes, check_pos)
                {
                    has_override = true;
                    let slot = if ilvl_b.len() == 1 {
                        match ilvl_b[0] {
                            b'0' => Some(0),
                            b'1' => Some(1),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if let Some(idx) = slot {
                        if let Ok(val_s) = std::str::from_utf8(val_b)
                            && let Some(v) = parse_ascii_i64(val_s)
                            && let Ok(v32) = i32::try_from(v)
                            && v32 != NO_FAST_START_OV
                        {
                            fast_starts[idx] = v32;
                        } else {
                            simple_overrides = false;
                            fast_starts = [NO_FAST_START_OV; 2];
                        }
                    }
                    check_pos = next_pos;
                    continue;
                }
                let (tag_name, tag_after) = read_tag_name(bytes, check_pos + 1)?;
                if tag_name == b"w:lvlOverride" {
                    has_override = true;
                    simple_overrides = false;
                    fast_starts = [NO_FAST_START_OV; 2];
                }
                let (tag_end, tag_empty) = scan_tag_attrs(bytes, tag_after, false, |_, _, _| true)?;
                check_pos = if tag_empty {
                    tag_end
                } else {
                    skip_balanced_element(bytes, tag_end, tag_name, max_depth)?
                };
            }
        }
    }

    // General path: scan direct children inside `<w:num>` up to `</w:num>`.
    let mut abs_span: Option<(usize, usize)> = None;
    let mut has_override = false;
    loop {
        pos = skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' {
            return None;
        }
        if bytes[pos + 1] == b'/' {
            let close_end = consume_close_tag(bytes, pos + 2, b"w:num")?;
            return Some((
                close_end,
                abs_span.map(|abs| NumIndexEntry {
                    abs_start: abs.0 as u32,
                    abs_end: abs.1 as u32,
                    ov_start: if has_override { body_start as u32 } else { 0 },
                    ov_end: if has_override { pos as u32 } else { 0 },
                    fast_starts: [NO_FAST_START_OV; 2],
                    simple_overrides: !has_override,
                }),
            ));
        }
        let (tag_name, after_name) = read_tag_name(bytes, pos + 1)?;
        if tag_name == b"w:abstractNumId" && abs_span.is_none() {
            let (after_open, empty, val) = scan_single_w_attr(bytes, after_name, b"w:val", b"val")?;
            abs_span = val;
            pos = if empty {
                after_open
            } else {
                skip_balanced_element(bytes, after_open, tag_name, max_depth)?
            };
        } else {
            if tag_name == b"w:lvlOverride" {
                has_override = true;
            }
            let (after_open, empty) = scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
            pos = if empty {
                after_open
            } else {
                skip_balanced_element(bytes, after_open, tag_name, max_depth)?
            };
        }
    }
}

fn parse_abstract_num_body(
    source: &str,
    mut pos: usize,
    max_depth: usize,
    levels: &mut Vec<(i64, LevelDef)>,
    any_p_style: &mut bool,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    loop {
        pos = skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' {
            return None;
        }
        if bytes[pos + 1] == b'/' {
            return consume_close_tag(bytes, pos + 2, b"w:abstractNum");
        }
        let (tag_name, after_name) = read_tag_name(bytes, pos + 1)?;
        if tag_name == b"w:lvl" {
            let (after_open, empty, ilvl_span) =
                scan_single_w_attr(bytes, after_name, b"w:ilvl", b"ilvl")?;
            pos = after_open;
            let (next_pos, def_opt) = parse_lvl_body(source, pos, empty, ilvl_span, max_depth)?;
            pos = next_pos;
            if let Some((ilvl, def)) = def_opt {
                if def.p_style.is_some() {
                    *any_p_style = true;
                }
                if let Some((_, existing)) = levels.iter_mut().find(|(k, _)| *k == ilvl) {
                    *existing = def;
                } else {
                    levels.push((ilvl, def));
                }
            }
        } else {
            let (after_open, empty) = scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
            pos = after_open;
            if !empty {
                pos = skip_balanced_element(bytes, pos, tag_name, max_depth)?;
            }
        }
    }
}

fn parse_lvl_body(
    source: &str,
    mut pos: usize,
    empty: bool,
    ilvl_span: Option<(usize, usize)>,
    max_depth: usize,
) -> Option<(usize, Option<(i64, LevelDef)>)> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let ilvl = ilvl_span.and_then(|(s, e)| parse_ascii_i64(&source[s..e]));
    let mut start: Option<i64> = None;
    let mut num_fmt: Option<Text> = None;
    let mut lvl_text: Option<&str> = None;
    let mut font: Option<Text> = None;
    let mut p_style: Option<Text> = None;
    let mut indent: Option<i64> = None;

    if !empty {
        loop {
            pos = skip_ws(bytes, pos);
            if pos + 1 >= len || bytes[pos] != b'<' {
                return None;
            }
            if bytes[pos + 1] == b'/' {
                pos = consume_close_tag(bytes, pos + 2, b"w:lvl")?;
                break;
            }
            let (tag_name, after_name) = read_tag_name(bytes, pos + 1)?;
            match tag_name {
                b"w:start" if start.is_none() => {
                    let (after_open, is_empty, val) =
                        scan_single_w_attr(bytes, after_name, b"w:val", b"val")?;
                    start = val.and_then(|(s, e)| parse_ascii_i64(&source[s..e]));
                    pos = if is_empty {
                        after_open
                    } else {
                        skip_balanced_element(bytes, after_open, tag_name, max_depth)?
                    };
                }
                b"w:numFmt" if num_fmt.is_none() => {
                    let (after_open, is_empty, val) =
                        scan_single_w_attr(bytes, after_name, b"w:val", b"val")?;
                    num_fmt = val.map(|(s, e)| Text::from(&source[s..e]));
                    pos = if is_empty {
                        after_open
                    } else {
                        skip_balanced_element(bytes, after_open, tag_name, max_depth)?
                    };
                }
                b"w:lvlText" if lvl_text.is_none() => {
                    let (after_open, is_empty, val) =
                        scan_single_w_attr(bytes, after_name, b"w:val", b"val")?;
                    lvl_text = val.map(|(s, e)| &source[s..e]);
                    pos = if is_empty {
                        after_open
                    } else {
                        skip_balanced_element(bytes, after_open, tag_name, max_depth)?
                    };
                }
                b"w:pStyle" if p_style.is_none() => {
                    let (after_open, is_empty, val) =
                        scan_single_w_attr(bytes, after_name, b"w:val", b"val")?;
                    p_style = val.map(|(s, e)| Text::from(&source[s..e]));
                    pos = if is_empty {
                        after_open
                    } else {
                        skip_balanced_element(bytes, after_open, tag_name, max_depth)?
                    };
                }
                b"w:rPr" if font.is_none() => {
                    let (after_open, is_empty) =
                        scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
                    pos = after_open;
                    if !is_empty {
                        pos = parse_rpr_font(source, pos, max_depth, &mut font)?;
                    }
                }
                b"w:pPr" if indent.is_none() => {
                    let (after_open, is_empty) =
                        scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
                    pos = after_open;
                    if !is_empty {
                        pos = parse_ppr_indent(source, pos, max_depth, &mut indent)?;
                    }
                }
                _ => {
                    let (after_open, is_empty) =
                        scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
                    pos = if is_empty {
                        after_open
                    } else {
                        skip_balanced_element(bytes, after_open, tag_name, max_depth)?
                    };
                }
            }
        }
    }

    let def = ilvl.map(|ilvl| {
        (
            ilvl,
            LevelDef {
                start: start.unwrap_or(1),
                num_fmt,
                lvl_text: Text::from(lvl_text.unwrap_or("")),
                font,
                p_style,
                indent,
            },
        )
    });
    Some((pos, def))
}

fn parse_rpr_font(
    source: &str,
    mut pos: usize,
    max_depth: usize,
    font_out: &mut Option<Text>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    loop {
        pos = skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' {
            return None;
        }
        if bytes[pos + 1] == b'/' {
            return consume_close_tag(bytes, pos + 2, b"w:rPr");
        }
        let (tag_name, after_name) = read_tag_name(bytes, pos + 1)?;
        if tag_name == b"w:rFonts" && font_out.is_none() {
            let mut ascii = None;
            let mut ascii_u = None;
            let mut hansi = None;
            let mut hansi_u = None;
            let mut cs = None;
            let mut cs_u = None;
            let (after_open, is_empty) = scan_tag_attrs(bytes, after_name, false, |k, vs, ve| {
                match k {
                    b"w:ascii" if ascii.is_none() => ascii = Some((vs, ve)),
                    b"ascii" if ascii_u.is_none() => ascii_u = Some((vs, ve)),
                    b"w:hAnsi" if hansi.is_none() => hansi = Some((vs, ve)),
                    b"hAnsi" if hansi_u.is_none() => hansi_u = Some((vs, ve)),
                    b"w:cs" if cs.is_none() => cs = Some((vs, ve)),
                    b"cs" if cs_u.is_none() => cs_u = Some((vs, ve)),
                    _ => {}
                }
                true
            })?;
            if let Some((s, e)) = ascii.or(ascii_u).or(hansi).or(hansi_u).or(cs).or(cs_u) {
                *font_out = Some(Text::from(&source[s..e]));
            }
            pos = if is_empty {
                after_open
            } else {
                skip_balanced_element(bytes, after_open, tag_name, max_depth)?
            };
        } else {
            let (after_open, is_empty) = scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
            pos = if is_empty {
                after_open
            } else {
                skip_balanced_element(bytes, after_open, tag_name, max_depth)?
            };
        }
    }
}

fn parse_ppr_indent(
    source: &str,
    mut pos: usize,
    max_depth: usize,
    indent_out: &mut Option<i64>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    loop {
        pos = skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' {
            return None;
        }
        if bytes[pos + 1] == b'/' {
            return consume_close_tag(bytes, pos + 2, b"w:pPr");
        }
        let (tag_name, after_name) = read_tag_name(bytes, pos + 1)?;
        if tag_name == b"w:ind" && indent_out.is_none() {
            let mut left = None;
            let mut left_u = None;
            let mut start = None;
            let mut start_u = None;
            let (after_open, is_empty) = scan_tag_attrs(bytes, after_name, false, |k, vs, ve| {
                match k {
                    b"w:left" if left.is_none() => left = Some((vs, ve)),
                    b"left" if left_u.is_none() => left_u = Some((vs, ve)),
                    b"w:start" if start.is_none() => start = Some((vs, ve)),
                    b"start" if start_u.is_none() => start_u = Some((vs, ve)),
                    _ => {}
                }
                true
            })?;
            if let Some((s, e)) = left.or(left_u).or(start).or(start_u) {
                *indent_out = parse_ascii_i64(&source[s..e]);
            }
            pos = if is_empty {
                after_open
            } else {
                skip_balanced_element(bytes, after_open, tag_name, max_depth)?
            };
        } else {
            let (after_open, is_empty) = scan_tag_attrs(bytes, after_name, false, |_, _, _| true)?;
            pos = if is_empty {
                after_open
            } else {
                skip_balanced_element(bytes, after_open, tag_name, max_depth)?
            };
        }
    }
}

fn parse_overrides_slice(slice: &str) -> ParsedOverrides {
    let bytes = slice.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;
    let mut out = ParsedOverrides::default();

    while pos < len {
        pos = skip_ws(bytes, pos);
        if pos + 1 >= len || bytes[pos] != b'<' || bytes[pos + 1] == b'/' {
            break;
        }
        let Some((tag_name, after_name)) = read_tag_name(bytes, pos + 1) else {
            break;
        };
        if tag_name == b"w:lvlOverride" {
            let Some((after_open, empty, ilvl_span)) =
                scan_single_w_attr(bytes, after_name, b"w:ilvl", b"ilvl")
            else {
                break;
            };
            pos = after_open;
            let ilvl = ilvl_span.and_then(|(s, e)| parse_ascii_i64(&slice[s..e]));
            let mut start_override: Option<i64> = None;
            let mut lvl_override: Option<LevelDef> = None;

            if !empty {
                loop {
                    while pos < len && bytes[pos] != b'<' {
                        pos += 1;
                    }
                    if pos + 1 >= len {
                        return out;
                    }
                    if bytes[pos + 1] == b'/' {
                        let Some(next) = consume_close_tag(bytes, pos + 2, b"w:lvlOverride") else {
                            return out;
                        };
                        pos = next;
                        break;
                    }
                    let Some((child_name, c_after_name)) = read_tag_name(bytes, pos + 1) else {
                        return out;
                    };
                    if child_name == b"w:startOverride" && start_override.is_none() {
                        let Some((c_after_open, c_empty, val)) =
                            scan_single_w_attr(bytes, c_after_name, b"w:val", b"val")
                        else {
                            return out;
                        };
                        start_override = val.and_then(|(s, e)| parse_ascii_i64(&slice[s..e]));
                        pos = if c_empty {
                            c_after_open
                        } else {
                            let Some(next) =
                                skip_balanced_element(bytes, c_after_open, child_name, 32)
                            else {
                                return out;
                            };
                            next
                        };
                    } else if child_name == b"w:lvl" && lvl_override.is_none() {
                        let Some((c_after_open, c_empty, c_ilvl)) =
                            scan_single_w_attr(bytes, c_after_name, b"w:ilvl", b"ilvl")
                        else {
                            return out;
                        };
                        let Some((next, parsed_lvl)) =
                            parse_lvl_body(slice, c_after_open, c_empty, c_ilvl, 32)
                        else {
                            return out;
                        };
                        lvl_override = parsed_lvl.map(|(_, d)| d);
                        pos = next;
                    } else {
                        let Some((c_after_open, c_empty)) =
                            scan_tag_attrs(bytes, c_after_name, false, |_, _, _| true)
                        else {
                            return out;
                        };
                        pos = if c_empty {
                            c_after_open
                        } else {
                            let Some(next) =
                                skip_balanced_element(bytes, c_after_open, child_name, 32)
                            else {
                                return out;
                            };
                            next
                        };
                    }
                }
            }

            if let Some(ilvl) = ilvl {
                out.insert(ilvl, start_override, lvl_override);
            }
        } else {
            let Some((after_open, empty)) =
                scan_tag_attrs(bytes, after_name, false, |_, _, _| true)
            else {
                break;
            };
            pos = if empty {
                after_open
            } else {
                let Some(next) = skip_balanced_element(bytes, after_open, tag_name, 32) else {
                    break;
                };
                next
            };
        }
    }

    out
}

fn parse_lvl(el: ElemRef<'_>, ns: &DocxNs) -> Option<(i64, LevelDef)> {
    let ilvl = ns.w_attr(el, "ilvl")?.parse::<i64>().ok()?;
    let mut start: Option<i64> = None;
    let mut num_fmt: Option<Text> = None;
    let mut lvl_text: Option<&str> = None;
    let mut font: Option<Text> = None;
    let mut p_style: Option<Text> = None;
    let mut indent: Option<i64> = None;
    for child in el.elements() {
        if !ns.in_w(child) {
            continue;
        }
        match child.local() {
            "start" if start.is_none() => {
                start = ns.w_attr(child, "val").and_then(|s| s.parse::<i64>().ok());
            }
            "numFmt" if num_fmt.is_none() => {
                num_fmt = ns.w_attr(child, "val").map(Text::from);
            }
            "lvlText" if lvl_text.is_none() => {
                lvl_text = ns.w_attr(child, "val");
            }
            "rPr" if font.is_none() => {
                font = ns
                    .w_child(child, "rFonts")
                    .and_then(|f| {
                        ns.w_attr(f, "ascii")
                            .or_else(|| ns.w_attr(f, "hAnsi"))
                            .or_else(|| ns.w_attr(f, "cs"))
                    })
                    .map(Text::from);
            }
            "pStyle" if p_style.is_none() => {
                p_style = ns.w_attr(child, "val").map(Text::from);
            }
            "pPr" if indent.is_none() => {
                indent = ns
                    .w_child(child, "ind")
                    .and_then(|ind| ns.w_attr(ind, "left").or_else(|| ns.w_attr(ind, "start")))
                    .and_then(|s| s.parse::<i64>().ok());
            }
            _ => {}
        }
    }
    Some((
        ilvl,
        LevelDef {
            start: start.unwrap_or(1),
            num_fmt,
            lvl_text: Text::from(lvl_text.unwrap_or("")),
            font,
            p_style,
            indent,
        },
    ))
}

fn detect_checkbox(lvl_text: &str, font: Option<&str>) -> Option<&'static str> {
    let ch = lvl_text.chars().next()?;
    let decoded = if (0xF000..=0xF0FF).contains(&u32::from(ch)) {
        decode_symbol(font, &format!("{:X}", u32::from(ch)))
            .and_then(|s| s.chars().next())
            .unwrap_or(ch)
    } else {
        ch
    };
    match decoded {
        '\u{2610}' | '\u{25A1}' => Some("\u{2610}"), // ☐
        '\u{2611}' | '\u{2612}' | '\u{2713}' | '\u{2714}' => Some("\u{2612}"), // ☒
        _ => None,
    }
}

fn parse_delimiter(lvl_text: &str) -> ListNumberDelim {
    let trimmed = lvl_text.trim();
    if trimmed.matches('%').count() > 1 {
        return ListNumberDelim::DefaultDelim;
    }
    if trimmed.starts_with('(') && trimmed.ends_with(')') {
        ListNumberDelim::TwoParens
    } else if trimmed.ends_with(')') {
        ListNumberDelim::OneParen
    } else if trimmed.ends_with('.') {
        ListNumberDelim::Period
    } else {
        ListNumberDelim::DefaultDelim
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn lazy_numbering_matches_eager_on_overrides_and_styles() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="10">
    <w:lvl w:ilvl="0">
      <w:start w:val="1"/>
      <w:numFmt w:val="decimal"/>
      <w:lvlText w:val="%1."/>
      <w:pStyle w:val="ListStyle"/>
      <w:pPr><w:ind w:left="720"/></w:pPr>
    </w:lvl>
    <w:lvl w:ilvl="1">
      <w:start w:val="2"/>
      <w:numFmt w:val="lowerLetter"/>
      <w:lvlText w:val="(%2)"/>
      <w:pPr><w:ind w:left="1440"/></w:pPr>
    </w:lvl>
  </w:abstractNum>
  <w:num w:numId="1"><w:abstractNumId w:val="10"/></w:num>
  <w:num w:numId="2">
    <w:abstractNumId w:val="10"/>
    <w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride>
    <w:lvlOverride w:ilvl="1">
      <w:startOverride w:val="7"/>
      <w:lvl w:ilvl="1">
        <w:numFmt w:val="upperRoman"/>
        <w:lvlText w:val="%2)"/>
        <w:pPr><w:ind w:left="2160"/></w:pPr>
      </w:lvl>
    </w:lvlOverride>
  </w:num>
</w:numbering>"#;
        let limits = XmlLimits::default();
        let doc = CompactDoc::parse_bytes(xml.as_bytes().to_vec(), &limits).expect("doc");
        let eager = Numbering::parse(&doc);
        let lazy = Numbering::parse_bytes(xml.as_bytes().to_vec(), &limits).expect("lazy");
        assert!(matches!(lazy.inner, NumberingInner::Lazy(_)));

        assert_eq!(
            lazy.by_style_id("ListStyle"),
            eager.by_style_id("ListStyle")
        );
        for num_id in ["0", "1", "2", "99"] {
            assert_eq!(lazy.abstract_id(num_id), eager.abstract_id(num_id));
            for ilvl in 0..=3 {
                assert_eq!(lazy.resolve(num_id, ilvl), eager.resolve(num_id, ilvl));
                assert_eq!(lazy.indent(num_id, ilvl), eager.indent(num_id, ilvl));
                assert_eq!(
                    lazy.has_start_override(num_id, ilvl),
                    eager.has_start_override(num_id, ilvl)
                );
            }
        }
    }

    #[test]
    fn lazy_numbering_accepts_plus_signed_start_override() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="0">
    <w:lvl w:ilvl="0">
      <w:start w:val="1"/>
      <w:numFmt w:val="decimal"/>
      <w:lvlText w:val="%1."/>
    </w:lvl>
  </w:abstractNum>
  <w:num w:numId="1">
    <w:abstractNumId w:val="0"/>
    <w:lvlOverride w:ilvl="0">
      <w:startOverride w:val="+5"/>
    </w:lvlOverride>
  </w:num>
</w:numbering>"#;
        let limits = XmlLimits::default();
        let doc = CompactDoc::parse_bytes(xml.as_bytes().to_vec(), &limits).expect("doc");
        let eager = Numbering::parse(&doc);
        let lazy = Numbering::parse_bytes(xml.as_bytes().to_vec(), &limits).expect("lazy");
        assert!(matches!(lazy.inner, NumberingInner::Lazy(_)));
        assert_eq!(
            lazy.resolve("1", 0),
            Some(ListKind::Ordered {
                start: 5,
                style: ListNumberStyle::Decimal,
                delim: ListNumberDelim::Period,
            })
        );
        assert_eq!(lazy.resolve("1", 0), eager.resolve("1", 0));
    }

    #[test]
    fn lazy_numbering_rejects_duplicate_xml_attributes() {
        let limits = XmlLimits::default();
        let cases = [
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="0">
    <w:lvl w:ilvl="0">
      <w:start w:val="1"/>
      <w:numFmt w:val="decimal"/>
      <w:lvlText w:val="%1."/>
    </w:lvl>
  </w:abstractNum>
  <w:num w:numId="1">
    <w:abstractNumId w:val="0"/>
    <w:lvlOverride w:ilvl="0">
      <w:startOverride w:val="5" w:val="6"/>
    </w:lvlOverride>
  </w:num>
</w:numbering>"#,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="0" w:abstractNumId="1"/>
</w:numbering>"#,
        ];
        for xml in cases {
            assert!(
                CompactDoc::parse_bytes(xml.as_bytes().to_vec(), &limits).is_err(),
                "CompactDoc should reject duplicate attributes"
            );
            assert!(
                Numbering::parse_bytes(xml.as_bytes().to_vec(), &limits).is_err(),
                "Numbering::parse_bytes should reject duplicate attributes"
            );
        }
    }

    #[test]
    fn lazy_numbering_preserves_overrides_with_text_or_deep_siblings_and_rejects_mismatched_tags() {
        let limits = XmlLimits::default();
        let make_xml = |num_body: &str| {
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="0">
    <w:lvl w:ilvl="0">
      <w:start w:val="1"/>
      <w:numFmt w:val="decimal"/>
      <w:lvlText w:val="%1."/>
    </w:lvl>
  </w:abstractNum>
  <w:num w:numId="2">{num_body}</w:num>
</w:numbering>"#
            )
        };

        // Text before w:lvlOverride, text inside w:lvlOverride, and >32-deep sibling element must preserve startOverride=5.
        let deep_sibling = format!("{}{}", "<a>".repeat(35), "</a>".repeat(35));
        let valid_bodies = [
            r#"<w:abstractNumId w:val="0"/>x<w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride>"#.to_string(),
            r#"<w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0">x<w:startOverride w:val="5"/></w:lvlOverride>"#.to_string(),
            format!(
                r#"<w:abstractNumId w:val="0"/>{deep_sibling}<w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride>"#
            ),
        ];
        for body in valid_bodies {
            let xml = make_xml(&body);
            let parsed = Numbering::parse_bytes(xml.into_bytes(), &limits).expect("valid xml");
            assert_eq!(
                parsed.resolve("2", 0),
                Some(ListKind::Ordered {
                    start: 5,
                    style: ListNumberStyle::Decimal,
                    delim: ListNumberDelim::Period,
                }),
                "startOverride lost for body: {body}"
            );
            assert!(parsed.has_start_override("2", 0));
        }

        // Mismatched nested closing tags must be rejected (not silently accepted).
        let invalid_bodies = [
            r#"<w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><broken></w:lvlOverride>"#,
            r#"<w:abstractNumId w:val="0"/><w:ext><a></b></w:ext><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride>"#,
        ];
        for body in invalid_bodies {
            let xml = make_xml(body);
            assert!(
                Numbering::parse_bytes(xml.into_bytes(), &limits).is_err(),
                "malformed XML should be rejected for body: {body}"
            );
        }
    }
}
