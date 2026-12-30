use super::{
    Catalog, Drawing, Observation, Occurrence, sha,
    wire::{Error::*, *},
};
use crate::raster::Shape;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    rc::Rc,
};
use weavon_base::{
    Fuel,
    hash::{Digest32 as D, Sha256},
    json::{JsonRef as J, JsonValue},
};

pub fn score([j, c, t, a]: [u64; 4]) -> u64 {
    (45 * j + 35 * c + 15 * t + 5 * a + 50) / 100
}

type Parts = [u16; 4];
pub(super) type Row = Rc<[Parts]>;
pub(super) type Rows = BTreeMap<D, Row>;

pub(super) fn measure(
    observed: &Observation,
    catalog: &Catalog<'_>,
    verified: &Rows,
    f: &mut Fuel,
) -> Result<Rows> {
    let width = catalog.rows.len();
    let count = width.checked_mul(observed.outlines.len()).ok_or(Limit)?;
    if count > (32 << 20) / 10 {
        return Err(Limit);
    }
    f.reserve(observed.outlines.len() * 256)?;
    let mut rows = Rows::new();
    let mut missing = Vec::new();
    for (&key, outline) in &observed.outlines {
        if let Some(row) = verified.get(&key) {
            rows.insert(key, row.clone());
        } else {
            missing.push((key, outline));
        }
    }
    for chunk in missing.chunks(192) {
        f.reserve(chunk.len() * width * 16)?;
        let mut parts = vec![[0u16; 4]; chunk.len() * width];
        let mut shapes = Vec::with_capacity(chunk.len());
        for (_, outline) in chunk {
            shapes.push(Shape::drawn(outline.as_bytes(), f)?);
        }
        let mut seen = BTreeMap::new();
        for (j, r) in catalog.rows.iter().enumerate() {
            f.step(r.outline.len())?;
            if let Some(other) = seen.insert(sha(r.outline), j) {
                for row in parts.chunks_exact_mut(width) {
                    row[j] = row[other];
                }
                continue;
            }
            let variants = Shape::variants(r.outline.as_bytes(), f)?;
            for (row, shape) in parts.chunks_exact_mut(width).zip(&shapes) {
                row[j] = shape.nearest(&variants, f)?.map(|v| v as u16);
            }
        }

        for ((key, _), row) in chunk.iter().zip(parts.chunks_exact(width)) {
            rows.insert(*key, Rc::from(row));
        }
    }
    Ok(rows)
}

