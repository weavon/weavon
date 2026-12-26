//! The OpenType layout tables `GSUB` and `GPOS`: feature lists, lookups,
//! coverage and class tables, and the few lookup types that the shaper uses.

use crate::reader::{KEY, RANGE, find_record, i16_at, offset32_at, slice, tag_at, tail, u16_at};

/// The largest number of lookup references that one feature scan reads.
/// A hostile font can point many feature records at one long lookup list;
/// the cap keeps the scan bounded.
pub(crate) const MAX_LOOKUP_REFERENCES: usize = 16_384;

/// Which feature records of a `GSUB`/`GPOS` `FeatureList` apply to a lookup
/// query.
pub(crate) enum FeatureFilter {
    /// Every feature record in the table.
    All,
    /// No feature record matches the requested script.
    None,
    /// Only feature indices whose slot is `true`.
    Only(Vec<bool>),
}

/// Builds a [`FeatureFilter`] for `script` from the table's `ScriptList`.
///
/// Selects the first present script in `[script, DFLT, dflt, latn]`. When the
/// table has no script records, returns [`FeatureFilter::All`].
pub(crate) fn script_feature_filter(table: &[u8], script: [u8; 4]) -> FeatureFilter {
    let Some(script_list) = u16_at(table, 4).map(usize::from) else {
        return FeatureFilter::All;
    };
    if script_list == 0 {
        return FeatureFilter::All;
    }
    let script_count = usize::from(u16_at(table, script_list).unwrap_or(0));
    if script_count == 0 {
        return FeatureFilter::All;
    }
    let Some(list) = u16_at(table, 6).map(usize::from) else {
        return FeatureFilter::None;
    };
    let feat_count = usize::from(u16_at(table, list).unwrap_or(0));
    let order = [script, *b"DFLT", *b"dflt", *b"latn"];
    let mut best: Option<(usize, usize)> = None;
    for i in 0..script_count.min(MAX_LOOKUP_REFERENCES) {
        let rec = script_list + 2 + 6 * i;
        let (Some(tag), Some(off)) = (tag_at(table, rec), u16_at(table, rec + 4)) else {
            break;
        };
        if let Some(rank) = order.iter().position(|known| *known == tag)
            && best.is_none_or(|(known, _)| rank < known)
        {
            best = Some((rank, script_list + usize::from(off)));
        }
    }
    let Some((_, script_table)) = best else {
        return FeatureFilter::None;
    };
    let mut allowed = vec![false; feat_count];
    let mut budget = MAX_LOOKUP_REFERENCES;
    if let Some(def_off) = u16_at(table, script_table)
        && def_off != 0
    {
        collect_lang_sys(
            table,
            script_table + usize::from(def_off),
            &mut allowed,
            &mut budget,
        );
    }
    let lang_count = usize::from(u16_at(table, script_table + 2).unwrap_or(0));
    for i in 0..lang_count {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let rec = script_table + 4 + 6 * i;
        let Some(off) = u16_at(table, rec + 4) else {
            break;
        };
        collect_lang_sys(
            table,
            script_table + usize::from(off),
            &mut allowed,
            &mut budget,
        );
    }
    FeatureFilter::Only(allowed)
}

fn collect_lang_sys(table: &[u8], lang_off: usize, allowed: &mut [bool], budget: &mut usize) {
    if let Some(req) = u16_at(table, lang_off + 2)
        && req != 0xFFFF
        && let Some(slot) = allowed.get_mut(usize::from(req))
    {
        *slot = true;
    }
    let n = usize::from(u16_at(table, lang_off + 4).unwrap_or(0));
    for k in 0..n {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let Some(idx) = u16_at(table, lang_off + 6 + 2 * k) else {
            break;
        };
        if let Some(slot) = allowed.get_mut(usize::from(idx)) {
            *slot = true;
        }
    }
}

