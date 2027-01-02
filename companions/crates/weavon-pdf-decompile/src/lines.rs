//! Turn the runs of a page into lines, one per column or table cell.

use super::*;
use crate::direction::{self, Direction};
use crate::unicode::private;
use alloc::collections::{BTreeMap, BTreeSet};
use core::cmp::Reverse;

/// A vertical strip without text between two columns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gutter {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}
impl Gutter {
    pub fn crossed(&self, r: Rect) -> bool {
        let middle = (self.left + self.right) / 2;
        r.x < middle && r.right() > middle
    }
    fn holds(&self, y: i32) -> bool {
        (self.top..=self.bottom).contains(&y)
    }
}
pub(crate) struct Sheet {
    pub lines: Vec<Block>,
    /// Lines that hold only spaces.
    pub blanks: Vec<Block>,
    pub em: i32,
    pub gutters: Vec<Gutter>,
    /// The columns have too little evidence, or some text is rotated.
    pub ambiguous: bool,
}

#[derive(Clone, Copy)]
struct Word<'a> {
    id: usize,
    run: &'a Run,
    /// The box without spaces at its ends.
    bounds: Rect,
    /// The box with them.
    full: Rect,
    /// Baseline of the line, which differs from the baseline of a script.
    line: i32,
    script: Option<Script>,
}
impl Word<'_> {
    fn blank(&self) -> bool {
        self.run.text.trim().is_empty()
    }
}
#[derive(Clone, Copy)]
struct Script {
    raised: bool,
    nested: bool,
}