pub(super) fn evidence(
    source: &[u8],
    observed: &Observation,
    inventory: &str,
    catalog: &Catalog<'_>,
    rows: &Rows,
    f: &mut Fuel,
) -> Result<String> {
    let mut out = format!(
        r#"{{"schema":"weavon.glyph_evidence","schema_version":"1.0","source_pdf":"{}","text_show_inventory":"{}","references":"{}","normalization":"{}","glyphs":["#,
        Sha256::digest(source),
        sha(inventory),
        sha(&catalog.manifest),
        sha(catalog.policy)
    );

    let estimate =
        observed.shown.len() * 44 + observed.outlines.len() * (catalog.rows.len() * 17 + 104);
    out.reserve_exact(estimate.min(32 << 20));
    let mut indices = BTreeMap::new();
    for (i, key) in observed.outlines.keys().enumerate() {
        indices.insert(*key, i);
        let row = rows.get(key).ok_or(Invalid)?;
        if i > 0 {
            out.push(',')
        }
        out.push_str(&format!(r#"{{"outline_sha256":"{key}","distances":["#));
        for (j, [a, b, c, d]) in row.iter().enumerate() {
            if j > 0 {
                out.push(',')
            }
            write!(out, "[{a},{b},{c},{d}]").map_err(|_| Invalid)?;
            if out.len() > 32 << 20 {
                return Err(Limit);
            }
        }
        out.push_str("]}");
    }
    out.push_str("],\"occurrences\":[");
    for (i, o) in observed.shown.iter().enumerate() {
        if i > 0 {
            out.push(',')
        }
        match &o.drawing {
            Drawing::Outline(key, _) => out.push_str(&format!(
                r#"{{"glyph":{},"occurrence_id":"g{i}"}}"#,
                indices.get(key).ok_or(Invalid)?
            )),
            Drawing::Unavailable(reason) => out.push_str(&format!(
                r#"{{"occurrence_id":"g{i}","unavailable":"{reason}"}}"#
            )),
        }
        if out.len() > 32 << 20 {
            return Err(Limit);
        }
    }
    out.push_str("]}");
    f.reserve(out.len())?;
    Ok(out)
}

fn equivalent(text: &str) -> std::borrow::Cow<'_, str> {
    if let Some(c @ '가'..='힣') = text.chars().next()
        && text.len() == c.len_utf8()
    {
        let n = c as u32 - 0xac00;
        let mut jamo = String::with_capacity(9);
        for point in [0x1100 + n / 588, 0x1161 + (n % 588) / 28, 0x11a7 + n % 28] {
            if point != 0x11a7
                && let Some(c) = char::from_u32(point)
            {
                jamo.push(c)
            }
        }
        return jamo.into();
    }
    if text.is_ascii() || text.chars().count() != 1 {
        return text.into();
    }
    static FORMS: std::sync::LazyLock<Vec<(&str, &str)>> = std::sync::LazyLock::new(|| {
        include_str!("forms.tsv")
            .lines()
            .filter_map(|s| s.split_once('\t'))
            .collect()
    });
    FORMS
        .binary_search_by_key(&text, |pair| pair.0)
        .map_or(text, |i| FORMS[i].1)
        .into()
}

fn same_reading(a: &str, b: &str) -> bool {
    if a == b || equivalent(a) == equivalent(b) {
        return true;
    }
    if a.chars().count() != 1 || b.chars().count() != 1 {
        return false;
    }
    [
        "AΑА",
        "BΒВ",
        "CϹС",
        "EΕЕ",
        "HΗН",
        "IΙІ",
        "JЈ",
        "KΚК",
        "MΜМ",
        "NΝ",
        "OΟО",
        "PΡР",
        "SЅ",
        "TΤТ",
        "XΧХ",
        "YΥҮ",
        "ZΖ",
        "aа",
        "cс",
        "eе",
        "iі",
        "jј",
        "oοо",
        "pρр",
        "sѕ",
        "xх",
        "yу",
        "-\u{ad}‐‑",
        ";;",
        "ىی",
        "'’ʼ",
        "··",
    ]
    .iter()
    .any(|set| set.contains(a) && set.contains(b))
}

fn emoji_sequence(text: &str) -> bool {
    text.contains('\u{200d}')
        && text.split('\u{200d}').all(|part| {
            let mut chars = part.chars();
            matches!(
                chars.next(),
                Some('\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}')
            ) && chars.all(|c| matches!(c, '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}'))
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Match {
    Support,
    Discrepancy,
    Abstain,
}

fn classify(
    text: &str,
    scores: &[u64],
    catalog: &Catalog<'_>,
    policy: J<'_>,
    f: &mut Fuel,
) -> Result<Match> {
    let rows = || catalog.rows.iter().zip(scores.iter().copied());
    f.step(scores.len() * 5)?;
    let mut own = BTreeSet::new();
    let mut families = BTreeSet::new();
    let mut claimed = 1000;
    for (r, d) in rows().filter(|(r, _)| r.text == text) {
        own.insert(r.class);
        families.insert(r.family);
        claimed = claimed.min(d);
    }
    if own.is_empty() {
        return Ok(Match::Abstain);
    }
    let rivals = || rows().filter(|(r, _)| !own.contains(r.class));
    let Some((rival, class)) = rivals().map(|(r, d)| (d, r.class)).min() else {
        return Ok(Match::Abstain);
    };
    let s = field(policy, "support")?;
    if claimed <= number(s, "distance")? && rival >= claimed + number(s, "margin")? {
        return Ok(Match::Support);
    }
    let Some(next) = rivals()
        .filter(|(r, _)| r.class != class)
        .map(|(_, d)| d)
        .min()
    else {
        return Ok(Match::Abstain);
    };
    let d = field(policy, "discrepancy")?;
    let close = number(d, "family")?;
    let agrees = rows()
        .filter(|(r, dist)| r.class == class && *dist <= close && families.contains(r.family))
        .map(|(r, _)| r.family)
        .collect::<BTreeSet<_>>();
    if claimed >= number(d, "distance")?
        && rival <= number(d, "rival")?
        && claimed >= rival + number(d, "margin")?
        && next >= rival + number(d, "next")?
        && agrees.len() >= 2
    {
        Ok(Match::Discrepancy)
    } else {
        Ok(Match::Abstain)
    }
}

pub(super) type Decisions = BTreeMap<(D, Rc<str>), (usize, Match)>;

pub(super) fn findings(
    observed: &Observation,
    catalog: &Catalog<'_>,
    rows: &Rows,
    decisions: &mut Decisions,
    f: &mut Fuel,
) -> Result<(String, u64)> {
    let policy = JsonValue::parse(catalog.policy, f)?;

    let mut seen = BTreeMap::new();
    let mut measured = 0;
    let mut out = String::from("[");
    for (
        i,
        Occurrence {
            drawing,
            leader,
            text,
            ..
        },
    ) in observed.shown.iter().map(Rc::as_ref).enumerate()
    {
        let mut emit = |kind: &str| {
            if out.len() > 1 {
                out.push(',')
            }
            out.push_str(&format!(r#"{{"occurrence_id":"g{i}","rule":"{kind}"}}"#));
        };
        if text.is_empty() && !leader && matches!(drawing, Drawing::Outline(..)) {
            emit("unmapped_visible_glyph")
        }
        if text.chars().count() >= 4
            && !emoji_sequence(text)
            && !include_str!("decompositions.txt")
                .lines()
                .any(|s| s == text.as_ref())
        {
            emit("multi_char_expansion")
        }
        let blank = text
            .chars()
            .all(|c| c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}'));
        let ink = match drawing {
            Drawing::Outline(key, _) => {
                if !blank
                    && seen
                        .insert(*key, text.as_ref())
                        .is_some_and(|old| !same_reading(old, text))
                {
                    emit("duplicate_outline_divergent_mapping")
                }
                let pair = (*key, text.clone());
                let matched = if let Some(&(_, m)) = decisions.get(&pair) {
                    m
                } else {
                    let parts = rows.get(key).ok_or(Invalid)?;
                    f.reserve(parts.len() * 8 + 128)?;
                    let scores = parts
                        .iter()
                        .map(|x| score(x.map(u64::from)))
                        .collect::<Vec<_>>();
                    let m = classify(text, &scores, catalog, policy.root(), f)?;
                    decisions.insert(pair, (i, m));
                    m
                };
                match matched {
                    Match::Discrepancy => {
                        measured += 1;
                        emit("glyph_mapping_discrepancy")
                    }
                    Match::Support => measured += 1,
                    Match::Abstain => {}
                }
                Some(true)
            }
            Drawing::Unavailable("empty_outline") => Some(false),
            Drawing::Unavailable(_) => None,
        };
        if !text.is_empty() && ink == Some(blank) {
            emit("ink_text_polarity_mismatch")
        }
        if out.len() > 32 << 20 {
            return Err(Limit);
        }
    }

    out.push(']');
    f.reserve(out.len())?;
    Ok((out, measured))
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn rounds_half_up_in_thousandths() {
        assert_eq!(score([1, 0, 0, 0]), 0);
        assert_eq!(score([1, 0, 0, 1]), 1);
        assert_eq!(score([1000, 1000, 1000, 1000]), 1000);
    }
}
