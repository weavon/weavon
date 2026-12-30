use super::{
    Catalog, D, Drawing, Observation, Occurrence,
    wire::{Error::*, *},
};
use crate::raster::Shape;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{self, Write},
    rc::Rc,
};
use weavon_base::{
    Fuel,
    json::{JsonRef as J, JsonValue},
};

pub fn score([j, c, t, a]: [u64; 4]) -> u64 {
    (45 * j + 35 * c + 15 * t + 5 * a + 50) / 100
}

type Parts = [u16; 4];
pub(super) type Row = Rc<[Parts]>;

/// Split `count` items into the fewest windows of at most `most` and of one size.
pub(super) fn windows(count: usize, most: usize) -> usize {
    count.div_ceil(count.div_ceil(most).max(1)).max(1)
}

/// Measure each outline against each reference, in the order of the outlines.
pub(super) fn measure(
    observed: &Observation,
    catalog: &Catalog<'_>,
    verified: &BTreeMap<D, Row>,
    f: &mut Fuel,
) -> Result<Vec<Row>> {
    let width = catalog.rows.len();
    let count = width.checked_mul(observed.outlines.len()).ok_or(Limit)?;
    if count > (32 << 20) / 10 {
        return Err(Limit);
    }
    f.reserve(observed.outlines.len() * 64)?;
    let known = observed
        .outlines
        .iter()
        .map(|(key, _)| verified.get(key).cloned());
    let mut rows = Vec::from_iter(known);
    let missing = Vec::from_iter((0..rows.len()).filter(|&i| rows[i].is_none()));
    let mut first = BTreeMap::new();
    let same = catalog.rows.iter().enumerate();
    let same = Vec::from_iter(same.map(|(j, r)| *first.entry(super::sha(r.outline)).or_insert(j)));
    // Each window draws the references again, and the grant pays for every drawing.
    let most = missing.len().div_ceil(5).clamp(128, 512);
    for window in missing.chunks(windows(missing.len(), most)) {
        f.reserve(window.len() * width * size_of::<Parts>() * 2)?;
        let mut parts = vec![[0u16; 4]; window.len() * width];
        let mut shapes = Vec::with_capacity(window.len());
        for &i in window {
            shapes.push(Shape::drawn(observed.outlines[i].1.as_bytes(), f)?);
        }
        for (j, r) in catalog.rows.iter().enumerate() {
            f.step(r.outline.len())?;
            if same[j] != j {
                for row in parts.chunks_exact_mut(width) {
                    row[j] = row[same[j]];
                }
                continue;
            }
            let variants = Shape::variants(r.outline.as_bytes(), f)?;
            for (row, shape) in parts.chunks_exact_mut(width).zip(&shapes) {
                row[j] = shape.nearest(&variants, f)?.map(|v| v as u16);
            }
        }
        for (&i, row) in window.iter().zip(parts.chunks_exact(width)) {
            rows[i] = Some(Rc::from(row));
        }
    }
    rows.into_iter().collect::<Option<_>>().ok_or(Invalid)
}