/// Find runs that repeat an earlier run at the same place, as fake bold does.
fn overprints(words: &[Word<'_>], f: &mut Fuel) -> Result<BTreeMap<usize, usize>> {
    charge(f, words.len(), 32, 64)?;
    let mut order = words
        .iter()
        .enumerate()
        .map(|(i, w)| ((w.run.size, w.run.text.len(), w.bounds.x), i))
        .collect::<Vec<_>>();
    order.sort_unstable();
    let mut pairs = Vec::new();
    for (at, &((size, len, x), i)) in order.iter().enumerate() {
        let step = (size / 8).max(1);
        let near = order[at + 1..]
            .iter()
            .take_while(|(key, _)| (key.0, key.1) == (size, len) && key.2 - x <= step);
        for &((.., right), j) in near {
            f.step(1)?;
            let (a, b) = (&words[i], &words[j]);
            if a.run.baseline.abs_diff(b.run.baseline) <= step as u32
                && right - x <= a.bounds.w.min(b.bounds.w) / 2
                && a.run.text == b.run.text
            {
                f.reserve(16)?;
                pairs.push((i.max(j), i.min(j)))
            }
        }
    }
    pairs.sort_unstable();
    let mut twins = BTreeMap::new();
    for (later, first) in pairs {
        if !twins.contains_key(&words[first].id) {
            twins.entry(words[later].id).or_insert(words[first].id);
        }
    }
    Ok(twins)
}

/// Attach small raised or lowered runs to the line of the run beside them.
fn scripts(words: &mut [Word<'_>], f: &mut Fuel) -> Result<()> {
    words.sort_unstable_by_key(|w| (w.bounds.x, Reverse(w.run.size), w.id));
    let mut rows = words
        .iter()
        .enumerate()
        .map(|(i, w)| (w.run.baseline, i))
        .collect::<Vec<_>>();
    rows.sort_unstable();
    let tallest = words.iter().map(|w| w.run.size).max().unwrap_or(0);
    let mut reach = words.iter().map(|w| w.bounds.right()).collect::<Vec<_>>();
    for i in 0..words.len() {
        let w = words[i];
        if w.blank() {
            continue;
        }
        let size = w.run.size;
        let base = w.run.baseline;
        let at = |y: i32| rows.partition_point(|r| r.0 < y);
        let above = &rows[at(base - tallest * 2 / 5)..at(base)];
        let below = &rows[at(base + 1)..at(base + tallest * 7 / 10 + 1)];
        f.step(above.len() + below.len() + 4)?;
        let host = above
            .iter()
            .chain(below)
            .filter_map(|&(_, j)| {
                let h = &words[j];
                let em = h.run.size;
                let up = h.run.baseline - w.run.baseline;
                let raised = up * 5 >= em && up * 10 <= em * 7;
                let lowered = -up * 10 >= em && -up * 20 <= em * 7;
                let smaller = size * 10 <= em * 9 && size * 5 >= em * 2;
                let same_size = size == em && raised && w.run.text.chars().count() <= 3;
                let long = w.bounds.right() - h.bounds.right() > em * 5 || w.bounds.w > em * 5;
                if i == j || long || !(smaller && (raised || lowered) || same_size) {
                    return None;
                }
                let after = w.bounds.x - reach[j];
                let before = h.bounds.x - w.bounds.right();
                let beside = |gap: i32| gap * 5 >= -em && gap * 5 <= em * 2;
                if beside(after) && h.bounds.x <= w.bounds.x {
                    Some((0, after.abs(), j, raised))
                } else if beside(before) && raised {
                    Some((1, before.abs(), j, raised))
                } else {
                    None
                }
            })
            .min();
        let Some((_, _, j, raised)) = host else {
            continue;
        };
        reach[j] = reach[j].max(w.bounds.right());
        words[i].script = Some(Script {
            raised,
            nested: words[j].script.is_some(),
        });
        words[i].line = words[j].line;
    }
    Ok(())
}

/// Neighbours in one row that a gap, a rule or a gutter can separate.
struct Row<'a> {
    y: i32,
    words: Vec<Word<'a>>,
    /// Space in front of each word.
    gaps: Vec<i32>,
    rules: Vec<i32>,
}
impl<'a> Row<'a> {
    fn new(y: i32, words: Vec<Word<'a>>, rules: Vec<i32>) -> Self {
        let mut edge = words[0].bounds.x;
        let gaps = words
            .iter()
            .map(|w| {
                let gap = w.bounds.x - edge;
                if !w.blank() {
                    edge = edge.max(w.bounds.right());
                }
                gap
            })
            .collect();
        Self {
            y,
            words,
            gaps,
            rules,
        }
    }
    fn ruled(&self, i: usize) -> bool {
        let x = self.words[i].bounds.x;
        let gap = self.gaps[i].max(0);
        self.rules
            .iter()
            .any(|&r| (x - gap - 500..=x + 500).contains(&r))
    }
    /// Split into boxes at rules and at gaps of `limit` or more.
    fn pieces(&self, limit: i32) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for (i, w) in self.words.iter().enumerate().filter(|w| !w.1.blank()) {
            match out.last_mut() {
                Some(last) if self.gaps[i] < limit && !self.ruled(i) => {
                    *last = last.union(w.bounds)
                }
                _ => out.push(w.bounds),
            }
        }
        out
    }
    /// The word that starts at `x` after a gap wider than the others.
    fn stands_apart(&self, x: i32, em: i32) -> Option<usize> {
        let i = (1..self.words.len()).find(|&i| (self.words[i].bounds.x - x).abs() <= em / 5)?;
        let gap = self.gaps[i];
        let others = self.gaps[1..i].iter().chain(&self.gaps[i + 1..]);
        let widest = others.copied().max().unwrap_or(0);
        (gap * 20 >= em * 7 && gap * 5 >= widest * 7).then_some(i)
    }
}

