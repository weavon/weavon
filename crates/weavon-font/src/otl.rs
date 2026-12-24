//! The OpenType layout tables `GSUB` and `GPOS`: feature lists, lookups,
//! coverage and class tables, and the few lookup types that the shaper uses.

use std::cmp::Ordering;

use crate::reader::{binary_search, i16_at, tag_at, tail, u16_at, u32_at};

/// The largest number of lookup references that one feature scan reads.
/// A hostile font can point many feature records at one long lookup list;
/// the cap keeps the scan bounded.
pub(crate) const MAX_LOOKUP_REFERENCES: usize = 16_384;

/// Returns the sorted lookup indices of all features with the tag `feature`.
///
/// The function reads the feature list directly. It does not select a script
/// or a language system, which is enough for the default features of one
/// script. Each lookup index occurs once, and the scan stops after
/// [`MAX_LOOKUP_REFERENCES`] references.
pub(crate) fn feature_lookups(table: &[u8], feature: [u8; 4]) -> Vec<u16> {
    let mut out = Vec::new();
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

/// Maximum combined subtables inspected per shaping/kerning lookup call.
const MAX_SUBTABLES_PER_CALL: usize = 64;
/// Maximum ligature candidates inspected per ligature set.
const MAX_LIGATURES_PER_SET: usize = 1024;

/// Visits the subtables of lookup `index` with their lookup types, stopping
/// early once `remaining` reaches 0 or `f` returns `true`. An extension
/// subtable (`ext_kind`) is replaced by the subtable it points to.
fn visit_subtables<'a>(
    table: &'a [u8],
    index: u16,
    ext_kind: u16,
    remaining: &mut usize,
    f: &mut impl FnMut(u16, &'a [u8]) -> bool,
) -> bool {
    if *remaining == 0 {
        return true;
    }
    let Some(list) = u16_at(table, 8).map(usize::from) else {
        return false;
    };
    if index >= u16_at(table, list).unwrap_or(0) {
        return false;
    }
    let Some(off) = u16_at(table, list + 2 + 2 * usize::from(index)) else {
        return false;
    };
    let lookup = list + usize::from(off);
    let Some(kind) = u16_at(table, lookup) else {
        return false;
    };
    let n = usize::from(u16_at(table, lookup + 4).unwrap_or(0));
    for k in 0..n {
        if *remaining == 0 {
            return true;
        }
        *remaining -= 1;
        let Some(sub_off) = u16_at(table, lookup + 6 + 2 * k) else {
            break;
        };
        let Some(sub) = tail(table, lookup + usize::from(sub_off)) else {
            continue;
        };
        let (eff_kind, eff_sub) = if kind == ext_kind {
            let (Some(1), Some(real), Some(ext_off)) =
                (u16_at(sub, 0), u16_at(sub, 2), u32_at(sub, 4))
            else {
                continue;
            };
            let Some(real_sub) = usize::try_from(ext_off).ok().and_then(|o| tail(sub, o)) else {
                continue;
            };
            (real, real_sub)
        } else {
            (kind, sub)
        };
        if f(eff_kind, eff_sub) {
            return true;
        }
    }
    false
}

/// Returns the coverage index of glyph `g`.
pub(crate) fn coverage_index(cov: &[u8], g: u16) -> Option<usize> {
    match u16_at(cov, 0)? {
        1 => {
            let n = usize::from(u16_at(cov, 2)?);
            let off = binary_search(cov, 4, n, 2, |o| Some(u16_at(cov, o)?.cmp(&g)))?;
            Some((off - 4) / 2)
        }
        2 => {
            let n = usize::from(u16_at(cov, 2)?);
            let off = binary_search(cov, 4, n, 6, |o| {
                let start = u16_at(cov, o)?;
                let end = u16_at(cov, o + 2)?;
                Some(if end < g {
                    Ordering::Less
                } else if start > g {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                })
            })?;
            let start = u16_at(cov, off)?;
            let index = u16_at(cov, off + 4)?;
            Some(usize::from(index) + usize::from(g - start))
        }
        _ => None,
    }
}

/// Returns the class of glyph `g` in a class definition table.
fn class_of(cd: &[u8], g: u16) -> u16 {
    let class = match u16_at(cd, 0) {
        Some(1) => (|| {
            let start = u16_at(cd, 2)?;
            let count = u16_at(cd, 4)?;
            let i = g.checked_sub(start)?;
            if i >= count {
                return None;
            }
            u16_at(cd, 6 + 2 * usize::from(i))
        })(),
        Some(2) => (|| {
            let n = usize::from(u16_at(cd, 2)?);
            let off = binary_search(cd, 4, n, 6, |o| {
                let start = u16_at(cd, o)?;
                let end = u16_at(cd, o + 2)?;
                Some(if end < g {
                    Ordering::Less
                } else if start > g {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                })
            })?;
            u16_at(cd, off + 4)
        })(),
        _ => None,
    };
    class.unwrap_or(0)
}

/// Returns the coverage table of a subtable whose coverage offset is at 2.
fn coverage(sub: &[u8]) -> Option<&[u8]> {
    tail(sub, usize::from(u16_at(sub, 2)?))
}

/// Applies the first single substitution of `lookups` that covers `g`.
pub(crate) fn single_subst(gsub: &[u8], lookups: &[u16], g: u16) -> Option<u16> {
    let mut remaining = MAX_SUBTABLES_PER_CALL;
    let mut found = None;
    for &index in lookups {
        if remaining == 0 {
            break;
        }
        visit_subtables(gsub, index, 7, &mut remaining, &mut |kind, sub| {
            if kind != 1 {
                return false;
            }
            let Some(ci) = coverage(sub).and_then(|c| coverage_index(c, g)) else {
                return false;
            };
            let result = match u16_at(sub, 0) {
                Some(1) => u16_at(sub, 4).map(|delta| g.wrapping_add(delta)),
                Some(2) => {
                    let count = usize::from(u16_at(sub, 4).unwrap_or(0));
                    if ci < count {
                        u16_at(sub, 6 + 2 * ci)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if result.is_some() {
                found = result;
                return true;
            }
            false
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Applies the first ligature substitution of `lookups` that matches the
/// start of `glyphs`. Returns the ligature glyph and the number of glyphs
/// that it replaces.
pub(crate) fn ligature_subst(gsub: &[u8], lookups: &[u16], glyphs: &[u16]) -> Option<(u16, usize)> {
    let &first = glyphs.first()?;
    let mut remaining = MAX_SUBTABLES_PER_CALL;
    let mut found = None;
    for &index in lookups {
        if remaining == 0 {
            break;
        }
        visit_subtables(gsub, index, 7, &mut remaining, &mut |kind, sub| {
            if kind != 4 || u16_at(sub, 0) != Some(1) {
                return false;
            }
            let Some(ci) = coverage(sub).and_then(|c| coverage_index(c, first)) else {
                return false;
            };
            let sets = usize::from(u16_at(sub, 4).unwrap_or(0));
            if ci >= sets {
                return false;
            }
            let Some(set) = u16_at(sub, 6 + 2 * ci).and_then(|o| tail(sub, usize::from(o))) else {
                return false;
            };
            let n = usize::from(u16_at(set, 0).unwrap_or(0)).min(MAX_LIGATURES_PER_SET);
            for k in 0..n {
                let Some(lig) = u16_at(set, 2 + 2 * k).and_then(|o| tail(set, usize::from(o)))
                else {
                    break;
                };
                let (Some(lig_glyph), Some(comp)) = (u16_at(lig, 0), u16_at(lig, 2)) else {
                    continue;
                };
                let comp = usize::from(comp);
                if comp == 0 || comp > glyphs.len() {
                    continue;
                }
                let matches =
                    (1..comp).all(|j| u16_at(lig, 4 + 2 * (j - 1)) == glyphs.get(j).copied());
                if matches {
                    found = Some((lig_glyph, comp));
                    return true;
                }
            }
            false
        });
        if found.is_some() {
            return found;
        }
    }
    None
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
    let mut total: Option<(i16, i16)> = None;
    let mut remaining = MAX_SUBTABLES_PER_CALL;
    for &index in lookups {
        if remaining == 0 {
            break;
        }
        visit_subtables(gpos, index, 9, &mut remaining, &mut |kind, sub| {
            if kind != 1 {
                return false;
            }
            if let Some((xp, xa)) = single_value(sub, g) {
                let (prev_xp, prev_xa) = total.unwrap_or((0, 0));
                total = Some((prev_xp.saturating_add(xp), prev_xa.saturating_add(xa)));
                return true;
            }
            false
        });
    }
    total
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
    let mut total: Option<i16> = None;
    let mut remaining = MAX_SUBTABLES_PER_CALL;
    for &index in lookups {
        if remaining == 0 {
            break;
        }
        visit_subtables(gpos, index, 9, &mut remaining, &mut |kind, sub| {
            if kind != 2 {
                return false;
            }
            if let Some(v) = pair_value(sub, a, b) {
                total = Some(total.unwrap_or(0).saturating_add(v));
                return true;
            }
            false
        });
    }
    total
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
            let rec = binary_search(set, 2, n, 2 + s1 + s2, |o| Some(u16_at(set, o)?.cmp(&b)))?;
            read(set, rec + 2)
        }
        2 => {
            let cd1 = tail(sub, usize::from(u16_at(sub, 8)?))?;
            let cd2 = tail(sub, usize::from(u16_at(sub, 10)?))?;
            let c1_count = usize::from(u16_at(sub, 12)?);
            let c2_count = usize::from(u16_at(sub, 14)?);
            let c1 = usize::from(class_of(cd1, a));
            let c2 = usize::from(class_of(cd2, b));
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