pub(super) fn evidence(
    out: &mut impl Write,
    source: D,
    inventory: D,
    observed: &Observation,
    catalog: &Catalog<'_>,
    rows: &[Row],
) -> io::Result<()> {
    let (normalization, references) = catalog.pins();
    write!(
        out,
        r#"{{"schema":"weavon.glyph_evidence","schema_version":"1.0","source_pdf":"{source}","text_show_inventory":"{inventory}","references":"{references}","normalization":"{normalization}","glyphs":["#
    )?;
    for (i, ((key, _), row)) in observed.outlines.iter().zip(rows).enumerate() {
        if i > 0 {
            out.write_all(b",")?;
        }
        write!(out, r#"{{"outline_sha256":"{key}","distances":["#)?;
        for (j, [a, b, c, d]) in row.iter().enumerate() {
            if j > 0 {
                out.write_all(b",")?;
            }
            write!(out, "[{a},{b},{c},{d}]")?;
        }
        out.write_all(b"]}")?;
    }
    out.write_all(b"],\"occurrences\":[")?;
    for (i, o) in observed.occurrences().enumerate() {
        if i > 0 {
            out.write_all(b",")?;
        }
        match o.drawing {
            Drawing::Outline(glyph) => {
                write!(out, r#"{{"glyph":{glyph},"occurrence_id":"g{i}"}}"#)?
            }
            Drawing::Unavailable(reason) => write!(
                out,
                r#"{{"occurrence_id":"g{i}","unavailable":"{reason}"}}"#
            )?,
        }
    }
    out.write_all(b"]}")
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
    super::row(include_str!("forms.tsv"), text)
        .unwrap_or(text)
        .into()
}

/// Whether fonts draw both characters with one outline.
fn alike(a: char, b: char, f: &mut Fuel) -> Result<bool> {
    // Each line lists the characters that fonts draw exactly like its first one.
    let table = include_str!("lookalikes.txt");
    f.step(table.len())?;
    Ok(table
        .lines()
        .any(|line| line.starts_with(a) && line.contains(b)))
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct Lines {
    leftward: bool,
    downward: bool,
}

impl Lines {
    fn of(observed: &Observation, start: usize) -> (Self, usize) {
        let mut lines = Self::default();
        for (offset, &kind) in observed.shown[start..].iter().enumerate() {
            let o = &observed.kinds[kind as usize];
            if offset != 0 && o.starts_page {
                return (lines, start + offset);
            }
            lines.downward |= o.vertical;
            for c in o.text.chars().filter(|c| c.is_alphabetic()) {
                lines.leftward |= matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}'
                    | '\u{fe70}'..='\u{fefc}' | '\u{10800}'..='\u{10fff}'
                    | '\u{1e800}'..='\u{1efff}');
                lines.downward |= matches!(c, '\u{1100}'..='\u{11ff}' | '\u{1800}'..='\u{18af}'
                    | '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7ff}'
                    | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe4f}'
                    | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}');
            }
        }
        (lines, observed.shown.len())
    }
}

fn is_bar(text: &str) -> bool {
    matches!(text, "|" | "l" | "I")
}
fn is_dash(text: &str) -> bool {
    matches!(text, "-" | "–" | "—" | "−" | "_")
}

fn turned(text: &str, shown: &str) -> bool {
    is_dash(text) && is_bar(shown) || is_bar(text) && is_dash(shown)
}

fn mirrored(a: &str, b: &str) -> bool {
    super::row(include_str!("mirrors.tsv"), a) == Some(b)
}