/// Find strips that stay empty while text continues on both sides of them. One
/// row with text on both sides is enough when more rows start at the strip.
fn gutters(rows: &[Row<'_>], em: i32, f: &mut Fuel) -> Result<(Vec<Gutter>, bool)> {
    let limit = em * 7 / 10;
    let mut pieces = Vec::new();
    let mut edges = Vec::new();
    let mut margins = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        charge(f, row.words.len(), 40, row.rules.len() + 16)?;
        let found = row.pieces(limit);
        edges.extend(found.iter().skip(1).map(|r| (r.x, i)));
        margins.extend(found.first().map(|r| (r.x, i)));
        pieces.push(found);
    }
    edges.sort_unstable();
    margins.sort_unstable();
    let mut out = Vec::new();
    let mut doubtful = false;
    let mut at = 0;
    while at < edges.len() {
        let x = edges[at].0;
        let end = at + edges[at..].partition_point(|e| e.0 - x <= em / 4);
        let mut support = edges[at..end].iter().map(|e| e.1).collect::<Vec<_>>();
        at = end;
        let from = margins.partition_point(|m| m.0 < x);
        let to = margins.partition_point(|m| m.0 - x <= em / 4);
        support.extend(margins[from..to].iter().map(|m| m.1));
        f.step(support.len() + 1)?;
        support.sort_unstable();
        support.dedup();
        if support.len() < 2 {
            continue;
        }
        let line = x - em * 35 / 100;
        let strong = support.len() >= 3;
        let mut group = Vec::new();
        for i in support[0]..=support[support.len() - 1] + 1 {
            f.step(8)?;
            let crossed = i > support[support.len() - 1]
                || pieces[i].iter().any(|r| r.x < line && r.right() > line)
                    && !(strong && rows[i].stands_apart(x, em).is_some());
            if !crossed {
                group.push(i);
                continue;
            }
            let backed = group
                .iter()
                .filter(|i| support.binary_search(i).is_ok())
                .count();
            let side = |right: bool| {
                group
                    .iter()
                    .flat_map(|&i| &pieces[i])
                    .filter(move |r| (r.x >= line) == right)
            };
            let wide = |right| side(right).filter(|r| r.w >= em * 5).count() >= 2;
            if backed >= 2 && wide(false) && wide(true) {
                let edge = side(false)
                    .map(|r| r.right())
                    .filter(|&r| r <= line)
                    .max()
                    .unwrap_or(line);
                if backed >= 3 || x - edge >= em * 3 / 2 {
                    out.push(Gutter {
                        left: edge,
                        right: x,
                        top: rows[group[0]].y - em,
                        bottom: rows[group[group.len() - 1]].y + em / 4,
                    });
                } else {
                    doubtful = true;
                }
            }
            group.clear();
        }
        if out.len() > 256 {
            return Err(Error::Limit);
        }
    }
    Ok((out, doubtful))
}

/// Whether most characters of the document have one width. A typewriter face
/// then says nothing about code.
pub(crate) fn typewriter(pages: &[Page]) -> bool {
    let (mut fixed, mut all) = (0usize, 0usize);
    let mut last = ("", false);
    for run in pages.iter().flat_map(|p| &p.atoms).filter_map(Atom::run) {
        if last.0 != run.font {
            last = (&run.font, monospaced(&run.font))
        }
        let count = run.advances.len();
        all += count;
        fixed += if last.1 { count } else { 0 };
    }
    fixed * 2 > all
}
/// Whether a line is code. In a typewritten document only a line that is laid
/// out with spaces counts.
pub(crate) fn code(b: &Block, typewriter: bool) -> bool {
    monospaced(&b.font) && (!typewriter || b.text.trim().contains("   "))
}
fn monospaced(font: &str) -> bool {
    ["Courier", "Mono", "Consolas", "Menlo"]
        .iter()
        .any(|k| font.contains(k))
}

