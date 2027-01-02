//! Find headers, footers and page numbers. A line leaves the body only when
//! other pages prove that it repeats or counts.

use super::*;
use crate::lines::Sheet;
use alloc::collections::BTreeMap;

const NUMBERED: [&str; 12] = [
    "page", "p", "pg", "of", "seite", "von", "página", "pagina", "de", "sur", "di", "s",
];

/// A page number that stands alone, with its value.
pub(crate) fn numeral(text: &str) -> Option<(bool, i64)> {
    let text = text.trim().trim_matches(['-', '–', '—', '·', ' ']);
    if !text.is_empty() && text.len() <= 6 && text.bytes().all(|b| b.is_ascii_digit()) {
        return Some((false, text.parse().ok()?));
    }
    roman(text).map(|n| (true, n))
}
/// Read a roman numeral up to 89 in its usual spelling.
pub(crate) fn roman(text: &str) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    if text != lower && text != text.to_ascii_uppercase() {
        return None;
    }
    const TENS: [&str; 9] = ["", "x", "xx", "xxx", "xl", "l", "lx", "lxx", "lxxx"];
    const ONES: [&str; 10] = ["", "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix"];
    (1..90)
        .find(|&n| {
            lower
                .strip_prefix(TENS[n / 10])
                .is_some_and(|rest| rest == ONES[n % 10])
        })?
        .try_into()
        .ok()
}
/// Prices, shares and decimal numbers never count as running matter.
fn amount(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.contains(['$', '€', '£', '¥', '%'])
        || bytes
            .windows(3)
            .any(|w| w[0].is_ascii_digit() && b".,".contains(&w[1]) && w[2].is_ascii_digit())
}
/// The first number of a line such as "Page 3 of 10", and the line without it.
fn counted(text: &str) -> Option<(String, i64)> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let value = rest[..end].parse().ok()?;
    Some((alloc::format!("{}#{}", &text[..start], &rest[end..]), value))
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Side {
    Top,
    Bottom,
}
/// The rows near one page edge, from the edge inward.
struct Margin {
    side: Side,
    rows: Vec<Vec<usize>>,
    /// Distance from each row to the next row inward.
    gaps: Vec<i32>,
}
fn margins(blocks: &[Block], height: i32) -> [Margin; 2] {
    let mut order = (0..blocks.len()).collect::<Vec<_>>();
    order.sort_unstable_by_key(|&i| (blocks[i].bounds.y, i));
    let mut rows: Vec<(Rect, Vec<usize>)> = Vec::new();
    for i in order {
        let r = blocks[i].bounds;
        match rows.last_mut() {
            Some((area, ids)) if r.y + r.h / 2 < area.bottom() => {
                *area = area.union(r);
                ids.push(i)
            }
            _ => rows.push((r, alloc::vec![i])),
        }
    }
    let (height, band) = (i64::from(height), i64::from(height) * 12 / 100);
    let walk = |side, rows: Vec<&(Rect, Vec<usize>)>| {
        let near = |r: Rect| match side {
            Side::Top => i64::from(r.bottom()) <= band,
            Side::Bottom => i64::from(r.y) >= height - band,
        };
        let distance = |a: Rect, b: Rect| (b.y - a.bottom()).max(a.y - b.bottom());
        let count = rows.iter().take_while(|r| near(r.0)).count();
        Margin {
            side,
            gaps: (0..count)
                .map(|i| {
                    rows.get(i + 1)
                        .map_or(i32::MAX, |next| distance(rows[i].0, next.0))
                })
                .collect(),
            rows: rows[..count].iter().map(|r| r.1.clone()).collect(),
        }
    };
    [
        walk(Side::Top, rows.iter().collect()),
        walk(Side::Bottom, rows.iter().rev().collect()),
    ]
}