/// Whether one drawing can stand for both texts in a correct document.
fn same_reading(a: &str, b: &str, lines: Lines, f: &mut Fuel) -> Result<bool> {
    // Small capitals draw a letter as its capital.
    let small = |a: char, b: char| a.to_uppercase().eq([b]);
    let mut each = |a: &str, b: &str| -> Result<bool> {
        if a.chars().count() != b.chars().count() {
            return Ok(false);
        }
        for (a, b) in a.chars().zip(b.chars()) {
            if !(a == b || small(a, b) || small(b, a) || alike(a, b, f)?) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    Ok(each(a, b)?
        || each(&equivalent(a), &equivalent(b))?
        || lines.leftward && mirrored(a, b)
        || lines.downward && (a == "|" && is_dash(b) || is_dash(a) && b == "|"))
}

/// The class of a character in a table of ascending ranges.
fn class(table: &'static str, c: char) -> Option<&'static str> {
    for line in table.lines() {
        let mut fields = line.split('\t');
        let mut bound = || u32::from_str_radix(fields.next()?, 16).ok();
        let (low, high) = (bound()?, bound()?);
        if u32::from(c) < low {
            return None;
        }
        if u32::from(c) <= high {
            return fields.next();
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ink {
    Blank,
    Either,
    Needed,
}

/// Whether a correct drawing of the text has ink.
fn ink(text: &str) -> Ink {
    let mut all = Ink::Blank;
    for c in text.chars() {
        match class(include_str!("ink.tsv"), c) {
            Some("blank") => {}
            Some(_) => all = Ink::Either,
            None => return Ink::Needed,
        }
    }
    all
}
pub(super) fn needs_ink(text: &str) -> bool {
    ink(text) == Ink::Needed
}
pub(super) fn is_blank(text: &str) -> bool {
    ink(text) == Ink::Blank
}

/// Count the letters that a reader sees. A mark belongs to its letter, and a joiner
/// makes one letter of its neighbours. A cursive font can draw a whole word as one
/// glyph, so letters of Arabic and Syriac do not count.
fn letters(text: &str) -> usize {
    let mut joined = false;
    let mut starts = |c: char| {
        let kind = class(include_str!("clusters.tsv"), c);
        let cursive =
            matches!(c, '\u{600}'..='\u{77f}' | '\u{870}'..='\u{8ff}' | '\u{fb50}'..='\u{fefc}');
        let start = !joined && !cursive && kind.is_none() && !matches!(c, '\u{300}'..='\u{36f}');
        joined = kind == Some("joiner");
        start
    };
    text.chars().filter(|&c| starts(c)).count()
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
    Variant,
    Mirror,
    Turn,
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
    let Some((nearest, rival)) = rivals().min_by_key(|&(r, d)| (d, r.class)) else {
        return Ok(Match::Abstain);
    };
    let class = nearest.class;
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
        let capital = text.to_uppercase();
        let drawn = || catalog.rows.iter().filter(|r| r.class == class);
        Ok(
            if text == "/" && is_bar(nearest.text)
                || text == "|" && nearest.text == "/"
                || drawn().any(|r| r.text == capital)
            {
                Match::Variant
            } else if drawn().any(|r| mirrored(text, r.text)) {
                Match::Mirror
            } else if turned(text, nearest.text) {
                Match::Turn
            } else {
                Match::Discrepancy
            },
        )
    } else {
        Ok(Match::Abstain)
    }
}

pub(super) fn decide(
    observed: &Observation,
    catalog: &Catalog<'_>,
    rows: &[Row],
    f: &mut Fuel,
) -> Result<Vec<Match>> {
    let policy = JsonValue::parse(catalog.policy, f)?;
    f.reserve(observed.kinds.len())?;
    let mut decided = BTreeMap::new();
    let mut matches = Vec::with_capacity(observed.kinds.len());
    for kind in &observed.kinds {
        let Drawing::Outline(glyph) = kind.drawing else {
            matches.push(Match::Abstain);
            continue;
        };
        let pair = (glyph, kind.text.as_ref());
        if let Some(&known) = decided.get(&pair) {
            matches.push(known);
            continue;
        }
        let row = &rows[glyph as usize];
        f.reserve(row.len() * 8 + 64)?;
        let scores = Vec::from_iter(row.iter().map(|x| score(x.map(u64::from))));
        let found = classify(&kind.text, &scores, catalog, policy.root(), f)?;
        decided.insert(pair, found);
        matches.push(found);
    }
    Ok(matches)
}

/// The rules that one kind breaks wherever the document shows it.
struct Verdict {
    blank: bool,
    unmapped: bool,
    expanded: bool,
    polarity: bool,
    /// The text continues the syllable of the glyph before it.
    follows: bool,
    /// The text ends with a sign that joins the next letter.
    joins: bool,
}

impl Verdict {
    fn of(o: &Occurrence) -> Self {
        let text = o.text.as_ref();
        let drawn = match o.drawing {
            Drawing::Outline(_) => Some(true),
            Drawing::Unavailable("empty_outline") => Some(false),
            Drawing::Unavailable(_) => None,
        };
        let ink = ink(text);
        let known = || {
            let unicode = include_str!("decompositions.txt").lines();
            let collected = include_str!("font/expansions.txt").lines();
            unicode.chain(collected).any(|s| s == text)
        };
        let mark = |c: Option<char>| c.and_then(|c| class(include_str!("clusters.tsv"), c));
        Self {
            blank: ink == Ink::Blank,
            unmapped: text.is_empty() && !o.leader && !o.replaced && drawn == Some(true),
            expanded: letters(text) >= 4 && !emoji_sequence(text) && !known(),
            polarity: !text.is_empty()
                && !o.replaced
                && match ink {
                    Ink::Blank => drawn == Some(true),
                    Ink::Either => false,
                    Ink::Needed => drawn == Some(false),
                },
            follows: text.is_empty() || mark(text.chars().next()).is_some(),
            joins: mark(text.chars().next_back()) == Some("joiner"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Reading<'a> {
    choices: Vec<&'a str>,
    lines: Lines,
}

#[derive(Clone, Copy)]
struct Frequency {
    first: usize,
    count: usize,
}

impl Reading<'_> {
    fn restrict(&mut self, other: &Self, f: &mut Fuel) -> Result<()> {
        let lines = Lines {
            leftward: self.lines.leftward || other.lines.leftward,
            downward: self.lines.downward || other.lines.downward,
        };
        f.step(self.choices.len() * other.choices.len())?;
        let mut kept = 0;
        for i in 0..self.choices.len() {
            for b in &other.choices {
                if same_reading(self.choices[i], b, lines, f)? {
                    self.choices[kept] = self.choices[i];
                    kept += 1;
                    break;
                }
            }
        }
        self.choices.truncate(kept);
        Ok(())
    }

    fn conflicts(uses: HashMap<Self, Frequency>, flags: &mut [Flags], f: &mut Fuel) -> Result<()> {
        if uses.len() < 2 {
            return Ok(());
        }
        let mut ranked = Vec::from_iter(uses);
        ranked.sort_unstable_by_key(|(_, r)| (std::cmp::Reverse(r.count), r.first));
        let mut accepted = Vec::new();
        // Two lookalikes of a third letter can still disagree with one another.
        'reading: for (mut current, frequency) in ranked {
            for old in &accepted {
                current.restrict(old, f)?;
                if current.choices.is_empty() {
                    flags[frequency.first].duplicate = true;
                    continue 'reading;
                }
            }
            for old in &mut accepted {
                old.restrict(&current, f)?;
            }
            accepted.push(current);
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Flags {
    duplicate: bool,
    discrepancy: bool,
}

const SYLLABLE_GLYPHS: usize = 32;

pub(super) fn findings(observed: &Observation, matches: &[Match], f: &mut Fuel) -> Result<String> {
    f.reserve(observed.kinds.len() * size_of::<Verdict>())?;
    let verdicts = Vec::from_iter(observed.kinds.iter().map(Verdict::of));
    let kind = |i: usize| observed.shown[i] as usize;
    f.reserve(
        observed.shown.len() * size_of::<Flags>()
            + observed.outlines.len() * size_of::<HashMap<Reading, Frequency>>()
            + SYLLABLE_GLYPHS * size_of::<&str>(),
    )?;
    let mut readings = vec![HashMap::<Reading, Frequency>::new(); observed.outlines.len()];
    let mut flags = vec![Flags::default(); observed.shown.len()];
    let mut reading = Reading {
        choices: Vec::with_capacity(SYLLABLE_GLYPHS),
        lines: Lines::default(),
    };
    let mut end = 0;
    let mut syllable = 0..0;
    for (i, flag) in flags.iter_mut().enumerate() {
        if i == end {
            (reading.lines, end) = Lines::of(observed, i);
        }
        // A shaper can reorder the glyphs of a syllable, and a writer then gives each
        // glyph the text of another one. So each glyph may have any text of its syllable.
        if i == syllable.end {
            let next = (i + 1..end).take(SYLLABLE_GLYPHS - 1);
            let inside = |j: &usize| verdicts[kind(*j)].follows || verdicts[kind(j - 1)].joins;
            syllable = i..i + 1 + next.take_while(inside).count();
            let inked = syllable.clone().map(kind).filter(|&k| !verdicts[k].blank);
            reading.choices.clear();
            reading
                .choices
                .extend(inked.map(|k| observed.kinds[k].text.as_ref()));
            reading.choices.sort_unstable();
            reading.choices.dedup();
        }
        let (o, verdict) = (&observed.kinds[kind(i)], &verdicts[kind(i)]);
        if let Drawing::Outline(glyph) = o.drawing
            && !verdict.blank
            && !o.replaced
        {
            let uses = &mut readings[glyph as usize];
            f.step(reading.choices.len())?;
            if let Some(old) = uses.get_mut(&reading) {
                old.count += 1;
            } else {
                f.reserve(
                    4 * size_of::<(Reading, Frequency)>()
                        + reading.choices.len() * size_of::<&str>(),
                )?;
                uses.insert(reading.clone(), Frequency { first: i, count: 1 });
            }
        }
        let found = matches[kind(i)];
        flag.discrepancy = found == Match::Discrepancy
            || found == Match::Mirror && !reading.lines.leftward
            || found == Match::Turn && !reading.lines.downward;
    }
    for uses in readings {
        Reading::conflicts(uses, &mut flags, f)?;
    }
    let mut out = String::from("[");
    for (i, flag) in flags.iter().enumerate() {
        let verdict = &verdicts[kind(i)];
        let mut emit = |rule: &str| {
            if out.len() > 1 {
                out.push(',')
            }
            out.push_str(&format!(r#"{{"occurrence_id":"g{i}","rule":"{rule}"}}"#));
        };
        if verdict.unmapped {
            emit("unmapped_visible_glyph")
        }
        if verdict.expanded {
            emit("multi_char_expansion")
        }
        if flag.duplicate {
            emit("duplicate_outline_divergent_mapping")
        }
        if flag.discrepancy {
            emit("glyph_mapping_discrepancy")
        }
        if verdict.polarity {
            emit("ink_text_polarity_mismatch")
        }
        if out.len() > 32 << 20 {
            return Err(Limit);
        }
    }
    out.push(']');
    f.reserve(out.len())?;
    Ok(out)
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