/// Returns the sorted lookup indices of all features with the tag `feature`.
///
/// The function reads the feature list directly. It does not select a script
/// or a language system, which is enough for the default features of one
/// script. Each lookup index occurs once, and the scan stops after
/// [`MAX_LOOKUP_REFERENCES`] references.
pub(crate) fn feature_lookups(table: &[u8], feature: [u8; 4]) -> Vec<u16> {
    feature_lookups_in(table, feature, &FeatureFilter::All)
}

/// Returns the sorted lookup indices of features with the tag `feature`
/// permitted by `filter`.
pub(crate) fn feature_lookups_in(
    table: &[u8],
    feature: [u8; 4],
    filter: &FeatureFilter,
) -> Vec<u16> {
    let mut out = Vec::new();
    if matches!(filter, FeatureFilter::None) {
        return out;
    }
    let Some(list) = u16_at(table, 6).map(usize::from) else {
        return out;
    };
    let lookup_count = u16_at(table, 8)
        .and_then(|off| u16_at(table, usize::from(off)))
        .map_or(0, usize::from);
    let mut seen = vec![false; lookup_count];
    let mut visited = 0usize;
    let count = usize::from(u16_at(table, list).unwrap_or(0));
    'records: for i in 0..count {
        if let FeatureFilter::Only(allowed) = filter
            && !allowed.get(i).copied().unwrap_or(false)
        {
            continue;
        }
        let rec = list + 2 + 6 * i;
        if tag_at(table, rec) != Some(feature) {
            continue;
        }
        let Some(off) = u16_at(table, rec + 4) else {
            break;
        };
        let feat = list + usize::from(off);
        let n = usize::from(u16_at(table, feat + 2).unwrap_or(0));
        for k in 0..n {
            if visited == MAX_LOOKUP_REFERENCES {
                break 'records;
            }
            visited += 1;
            let Some(index) = u16_at(table, feat + 4 + 2 * k) else {
                break;
            };
            // An index past the lookup list has no subtables.
            if let Some(slot) = seen.get_mut(usize::from(index))
                && !*slot
            {
                *slot = true;
                out.push(index);
            }
        }
    }
    weavon_ast::sort::SortCold::sort_cold(out.as_mut_slice());
    out
}

/// The lookup types that point to subtables of another type.
const GSUB_EXTENSION: u16 = 7;
const GPOS_EXTENSION: u16 = 9;

/// Maximum combined subtables inspected per shaping/kerning lookup call.
const MAX_SUBTABLES_PER_CALL: usize = 64;
/// Maximum ligature candidates inspected per ligature set.
const MAX_LIGATURES_PER_SET: usize = 1024;

struct Subtables<'a> {
    table: &'a [u8],
    kind: u16,
    extension_kind: u16,
    remaining: usize,
}

impl<'a> Subtables<'a> {
    fn new(table: &'a [u8], kind: u16, extension_kind: u16) -> Self {
        Self {
            table,
            kind,
            extension_kind,
            remaining: MAX_SUBTABLES_PER_CALL,
        }
    }

    fn lookup(&self, index: u16) -> Option<(usize, usize)> {
        let list = usize::from(u16_at(self.table, 8)?);
        if index >= u16_at(self.table, list)? {
            return None;
        }
        let offset = u16_at(self.table, list + 2 + 2 * usize::from(index))?;
        let lookup = list + usize::from(offset);
        Some((lookup, usize::from(u16_at(self.table, lookup + 4)?)))
    }

    fn find<T>(&mut self, index: u16, mut read: impl FnMut(&'a [u8]) -> Option<T>) -> Option<T> {
        let (lookup, count) = self.lookup(index)?;
        let mut next = 0;
        while let Some(subtable) = self.next(lookup, count, &mut next) {
            if let Some(found) = read(subtable) {
                return Some(found);
            }
        }
        None
    }

    fn next(&mut self, lookup: usize, count: usize, next: &mut usize) -> Option<&'a [u8]> {
        while *next < count {
            self.remaining = self.remaining.checked_sub(1)?;
            let offset = u16_at(self.table, lookup + 6 + 2 * *next)?;
            *next += 1;
            let subtable = tail(self.table, lookup + usize::from(offset));
            let subtable = subtable.and_then(|subtable| self.of_kind(lookup, subtable));
            if subtable.is_some() {
                return subtable;
            }
        }
        None
    }