/// Page counts per printed line and per page number offset.
#[derive(Default)]
struct Evidence {
    lines: BTreeMap<(Side, String, i32), Vec<usize>>,
    numbers: BTreeMap<(Side, String, bool, i64), Vec<usize>>,
}
fn note(pages: &mut Vec<usize>, page: usize) {
    if pages.last() != Some(&page) {
        pages.push(page)
    }
}
impl Evidence {
    fn repeats(&self, side: Side, b: &Block) -> usize {
        let place = b.bounds.y / 4000;
        let text = b.text.trim().to_lowercase();
        (place - 1..=place + 1)
            .filter_map(|y| self.lines.get(&(side, text.clone(), y)))
            .map(Vec::len)
            .sum()
    }
    fn number(b: &Block) -> Option<(String, bool, i64)> {
        if let Some((roman, value)) = numeral(&b.text) {
            return Some((String::new(), roman, value));
        }
        counted(&b.text.trim().to_lowercase()).map(|(mask, value)| (mask, false, value))
    }
    fn counts(&self, side: Side, b: &Block) -> usize {
        Self::number(b)
            .and_then(|(mask, roman, value)| {
                self.numbers
                    .get(&(side, mask, roman, value - b.page as i64))
            })
            .map_or(0, Vec::len)
    }
    fn add(&mut self, side: Side, b: &Block) {
        let text = b.text.trim().to_lowercase();
        note(
            self.lines
                .entry((side, text, b.bounds.y / 4000))
                .or_default(),
            b.page,
        );
        if let Some((mask, roman, value)) = Self::number(b) {
            let key = (side, mask, roman, value - b.page as i64);
            note(self.numbers.entry(key).or_default(), b.page);
        }
    }
}
/// Whether the words around a page number only say that it is one.
fn page_label(b: &Block) -> bool {
    b.text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .all(|w| NUMBERED.contains(&w.to_lowercase().as_str()))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Verdict {
    Body,
    Weak,
    Strong,
}
fn judge(seen: &Evidence, side: Side, blocks: &[Block], row: &[usize]) -> Verdict {
    let mut verdict = Verdict::Strong;
    for &i in row {
        let b = &blocks[i];
        if b.kind != Kind::Paragraph || amount(&b.text) {
            return Verdict::Body;
        }
        let number = numeral(&b.text).is_some();
        let counts = seen.counts(side, b);
        if row.len() == 1 && counts >= 2 && (number || page_label(b)) {
            continue;
        }
        if !number && seen.repeats(side, b) >= 2 {
            continue;
        }
        if counts < 3 {
            return Verdict::Body;
        }
        verdict = Verdict::Weak;
    }
    verdict
}

/// Give running matter its kind. A line that could be either stays in the body
/// and is marked.
pub(crate) fn mark(sheets: &mut [Sheet], pages: &[Page], f: &mut Fuel) -> Result<()> {
    let mut seen = Evidence::default();
    let mut edges = Vec::new();
    for (sheet, page) in sheets.iter().zip(pages) {
        charge(f, sheet.lines.len(), 64, 64)?;
        let found = margins(&sheet.lines, page.height);
        for margin in &found {
            for &i in margin.rows.iter().flatten() {
                let b = &sheet.lines[i];
                charge(f, b.text.len() + 1, 8, 24)?;
                f.reserve(512)?;
                if b.kind == Kind::Paragraph {
                    seen.add(margin.side, b);
                }
            }
        }
        edges.push(found);
    }
    for (sheet, margins) in sheets.iter_mut().zip(&edges) {
        for margin in margins {
            let mut verdicts = Vec::new();
            for row in &margin.rows {
                for &i in row {
                    charge(f, sheet.lines[i].text.len() + 1, 0, 64)?;
                }
                verdicts.push(judge(&seen, margin.side, &sheet.lines, row));
            }
            let mut count = verdicts.iter().take_while(|&&v| v != Verdict::Body).count();
            while count > 0 && margin.gaps[count - 1] < sheet.em * 5 / 4 {
                count -= 1;
            }
            for (k, row) in margin.rows.iter().enumerate() {
                for &i in row {
                    let b = &mut sheet.lines[i];
                    let number = numeral(&b.text).is_some_and(|n| !n.0 || row.len() == 1);
                    if k >= count {
                        b.ambiguous_role |= verdicts[k] != Verdict::Body
                            || seen.repeats(margin.side, b) >= 2
                            || number && (row.len() == 1 || seen.counts(margin.side, b) >= 2);
                        continue;
                    }
                    b.ambiguous_role |= verdicts[k] == Verdict::Weak;
                    b.kind = match margin.side {
                        _ if number => Kind::Folio,
                        Side::Top => Kind::Header,
                        Side::Bottom => Kind::Footer,
                    };
                }
            }
        }
    }
    Ok(())
}