/// Build one line. The words are sorted by position.
fn assemble(page: usize, words: &[Word<'_>], twins: &BTreeMap<usize, Vec<usize>>) -> Block {
    let mut faces = BTreeMap::<(i32, &str), usize>::new();
    for w in words.iter().filter(|w| w.script.is_none()) {
        *faces.entry((w.run.size, &w.run.font)).or_default() += w.run.text.chars().count();
    }
    let ((size, font), _) = faces
        .into_iter()
        .max_by_key(|&((size, _), n)| (n, size))
        .unwrap_or(((words[0].run.size, &words[0].run.font), 0));
    let mut b = Block::new(page, Kind::Paragraph, words[0].bounds);
    b.size = size;
    b.font = font.into();
    let directions = words
        .iter()
        .map(|w| Direction::of(&w.run.text))
        .collect::<Vec<_>>();
    let order = direction::logical(&directions);
    let mixed = directions.contains(&Direction::Right) && directions.contains(&Direction::Left);
    b.ambiguous_text = mixed;
    let mut previous: Option<usize> = None;
    for i in order {
        let w = words[i];
        let between = |side: fn(&Word<'_>) -> Rect| {
            previous.map_or(0, |p| {
                let (l, r) = (p.min(i), p.max(i));
                side(&words[r]).x - side(&words[l]).right()
            })
        };
        let (gap, shift) = (between(|w| w.bounds), between(|w| w.full));
        if previous.is_some()
            && gap > w.run.size / 5
            && !b.text.ends_with(char::is_whitespace)
            && !w.run.text.starts_with(char::is_whitespace)
        {
            b.text.push(' ');
            b.advances.push(gap);
        } else if let Some(last) = b.advances.last_mut() {
            *last = last.saturating_add(shift).max(0);
        }
        let start = b.text.len();
        b.text.push_str(&w.run.text);
        b.advances.extend(&w.run.advances);
        let range = start..b.text.len();
        b.sources.push(SourceSpan {
            atom: w.id,
            range: range.clone(),
            trace: Trace::Kept,
        });
        b.sources.extend(
            twins
                .get(&w.id)
                .into_iter()
                .flatten()
                .map(|&atom| SourceSpan {
                    atom,
                    range: 0..0,
                    trace: Trace::Overprint { of: w.id },
                }),
        );
        b.ambiguous_text |= w.run.unproven || w.run.text.contains(private);
        if let Some(script) = w.script {
            b.ambiguous_text |= script.nested;
            let kind = if script.raised {
                InlineKind::Superscript
            } else {
                InlineKind::Subscript
            };
            match b.inlines.last_mut() {
                Some(last) if last.kind == kind && last.range.end == start => {
                    last.range.end = range.end
                }
                _ => b.inlines.push(Inline { range, kind }),
            }
        }
        if !w.blank() {
            b.bounds = if b.text.trim().len() == w.run.text.trim().len() {
                w.bounds
            } else {
                b.bounds.union(w.bounds)
            };
        }
        previous = Some(i);
    }
    b
}

pub(crate) fn read(page: &Page, p: usize, f: &mut Fuel) -> Result<Sheet> {
    let mut sizes = BTreeMap::<i32, usize>::new();
    let mut words = Vec::new();
    let mut lines = Vec::new();
    for (id, a) in page.atoms.iter().enumerate() {
        let Some(run) = a.run() else { continue };
        if run.rotated {
            let mut b = Block::new(p, Kind::Sidenote, a.bounds);
            b.sources.push(SourceSpan {
                atom: id,
                range: 0..run.text.len(),
                trace: Trace::Kept,
            });
            b.font = run.font.clone();
            b.text = run.text.clone();
            b.advances = run.advances.clone();
            b.size = run.size;
            lines.push(b);
            continue;
        }
        *sizes.entry(run.size).or_default() += run.text.chars().count();
        words.push(Word {
            id,
            run,
            bounds: run.ink(a.bounds),
            full: a.bounds,
            line: run.baseline,
            script: None,
        });
    }
    let em = sizes
        .into_iter()
        .max_by_key(|&(size, count)| (count, Reverse(size)))
        .map_or(12000, |s| s.0);
    let mut blanks = Vec::new();
    let mut ambiguous = !lines.is_empty();
    let repeated = overprints(&words, f)?;
    let mut twins = BTreeMap::<usize, Vec<usize>>::new();
    for (&twin, &of) in &repeated {
        twins.entry(of).or_default().push(twin);
    }
    words.retain(|w| !repeated.contains_key(&w.id));
    scripts(&mut words, f)?;
    words.sort_unstable_by_key(|w| (w.line, w.bounds.x, w.id));
    let mut uprights = page
        .atoms
        .iter()
        .filter(|a| matches!(a.paint, Paint::Rule) && a.bounds.h > a.bounds.w)
        .map(|a| a.bounds)
        .collect::<Vec<_>>();
    uprights.sort_unstable_by_key(|r| (r.y, r.x));
    let mut rows = Vec::new();
    let mut rest = words.as_mut_slice();
    while let Some(first) = rest.first() {
        let y = first.line;
        let end = rest.partition_point(|w| w.line - y <= first.run.size.min(em) / 4);
        let (row, next) = rest.split_at_mut(end);
        rest = next;
        row.sort_unstable_by_key(|w| (w.bounds.x, w.id));
        let middle = y - em / 4;
        let above = uprights.partition_point(|r| r.y <= middle);
        f.step(above + row.len() * 2 + 1)?;
        let rules = uprights[..above]
            .iter()
            .filter(|r| r.bottom() >= middle)
            .map(|r| r.x + r.w / 2)
            .collect();
        rows.push(Row::new(y, row.to_vec(), rules));
    }
    let (gutters, doubtful) = gutters(&rows, em, f)?;
    ambiguous |= doubtful;
    for row in &rows {
        charge(f, row.words.len(), 64, row.rules.len() + gutters.len() + 8)?;
        let splits = gutters
            .iter()
            .filter(|g| g.holds(row.y))
            .filter_map(|g| {
                (1..row.words.len()).find(|&i| {
                    let x = row.words[i].bounds.x;
                    x >= g.right - em / 5 && x - row.gaps[i].max(0) <= g.right - em * 35 / 100
                })
            })
            .collect::<Vec<_>>();
        let mut start = 0;
        for i in 1..=row.words.len() {
            if i == row.words.len()
                || row.gaps[i] > em * 3 / 2
                || row.ruled(i)
                || splits.contains(&i)
            {
                let part = &row.words[start..i];
                let line = assemble(p, part, &twins);
                if part.iter().all(Word::blank) {
                    blanks.push(line)
                } else {
                    lines.push(line)
                }
                start = i;
            }
        }
    }
    charge(f, lines.len(), 0, 32)?;
    Ok(Sheet {
        lines,
        blanks,
        em,
        gutters,
        ambiguous,
    })
}

/// Words that the document prints in one piece, in lower case.
pub(crate) struct Lexicon(BTreeSet<String>);
impl Lexicon {
    pub fn read(sheets: &[Sheet], f: &mut Fuel) -> Result<Self> {
        let mut words = BTreeSet::new();
        for line in sheets.iter().flat_map(|s| &s.lines) {
            charge(f, line.text.len() + 1, 8, 24)?;
            let cut = line.text.trim_end().ends_with(['-', '\u{ad}']);
            let mut tokens = line.text.split_whitespace().peekable();
            while let Some(token) = tokens.next() {
                let word = token.trim_matches(|c: char| !c.is_alphanumeric());
                if word.is_empty() || cut && tokens.peek().is_none() {
                    continue;
                }
                f.reserve(96)?;
                words.insert(word.to_lowercase());
            }
        }
        Ok(Self(words))
    }
    /// Whether the document prints this word, or the same word with another
    /// short ending.
    pub fn knows(&self, word: &str) -> bool {
        let word = word.to_lowercase();
        if self.0.contains(&word) {
            return true;
        }
        const ENDINGS: [&str; 6] = ["s", "es", "ed", "d", "ing", "ly"];
        ENDINGS.iter().any(|end| {
            self.0.contains(&alloc::format!("{word}{end}"))
                || word
                    .strip_suffix(end)
                    .is_some_and(|stem| stem.len() > 3 && self.0.contains(stem))
        })
    }
}