    fn of_kind(&self, lookup: usize, subtable: &'a [u8]) -> Option<&'a [u8]> {
        let kind = u16_at(self.table, lookup)?;
        if kind != self.extension_kind {
            return (kind == self.kind).then_some(subtable);
        }
        if u16_at(subtable, 0)? != 1 || u16_at(subtable, 2)? != self.kind {
            return None;
        }
        tail(subtable, offset32_at(subtable, 4)?)
    }
}

/// Returns the coverage index of glyph `g`.
pub(crate) fn coverage_index(cov: &[u8], g: u16) -> Option<usize> {
    let ranges = match u16_at(cov, 0)? {
        1 => false,
        2 => true,
        _ => return None,
    };
    let (size, ends) = if ranges { (6, RANGE) } else { (2, KEY) };
    let count = usize::from(u16_at(cov, 2)?);
    let record = find_record(cov, 4, count, size, ends, g)?;
    if !ranges {
        return Some((record - 4) / 2);
    }
    let start = u16_at(cov, record)?;
    let index = u16_at(cov, record + 4)?;
    Some(usize::from(index) + usize::from(g - start))
}

fn class_of(cd: &[u8], g: u16) -> Option<u16> {
    match u16_at(cd, 0)? {
        1 => {
            let index = g.checked_sub(u16_at(cd, 2)?)?;
            if index >= u16_at(cd, 4)? {
                return None;
            }
            u16_at(cd, 6 + 2 * usize::from(index))
        }
        2 => {
            let count = usize::from(u16_at(cd, 2)?);
            u16_at(cd, find_record(cd, 4, count, 6, RANGE, g)? + 4)
        }
        _ => None,
    }
}

/// Returns the coverage table of a subtable whose coverage offset is at 2.
fn coverage(sub: &[u8]) -> Option<&[u8]> {
    tail(sub, usize::from(u16_at(sub, 2)?))
}

/// Applies the first single substitution of `lookups` that covers `g`.
pub(crate) fn single_subst(gsub: &[u8], lookups: &[u16], g: u16) -> Option<u16> {
    let mut subtables = Subtables::new(gsub, 1, GSUB_EXTENSION);
    let replacement = |sub: &[u8]| {
        let ci = coverage_index(coverage(sub)?, g)?;
        match u16_at(sub, 0)? {
            1 => Some(g.wrapping_add(u16_at(sub, 4)?)),
            2 if ci < usize::from(u16_at(sub, 4)?) => u16_at(sub, 6 + 2 * ci),
            _ => None,
        }
    };
    lookups
        .iter()
        .find_map(|&index| subtables.find(index, replacement))
}

/// Applies the first ligature substitution of `lookups` that matches the
/// start of `glyphs`. Returns the ligature glyph and the number of glyphs
/// that it replaces.
pub(crate) fn ligature_subst(gsub: &[u8], lookups: &[u16], glyphs: &[u16]) -> Option<(u16, usize)> {
    let &first = glyphs.first()?;
    let mut subtables = Subtables::new(gsub, 4, GSUB_EXTENSION);
    let ligature = |sub: &[u8]| {
        if u16_at(sub, 0)? != 1 {
            return None;
        }
        let ci = coverage_index(coverage(sub)?, first)?;
        if ci >= usize::from(u16_at(sub, 4)?) {
            return None;
        }
        let set = tail(sub, usize::from(u16_at(sub, 6 + 2 * ci)?))?;
        let count = usize::from(u16_at(set, 0)?).min(MAX_LIGATURES_PER_SET);
        for k in 0..count {
            let ligature = tail(set, usize::from(u16_at(set, 2 + 2 * k)?))?;
            let (Some(glyph), Some(len)) = (u16_at(ligature, 0), u16_at(ligature, 2)) else {
                continue;
            };
            let len = usize::from(len);
            if let Some(rest) = glyphs.get(1..len)
                && let Some(parts) = slice(ligature, 4, 2 * rest.len())
                && parts
                    .as_chunks()
                    .0
                    .iter()
                    .map(|part| u16::from_be_bytes(*part))
                    .eq(rest.iter().copied())
            {
                return Some((glyph, len));
            }
        }
        None
    };
    lookups
        .iter()
        .find_map(|&index| subtables.find(index, ligature))
}

/// Returns the size in bytes of a value record with format `vf`.
fn value_size(vf: u16) -> usize {
    2 * (vf & 0xFF).count_ones() as usize
}

/// Returns the offset of the x placement in a value record, if it has one.
fn x_placement_offset(vf: u16) -> Option<usize> {
    if vf & 0x0001 == 0 { None } else { Some(0) }
}

/// Returns the offset of the x advance in a value record, if it has one.
fn x_advance_offset(vf: u16) -> Option<usize> {
    if vf & 0x0004 == 0 {
        None
    } else {
        Some(2 * (vf & 0x0003).count_ones() as usize)
    }
}

/// Returns `(x_placement, x_advance)` for glyph `g` from single-adjustment
/// lookups (`GPOS` type 1, such as `halt` and `palt`). Returns `None` when no
/// lookup covers `g`.
pub(crate) fn single_pos(gpos: &[u8], lookups: &[u16], g: u16) -> Option<(i16, i16)> {
    let mut subtables = Subtables::new(gpos, 1, GPOS_EXTENSION);
    lookups
        .iter()
        .filter_map(|&index| subtables.find(index, |sub| single_value(sub, g)))
        .reduce(|(xp, xa), (next_xp, next_xa)| {
            (xp.saturating_add(next_xp), xa.saturating_add(next_xa))
        })
}

/// Reads `(x_placement, x_advance)` for glyph `g` from one `GPOS` type 1 subtable.
fn single_value(sub: &[u8], g: u16) -> Option<(i16, i16)> {
    let ci = coverage_index(coverage(sub)?, g)?;
    let vf = u16_at(sub, 4)?;
    let pos = match u16_at(sub, 0)? {
        1 => 6,
        2 => {
            let count = usize::from(u16_at(sub, 6)?);
            if ci >= count {
                return None;
            }
            8usize.checked_add(ci.checked_mul(value_size(vf))?)?
        }
        _ => return None,
    };
    let xp = match x_placement_offset(vf) {
        Some(o) => i16_at(sub, pos + o)?,
        None => 0,
    };
    let xa = match x_advance_offset(vf) {
        Some(o) => i16_at(sub, pos + o)?,
        None => 0,
    };
    Some((xp, xa))
}

/// Returns the x advance adjustment of the first glyph of a pair from the
/// pair adjustment lookups (`GPOS` type 2). The result is `None` when no
/// lookup has the pair.
pub(crate) fn pair_adjust(gpos: &[u8], lookups: &[u16], a: u16, b: u16) -> Option<i16> {
    let mut subtables = Subtables::new(gpos, 2, GPOS_EXTENSION);
    lookups
        .iter()
        .filter_map(|&index| subtables.find(index, |sub| pair_value(sub, a, b)))
        .reduce(i16::saturating_add)
}

/// Reads the x advance of the first glyph from one pair subtable.
fn pair_value(sub: &[u8], a: u16, b: u16) -> Option<i16> {
    let ci = coverage_index(coverage(sub)?, a)?;
    let vf1 = u16_at(sub, 4)?;
    let vf2 = u16_at(sub, 6)?;
    let (s1, s2) = (value_size(vf1), value_size(vf2));
    let read = |rec: &[u8], pos: usize| match x_advance_offset(vf1) {
        Some(o) => i16_at(rec, pos + o),
        None => Some(0),
    };
    match u16_at(sub, 0)? {
        1 => {
            let sets = usize::from(u16_at(sub, 8)?);
            if ci >= sets {
                return None;
            }
            let set = tail(sub, usize::from(u16_at(sub, 10 + 2 * ci)?))?;
            let n = usize::from(u16_at(set, 0)?);
            let rec = find_record(set, 2, n, 2 + s1 + s2, KEY, b)?;
            read(set, rec + 2)
        }
        2 => {
            let cd1 = tail(sub, usize::from(u16_at(sub, 8)?))?;
            let cd2 = tail(sub, usize::from(u16_at(sub, 10)?))?;
            let c1_count = usize::from(u16_at(sub, 12)?);
            let c2_count = usize::from(u16_at(sub, 14)?);
            let c1 = usize::from(class_of(cd1, a).unwrap_or(0));
            let c2 = usize::from(class_of(cd2, b).unwrap_or(0));
            if c1 >= c1_count || c2 >= c2_count {
                return Some(0);
            }
            let rec = c1
                .checked_mul(c2_count)?
                .checked_add(c2)?
                .checked_mul(s1 + s2)?
                .checked_add(16)?;
            read(sub, rec)
        }
        _ => None,
    }
}

/// Returns `(dx, dy)` placing `mark` onto `base` from mark-to-base attachment
/// lookups (`GPOS` type 4, format 1). Returns `None` when no lookup attaches
/// `mark` to `base`.
pub(crate) fn mark_to_base(
    gpos: &[u8],
    lookups: &[u16],
    base: u16,
    mark: u16,
) -> Option<(i16, i16)> {
    let mut subtables = Subtables::new(gpos, 4, GPOS_EXTENSION);
    lookups
        .iter()
        .find_map(|&index| subtables.find(index, |sub| mark_base_value(sub, base, mark)))
}

fn anchor_coords(table: &[u8], offset: u16) -> Option<(i16, i16)> {
    if offset == 0 {
        return None;
    }
    let anchor = tail(table, usize::from(offset))?;
    match u16_at(anchor, 0)? {
        1..=3 => Some((i16_at(anchor, 2)?, i16_at(anchor, 4)?)),
        _ => None,
    }
}

fn mark_base_value(sub: &[u8], base: u16, mark: u16) -> Option<(i16, i16)> {
    if u16_at(sub, 0)? != 1 {
        return None;
    }
    let mark_cov = tail(sub, usize::from(u16_at(sub, 2)?))?;
    let base_cov = tail(sub, usize::from(u16_at(sub, 4)?))?;
    let mark_index = coverage_index(mark_cov, mark)?;
    let base_index = coverage_index(base_cov, base)?;
    let class_count = usize::from(u16_at(sub, 6)?);
    if class_count == 0 {
        return None;
    }
    let mark_array = tail(sub, usize::from(u16_at(sub, 8)?))?;
    let base_array = tail(sub, usize::from(u16_at(sub, 10)?))?;
    if mark_index >= usize::from(u16_at(mark_array, 0)?) {
        return None;
    }
    let mark_rec = 2usize.checked_add(mark_index.checked_mul(4)?)?;
    let mark_class = usize::from(u16_at(mark_array, mark_rec)?);
    if mark_class >= class_count {
        return None;
    }
    let (mark_x, mark_y) = anchor_coords(mark_array, u16_at(mark_array, mark_rec + 2)?)?;
    if base_index >= usize::from(u16_at(base_array, 0)?) {
        return None;
    }
    let slot = base_index
        .checked_mul(class_count)?
        .checked_add(mark_class)?;
    let base_anchor_off = u16_at(base_array, 2usize.checked_add(slot.checked_mul(2)?)?)?;
    let (base_x, base_y) = anchor_coords(base_array, base_anchor_off)?;
    Some((base_x.saturating_sub(mark_x), base_y.saturating_sub(mark_y)))
}
