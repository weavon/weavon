//! Read the paint a second time and compare it with the recovered document.
//!
//! The recovery code builds lines from the top down: rows, gutters, columns,
//! paragraphs. This module starts from the finished text. It takes each pair of
//! neighbouring runs and asks whether the page shows them as neighbours. It
//! shares no decision with the recovery code, and a missing answer counts as a
//! disagreement.

use super::*;
use crate::unicode::{right_to_left, unspaced};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec,
};
use core::ops::Range;

/// How many source atoms a second reading of the page confirms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meaning {
    pub total: usize,
    pub confirmed: usize,
}

#[derive(Clone, Copy)]
struct Token<'a> {
    atom: usize,
    text: &'a str,
    left: i32,
    right: i32,
    base: i32,
    size: i32,
}
impl Token<'_> {
    fn backward(&self) -> bool {
        self.text.contains(right_to_left)
    }
    fn overlap(&self, left: i32, right: i32) -> bool {
        self.left < right && self.right > left
    }
}
struct View<'a> {
    /// Text of the page, sorted by baseline.
    tokens: Vec<Token<'a>>,
    uprights: Vec<Rect>,
    /// The size of most characters.
    body: i32,
}
impl<'a> View<'a> {
    fn new(page: &'a Page, twins: &BTreeSet<usize>) -> Self {
        let mut sizes = BTreeMap::<i32, usize>::new();
        let mut tokens = Vec::new();
        for (atom, a) in page.atoms.iter().enumerate() {
            if let Some(r) = a.run()
                && !twins.contains(&atom)
                && !r.text.trim().is_empty()
            {
                *sizes.entry(r.size).or_default() += r.text.chars().count();
                tokens.push(token(atom, a.bounds, r));
            }
        }
        tokens.sort_unstable_by_key(|t| (t.base, t.left, t.atom));
        Self {
            tokens,
            body: sizes
                .into_iter()
                .max_by_key(|s| s.1)
                .map_or(12_000, |s| s.0),
            uprights: page
                .atoms
                .iter()
                .filter(|a| matches!(a.paint, Paint::Rule) && a.bounds.h > a.bounds.w)
                .map(|a| a.bounds)
                .collect(),
        }
    }
    fn near(&self, from: i32, to: i32, f: &mut Fuel) -> Result<&[Token<'a>]> {
        let start = self.tokens.partition_point(|t| t.base < from);
        let end = self.tokens.partition_point(|t| t.base <= to).max(start);
        f.step(end - start + 32)?;
        Ok(&self.tokens[start..end])
    }
    fn ruled(&self, y: i32, left: i32, right: i32, f: &mut Fuel) -> Result<bool> {
        f.step(self.uprights.len() + 1)?;
        Ok(self.uprights.iter().any(|r| {
            let x = r.x + r.w / 2;
            r.y < y && r.bottom() > y && x > left && x < right
        }))
    }
    /// The right edge of the text block that holds this line, as its narrowest
    /// and its widest value. Text to the right of the line ends the block
    /// earlier. Text to the right of another line can do that too.
    fn margins(&self, line: &Seen<'_>, f: &mut Fuel) -> Result<(i32, i32)> {
        let reach = self.body * 40;
        let mut edges = BTreeMap::<i32, (i32, i32, i32)>::new();
        let mut wall = i32::MAX;
        for t in self.near(line.base - reach, line.base + reach, f)? {
            if (t.base - line.base).abs() < line.size && t.left >= line.right {
                wall = wall.min(t.left);
            }
            let edge = edges.entry(t.base).or_insert((t.left, t.right, i32::MAX));
            if t.left - edge.1 < self.body * 7 / 10 {
                *edge = (edge.0.min(t.left), edge.1.max(t.right), edge.2);
            } else {
                edge.2 = edge.2.min(t.left);
            }
        }
        let ours = || {
            edges
                .values()
                .filter(|e| (e.0 - line.left).abs() <= self.body * 3)
        };
        let column = ours()
            .map(|e| e.2)
            .filter(|&x| x >= line.right)
            .min()
            .unwrap_or(i32::MAX);
        let narrow = ours().map(|e| e.1).filter(|&x| x <= column).max();
        let widest = ours().map(|e| e.1).max();
        let clamp = |x: Option<i32>| x.unwrap_or(line.right).min(wall).max(line.right);
        Ok((clamp(narrow), clamp(widest)))
    }
}
fn fixed_width(font: &str) -> bool {
    ["Courier", "Mono", "Consolas", "Menlo"]
        .iter()
        .any(|k| font.contains(k))
}
fn token<'a>(atom: usize, bounds: Rect, r: &'a Run) -> Token<'a> {
    let bounds = r.ink(bounds);
    Token {
        atom,
        text: &r.text,
        left: bounds.x,
        right: bounds.right(),
        base: r.baseline,
        size: r.size,
    }
}

/// One printed line inside a block or a cell.
#[derive(Clone)]
struct Seen<'a> {
    parts: Vec<(Token<'a>, Range<usize>)>,
    base: i32,
    size: i32,
    left: i32,
    right: i32,
}
impl<'a> Seen<'a> {
    fn new(t: Token<'a>, range: Range<usize>) -> Self {
        Self {
            base: t.base,
            size: t.size,
            left: t.left,
            right: t.right,
            parts: vec![(t, range)],
        }
    }
    fn text(&self, block: &'a str) -> &'a str {
        let end = self.parts.last().map_or(0, |p| p.1.end);
        block.get(self.parts[0].1.start..end).unwrap_or("")
    }
    fn holds(&self, t: &Token<'_>) -> bool {
        let (up, right) = (self.base - t.base, t.left - self.right);
        let size = self.size.max(t.size);
        let beside = right * 10 >= -size * 3;
        let before = (self.left - t.right) * 10 >= -size * 3;
        up.abs() * 10 <= size * 7 && (beside || t.backward() && before)
    }
    fn push(&mut self, t: Token<'a>, range: Range<usize>) {
        if t.size > self.size {
            self.size = t.size;
            self.base = t.base;
        }
        self.left = self.left.min(t.left);
        self.right = self.right.max(t.right);
        self.parts.push((t, range));
    }
}

fn closed(text: &str) -> bool {
    text.trim_end()
        .trim_end_matches(|c: char| "\"'”’»)]".contains(c))
        .ends_with(|c: char| ".!?:;…。！？：；".contains(c))
}
/// Whether the text of a line up to `end` can stand apart from the rest, as a
/// list sign, a number or a currency sign does.
fn label(b: &Block, line: &Seen<'_>, end: usize) -> bool {
    let text = b.text.get(line.parts[0].1.start..end).unwrap_or("").trim();
    let core = text.trim_matches(|c: char| !c.is_alphanumeric());
    let short = core.chars().count() == 1 || crate::chrome::roman(core).is_some();
    let counts = core.chars().all(|c| c.is_ascii_digit() || c == '.');
    let table = matches!(b.kind, Kind::Table(_));
    core.is_empty() || !table && (short || counts)
}
fn low(text: &str) -> bool {
    text.trim_start()
        .chars()
        .find(|c| c.is_alphanumeric())
        .is_some_and(char::is_lowercase)
}
fn hyphenated(text: &str) -> bool {
    text.ends_with(['-', '\u{ad}', '\u{2010}'])
}
fn width_of_first_word(t: &Token<'_>) -> i32 {
    let all = t.text.chars().count().max(1) as i64;
    let word = t
        .text
        .split_whitespace()
        .next()
        .map_or(0, |w| w.chars().count()) as i64;
    (i64::from(t.right - t.left) * word / all) as i32
}

/// A block and its printed lines, one list for each cell.
type Entry<'a> = (&'a Block, &'a Vec<Vec<Seen<'a>>>);
struct Check<'a> {
    pages: &'a [Page],
    sound: Vec<Vec<bool>>,
    /// Most of the document has a fixed-width face, so the face does not show
    /// code.
    typed: bool,
}
impl<'a> Check<'a> {
    fn doubt(&mut self, b: &Block) {
        for s in &b.sources {
            self.sound[b.page][s.atom] = false;
        }
    }
    fn doubt_token(&mut self, page: usize, t: &Token<'_>) {
        self.sound[page][t.atom] = false;
    }

    /// Split a block into printed lines, and check that its characters are the
    /// characters of its runs in the same order.
    fn read(&mut self, b: &'a Block) -> Vec<Vec<Seen<'a>>> {
        let page = &self.pages[b.page];
        let mut parts = Vec::new();
        for s in &b.sources {
            let atom = &page.atoms[s.atom];
            if let Some(r) = atom.run()
                && !matches!(s.trace, Trace::Overprint { .. })
            {
                parts.push((token(s.atom, atom.bounds, r), s.range.clone()));
            }
        }
        parts.sort_by_key(|p| p.1.start);
        let solid = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
        let mut end = 0;
        let mut tab = false;
        let mut cells = vec![Vec::<Seen<'a>>::new()];
        for (t, range) in parts {
            let between = b.text.get(end..range.start);
            let kept = b.text.get(range.clone()).unwrap_or("");
            let same = kept == t.text
                || hyphenated(t.text) && t.text.strip_prefix(kept).is_some_and(hyphenated);
            if between.is_none_or(|s| solid(s) > 0) || !same {
                self.doubt(b);
                return Vec::new();
            }
            end = range.end;
            tab |= between.is_some_and(|s| s.contains('\t'));
            if t.text.trim().is_empty() {
                continue;
            }
            if core::mem::take(&mut tab) {
                cells.push(Vec::new())
            }
            let last = cells.len() - 1;
            match cells[last].last_mut() {
                Some(line) if line.holds(&t) => line.push(t, range),
                _ => cells[last].push(Seen::new(t, range)),
            }
        }
        if b.text.get(end..).is_none_or(|s| solid(s) > 0) {
            self.doubt(b);
            return Vec::new();
        }
        cells
    }

    /// Check spaces, scripts and skipped text inside one printed line.
    fn line(&mut self, b: &Block, line: &Seen<'_>, view: &View<'_>, f: &mut Fuel) -> Result<()> {
        for (t, range) in &line.parts {
            let offset = (line.base - t.base) * 100;
            let raised = offset > line.size * 12;
            let lowered = offset < -line.size * 9;
            let marked = |up: bool| {
                b.inlines.iter().any(|s| {
                    s.range.start <= range.start
                        && s.range.end >= range.end
                        && match s.kind {
                            InlineKind::Superscript | InlineKind::Note(_) => up,
                            InlineKind::Subscript => !up,
                            InlineKind::Math => false,
                        }
                })
            };
            f.step(b.inlines.len() + 1)?;
            if raised != marked(true) || lowered != marked(false) {
                self.doubt_token(b.page, t);
            }
        }
        let y = line.base - line.size / 4;
        for pair in line.parts.windows(2) {
            let [(a, before), (c, after)] = pair else {
                continue;
            };
            let gap = if c.backward() && a.backward() {
                a.left - c.right
            } else {
                c.left - a.right
            };
            let size = a.size.min(c.size);
            let printed = a.text.ends_with(char::is_whitespace)
                || c.text.starts_with(char::is_whitespace)
                || after.start > before.end;
            let (wide, tight) = (gap >= size / 5, gap <= size / 5);
            let doubtful = gap > size * 7 / 50 && gap < size / 5 && !printed;
            let (from, to) = (a.right.min(c.right), a.left.max(c.left));
            let near = view.near(line.base - line.size * 7 / 10, line.base + line.size / 3, f)?;
            let skipped = near.iter().any(|t| {
                let middle = t.left + (t.right - t.left) / 2;
                t.atom != a.atom && t.atom != c.atom && middle > from && middle < to
            });
            let blank = after.start > before.end;
            if wide && !printed
                || tight && blank && gap < size * 3 / 20
                || doubtful
                || skipped
                || view.ruled(y, from, to, f)?
                || gap * 10 >= size * 9 && !label(b, line, before.end)
                || gap * 10 >= size * 7 && self.gutter(line, from, to, view, f)?
            {
                self.doubt_token(b.page, a);
                self.doubt_token(b.page, c);
            }
        }
        Ok(())
    }
    /// Whether a line close by leaves the same strip empty between two texts.
    fn gutter(
        &self,
        line: &Seen<'_>,
        from: i32,
        to: i32,
        view: &View<'_>,
        f: &mut Fuel,
    ) -> Result<bool> {
        let middle = from + (to - from) / 2;
        let mut rows = BTreeMap::<i32, (bool, bool, bool)>::new();
        for t in view.near(line.base - line.size * 2, line.base + line.size * 2, f)? {
            if (t.base - line.base).abs() * 2 > line.size {
                let row = rows.entry(t.base).or_default();
                row.0 |= t.right <= middle;
                row.1 |= t.left >= middle;
                row.2 |= t.overlap(middle - line.size / 5, middle + line.size / 5);
            }
        }
        Ok(rows.values().any(|r| r.0 && r.1 && !r.2))
    }

    /// Check the step from one printed line to the next one of its paragraph.
    fn feed(
        &mut self,
        b: &Block,
        above: &Seen<'_>,
        below: &Seen<'_>,
        words: &BTreeSet<String>,
        view: &View<'_>,
        f: &mut Fuel,
    ) -> Result<()> {
        let (last, end) = &above.parts[above.parts.len() - 1];
        let (first, start) = &below.parts[0];
        let size = above.size.max(below.size);
        let step = below.base - above.base;
        let (left, right) = (above.left.min(below.left), above.right.max(below.right));
        let mut sound = step * 10 >= size * 8
            && step * 10 <= size * 26
            && above.left < below.right
            && below.left < above.right;
        let near = view.near(above.base - size / 3, below.base + size / 3, f)?;
        sound &= !near.iter().any(|t| {
            let ours = |line: &Seen<'_>| line.parts.iter().any(|p| p.0.atom == t.atom);
            if ours(above) || ours(below) {
                return false;
            }
            let level = |line: &Seen<'_>| (t.base - line.base).abs() * 5 <= size;
            let close = |line: &Seen<'_>| {
                t.left - line.right < size * 7 / 10 && line.left - t.right < size * 7 / 10
            };
            if level(above) {
                close(above)
            } else if level(below) {
                close(below)
            } else {
                t.overlap(left, right)
            }
        });
        let (_, margin) = view.margins(above, f)?;
        let room = margin - above.right - width_of_first_word(first);
        let centred = (above.left + above.right - below.left - below.right).abs() <= size;
        let text = above.text(&b.text);
        let dash = last.text;
        let open = !closed(text) || hyphenated(dash);
        let sentence = open && (low(below.text(&b.text)) || !b.text.is_ascii());
        sound &= room <= size || sentence && (centred || room <= size * 5);
        if hyphenated(dash) {
            f.step(b.text.len())?;
            sound &= seam(b, end.end, start.start, dash, words);
        } else {
            let from = text.chars().next_back().unwrap_or(' ');
            let to = below.text(&b.text).chars().next().unwrap_or(' ');
            let tight = "–—/".contains(from) || unspaced(from) || unspaced(to);
            let blank = start.start > end.end || from.is_whitespace() || to.is_whitespace();
            sound &= blank != tight || from.is_whitespace();
        }
        if !sound {
            for (t, _) in above.parts.iter().chain(&below.parts) {
                self.doubt_token(b.page, t);
            }
        }
        Ok(())
    }

    /// Two paragraphs that touch are two only when the last line of the first one
    /// ends early. After a full line, the page does not show an end. A line of
    /// less than five times its size is a word on its own.
    fn full_end(
        &mut self,
        a: Entry<'_>,
        b: Entry<'_>,
        view: &View<'_>,
        f: &mut Fuel,
    ) -> Result<()> {
        let (Some(above), Some(below)) = (
            a.1.last().and_then(|lines| lines.last()),
            b.1.first().and_then(|lines| lines.first()),
        ) else {
            return Ok(());
        };
        let (margin, _) = view.margins(above, f)?;
        let own = a.1.iter().chain(b.1).flatten().map(|l| l.right).max();
        let margin = margin.max(own.unwrap_or(margin));
        let room = margin - above.right - width_of_first_word(&below.parts[0].0);
        if room <= above.size && above.right - above.left >= above.size * 5 {
            self.doubt(a.0);
            self.doubt(b.0);
        }
        Ok(())
    }

    /// A paragraph must not stop in the middle of a sentence. A full stop is no
    /// proof of an end when the next line starts in lower case.
    fn boundary(
        &mut self,
        a: (&Block, &Seen<'_>),
        b: (&Block, &Seen<'_>),
        around: (&[Entry<'_>], &[Entry<'_>]),
        view: &View<'_>,
        f: &mut Fuel,
    ) -> Result<()> {
        let ((a, above), (b, below)) = (a, b);
        let size = above.size.max(below.size);
        let step = below.base - above.base;
        let follows = step * 2 > size
            && step * 10 <= size * 17
            && above.left < below.right
            && below.left < above.right
            && (above.size - below.size).abs() * 10 <= size;
        if !follows || !self.typed && a.kind == Kind::Code && b.kind == Kind::Code {
            return Ok(());
        }
        let text = below.text(&b.text);
        let mut words = text.split_whitespace();
        let lead = words.next().unwrap_or("");
        let numbered = lead.contains('.') && lead.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        let label = words.next().is_some() && (lead.ends_with(['.', ')']) || numbered);
        let sign = lead.chars().all(|c| !c.is_alphanumeric()) && !lead.is_empty();
        let broken = if label || sign {
            let (margin, _) = view.margins(above, f)?;
            let room = margin - above.right - width_of_first_word(&below.parts[0].0);
            let bullet = "•●◦▪‣■□○◆➢".contains(lead);
            let marker = |b: &'_ Block| match &b.kind {
                Kind::Item { marker, .. } => marker.clone(),
                _ => String::new(),
            };
            let listed = if bullet || sign {
                marker(a) == lead
            } else {
                around
                    .0
                    .iter()
                    .rev()
                    .take(8)
                    .any(|(b, _)| successor(&marker(b), lead))
            };
            let goes_on = around.1.iter().take(8).any(|(b, _)| {
                let next = marker(b);
                next == lead || successor(lead, &next)
            });
            f.step(1024)?;
            let full = room <= size && !listed;
            let second = text.split_whitespace().nth(1).unwrap_or("");
            let on = second.starts_with(char::is_lowercase);
            if closed(&a.text) {
                full && (!goes_on || on && (below.left - above.left).abs() * 2 <= size)
            } else {
                full || !listed && !goes_on && on
            }
        } else {
            let code = (a.kind == Kind::Code) != (b.kind == Kind::Code);
            low(text) && !(code && closed(&a.text))
        };
        if broken || hyphenated(a.text.trim_end()) {
            self.doubt(a);
            self.doubt(b);
        }
        Ok(())
    }

    fn role(
        &mut self,
        doc: &RecoveredDoc,
        b: &Block,
        cells: &[Vec<Seen<'_>>],
        view: &View<'_>,
    ) -> bool {
        let page = &self.pages[b.page];
        let text = b.text.trim();
        let rules = || {
            b.sources
                .iter()
                .map(|s| &page.atoms[s.atom])
                .filter(|a| matches!(a.paint, Paint::Rule | Paint::Path))
        };
        let relation =
            |s: &str| s.contains(['=', '∑', '∫', '√', '≤', '≥', '≈', '±', '∞', '≠', '∂', '×']);
        let math = b.inlines.iter().all(|s| {
            s.kind != InlineKind::Math || b.text.get(s.range.clone()).is_some_and(relation)
        });
        math && match &b.kind {
            Kind::Heading(_) => {
                rules().next().is_none()
                    && (b.size * 100 >= view.body * 115 || b.font.contains("Bold"))
            }
            Kind::Caption => ["Fig", "FIG", "Tab", "TAB"]
                .iter()
                .any(|k| text.starts_with(k)),
            Kind::Item { marker, .. } => text.starts_with(marker.as_str()),
            Kind::Quote => {
                let quote = |c: char| "\"“”‘’'«»„".contains(c);
                text.starts_with(quote) && text.trim_end_matches(['.', ',']).ends_with(quote)
            }
            Kind::Code => fixed_width(&b.font),
            Kind::Equation { bar: None } => relation(text) && rules().next().is_none(),
            Kind::Equation { bar: Some(bar) } => {
                let mut bars = rules();
                let (Some(rule), None) = (bars.next(), bars.next()) else {
                    return false;
                };
                let r = rule.bounds;
                cells.iter().flatten().all(|line| {
                    line.parts.iter().all(|(t, range)| {
                        let middle = t.base - t.size * 3 / 10;
                        let inside =
                            t.left >= r.x - t.size / 2 && t.right <= r.right() + t.size / 2;
                        inside && (middle < r.y) == (range.end <= *bar)
                    })
                })
            }
            Kind::Footnote { marker, anchor } => {
                let Some(from) = doc.blocks.get(*anchor) else {
                    return false;
                };
                let cited = from.sources.iter().any(|s| {
                    page.atoms[s.atom]
                        .run()
                        .is_some_and(|r| r.text.trim() == marker && r.size < from.size)
                });
                from.page == b.page
                    && cited
                    && text.starts_with(marker.as_str())
                    && b.bounds.y > from.bounds.y
                    && rules().all(|a| a.bounds.w > a.bounds.h && a.bounds.y < b.bounds.bottom())
            }
            Kind::Sidenote | Kind::Paragraph => rules().next().is_none(),
            _ => true,
        }
    }

    /// Rows and columns must separate the cells, and no rule may cross a cell.
    fn table(
        &mut self,
        b: &Block,
        t: &Table,
        cells: &[Vec<Seen<'_>>],
        view: &View<'_>,
        f: &mut Fuel,
    ) -> Result<bool> {
        let filled = t
            .cells
            .iter()
            .filter(|c| !c.text.is_empty())
            .collect::<Vec<_>>();
        if filled.len() != cells.len() || !b.inlines.is_empty() {
            return Ok(false);
        }
        let empty = (i32::MAX, i32::MIN);
        let mut columns = vec![empty; t.columns];
        let mut rows = vec![empty; t.rows];
        let grow = |band: &mut (i32, i32), a: i32, z: i32| {
            *band = (band.0.min(a), band.1.max(z));
        };
        for (cell, lines) in filled.iter().zip(cells) {
            for line in lines {
                let (top, bottom) = (line.base - line.size * 7 / 10, line.base + line.size / 10);
                if view.ruled(line.base - line.size / 4, line.left, line.right, f)? {
                    return Ok(false);
                }
                if cell.col_span == 1 {
                    grow(&mut columns[cell.column], line.left, line.right);
                }
                if cell.row_span == 1 {
                    grow(&mut rows[cell.row], top, bottom);
                }
            }
        }
        let apart = |bands: &[(i32, i32)]| {
            let used = bands.iter().filter(|b| **b != empty).collect::<Vec<_>>();
            used.windows(2).all(|w| w[0].1 <= w[1].0)
        };
        let ours = b.sources.iter().map(|s| s.atom).collect::<BTreeSet<_>>();
        let r = b.bounds;
        let foreign = view
            .near(r.y, r.bottom(), f)?
            .iter()
            .any(|t| !ours.contains(&t.atom) && t.overlap(r.x, r.right()));
        if !apart(&columns) || !apart(&rows) || foreign {
            return Ok(false);
        }
        let boxed = b.sources.iter().any(|s| {
            let a = &self.pages[b.page].atoms[s.atom];
            matches!(a.paint, Paint::Rule) && a.bounds.h > a.bounds.w
        });
        let used = columns.iter().filter(|c| **c != empty).collect::<Vec<_>>();
        if !boxed {
            f.step(filled.len().saturating_mul(t.columns + t.rows))?;
            if !level_rows(&filled, cells) {
                return Ok(false);
            }
            let mut faces = BTreeSet::new();
            for (c, lines) in filled.iter().zip(cells).filter(|(c, _)| c.col_span == 1) {
                for (part, _) in lines.iter().flat_map(|l| &l.parts) {
                    if let Some(run) = self.pages[b.page].atoms[part.atom].run() {
                        faces.insert((c.column, c.row < t.header_rows, fixed_width(&run.font)));
                    }
                }
            }
            let has = |c: usize, mono: bool| {
                faces.contains(&(c, false, mono)) || faces.contains(&(c, true, mono))
            };
            let only = |mono: bool| (0..t.columns).any(|c| has(c, mono) && !has(c, !mono));
            let mixed =
                |c: usize| faces.contains(&(c, false, true)) && faces.contains(&(c, false, false));
            if only(true) && only(false) || (0..t.columns).any(mixed) {
                return Ok(false);
            }
            for (column, band) in columns.iter().enumerate() {
                let texts = || {
                    filled
                        .iter()
                        .zip(cells)
                        .filter(|(c, _)| c.column == column && c.col_span == 1)
                        .filter_map(|(c, lines)| Some((&c.text, lines.first()?, lines.last()?)))
                };
                f.step(filled.len())?;
                if texts()
                    .zip(texts().skip(1))
                    .any(|((a, _, end), (b, start, _))| {
                        let room = band.1 - end.right - width_of_first_word(&start.parts[0].0);
                        a.split_whitespace().nth(2).is_some()
                            && !closed(a)
                            && b.starts_with(char::is_lowercase)
                            && room <= end.size / 2
                    })
                {
                    return Ok(false);
                }
            }
            for pair in used.windows(2) {
                if prose_beside((pair[0].1, pair[1].0), b, &ours, view, f)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Compare the order of two blocks with the rules for reading a page: from
    /// top to bottom, and a left column before the column to its right. Only a
    /// block that spans both columns can put a left block after a right one.
    fn order(&mut self, blocks: &[&'a Block], view: &View<'_>, f: &mut Fuel) -> Result<()> {
        let n = blocks.len();
        f.step(n.saturating_mul(n).saturating_mul(4))?;
        let across = |a: Rect, b: Rect| a.x < b.right() && b.x < a.right();
        let above = |a: Rect, b: Rect| a.bottom() - view.body / 3 <= b.y;
        for (j, second) in blocks.iter().enumerate() {
            for first in &blocks[..j] {
                let (a, b) = (first.bounds, second.bounds);
                let level = !above(a, b) && !above(b, a);
                let wrong = if across(a, b) {
                    above(b, a) || level
                } else if b.right() <= a.x {
                    f.step(n)?;
                    !blocks.iter().any(|c| {
                        let c = c.bounds;
                        across(c, a) && across(c, b) && above(a, c) && above(c, b)
                    })
                } else {
                    f.step(n)?;
                    blocks.iter().any(|c| {
                        let c = c.bounds;
                        across(c, a) && across(c, b) && above(b, c) && above(c, a)
                    })
                };
                let single = |b: &Block| {
                    b.breaks.is_empty() && !matches!(b.kind, Kind::Image { .. } | Kind::Table(_))
                };
                let row = level && !across(a, b) && single(first) && single(second);
                if wrong || row {
                    self.doubt(first);
                    self.doubt(second);
                }
            }
        }
        Ok(())
    }

    /// Text that leaves the body must repeat or count on another page.
    fn margin_text(&mut self, doc: &RecoveredDoc, views: &[View<'_>], f: &mut Fuel) -> Result<()> {
        let mut places = BTreeMap::<&str, Vec<(usize, i32)>>::new();
        let mut numbers = BTreeMap::<(bool, i64), BTreeSet<usize>>::new();
        let value = |b: &Block| {
            let digits = b
                .text
                .split(|c: char| !c.is_ascii_digit())
                .find(|s| !s.is_empty());
            let number = digits.and_then(|s| s.parse::<i64>().ok());
            number.or_else(|| crate::chrome::roman(b.text.trim()))
        };
        let top = |b: &Block| b.bounds.y < doc.pages[b.page].1 / 2;
        for b in doc.blocks.iter().filter(|b| b.kind.chrome()) {
            charge(f, 1, 192, 64)?;
            places
                .entry(b.text.trim())
                .or_default()
                .push((b.page, b.bounds.y));
            if let Some(n) = value(b) {
                numbers
                    .entry((top(b), n - b.page as i64))
                    .or_default()
                    .insert(b.page);
            }
        }
        for b in doc.blocks.iter().filter(|b| b.kind.chrome()) {
            let same = places.get(b.text.trim()).map_or(&[][..], Vec::as_slice);
            f.step(same.len() + doc.blocks.len().min(64))?;
            let repeats = same
                .iter()
                .any(|&(p, y)| p != b.page && (y - b.bounds.y).abs() <= 8000);
            let counts = value(b)
                .and_then(|n| numbers.get(&(top(b), n - b.page as i64)))
                .is_some_and(|pages| pages.len() > 1);
            let view = &views[b.page];
            let base = b.bounds.y + b.size * 4 / 5;
            let own = b.sources.iter().map(|s| s.atom).collect::<BTreeSet<_>>();
            let alone = !view
                .near(base - b.size / 2, base + b.size / 2, f)?
                .iter()
                .any(|t| !own.contains(&t.atom));
            let price = b.text.contains(['$', '€', '£', '¥', '%']);
            if price || !(repeats && value(b).is_none() || repeats && alone || counts && alone) {
                self.doubt(b);
            }
        }
        Ok(())
    }

    /// Two different texts at one place leave no single reading.
    fn collisions(&mut self, page: usize, view: &View<'_>, f: &mut Fuel) -> Result<()> {
        for (i, a) in view.tokens.iter().enumerate() {
            let end =
                i + 1 + view.tokens[i + 1..].partition_point(|t| t.base - a.base <= a.size / 2);
            f.step(end - i)?;
            for b in &view.tokens[i + 1..end] {
                let shared = a.right.min(b.right) - a.left.max(b.left);
                let narrow = (a.right - a.left).min(b.right - b.left).max(1);
                let solid = |t: &Token<'_>| !t.text.trim().is_empty();
                if (b.base - a.base) * 2 < b.size.min(a.size)
                    && i64::from(shared) * 20 > i64::from(narrow) * 7
                    && solid(a)
                    && solid(b)
                {
                    self.doubt_token(page, a);
                    self.doubt_token(page, b);
                }
            }
        }
        Ok(())
    }
}

/// Whether the rows of a table without upright rules are the printed rows. The
/// cells of a row share a height. Two lines in a cell stand closer together than
/// two rows. Labels that come back below the first row start another table.
fn level_rows(cells: &[&Cell], lines: &[Vec<Seen<'_>>]) -> bool {
    let mut rows = BTreeMap::<usize, Vec<&Vec<Seen<'_>>>>::new();
    for (cell, lines) in cells.iter().zip(lines) {
        if cell.row_span == 1 && !lines.is_empty() {
            rows.entry(cell.row).or_default().push(lines);
        }
    }
    let first = |l: &Vec<Seen<'_>>| l[0].base;
    let last = |l: &Vec<Seen<'_>>| l[l.len() - 1].base;
    let shared = rows.values().all(|row| {
        row.iter().enumerate().all(|(i, a)| {
            let near = |x: i32, y: i32| (x - y).abs() * 3 <= a[0].size;
            let others = || row.iter().enumerate().filter(|(j, _)| *j != i);
            row.len() == 1
                || others().any(|(_, b)| near(first(a), first(b)) || near(last(a), last(b)))
        })
    });
    let ends = rows.values().map(|row| {
        let top = row.iter().map(|l| first(l)).min().unwrap_or(0);
        (top, row.iter().map(|l| last(l)).max().unwrap_or(top))
    });
    let ends = ends.collect::<Vec<_>>();
    let between = ends.windows(2).map(|w| w[1].0 - w[0].1).min();
    let inside = rows
        .values()
        .flat_map(|row| row.iter().flat_map(|l| l.windows(2)))
        .map(|w| w[1].base - w[0].base)
        .max();
    let labels = |row: usize| {
        let row = cells.iter().filter(move |c| c.row == row);
        row.map(|c| (c.column, c.text.trim())).collect::<Vec<_>>()
    };
    let top = labels(0);
    let repeated = top.len() > 1 && rows.keys().skip(1).any(|&r| labels(r) == top);
    shared && !repeated && inside.zip(between).is_none_or(|(a, b)| a * 10 < b * 9)
}
/// Whether each line of a block is level with a row of the table beside it. Such
/// a block can be a column of the table.
fn lost_column(table: Entry<'_>, other: Entry<'_>) -> bool {
    let (t, b) = (table.0.bounds, other.0.bounds);
    let lines = |e: Entry<'_>| {
        e.1.iter()
            .flatten()
            .map(|l| l.base)
            .collect::<BTreeSet<_>>()
    };
    let (rows, ours) = (lines(table), lines(other));
    let short = other.1.iter().flatten().all(|l| l.parts.len() == 1)
        && other.0.text.split_whitespace().count() <= ours.len() * 2;
    let level = |y: &i32| {
        let near = table.0.size / 4;
        rows.range(y - near..=y + near).next().is_some()
    };
    (b.x >= t.right() || b.right() <= t.x)
        && !ours.is_empty()
        && (short || ours.len() >= rows.len())
        && ours.iter().all(level)
}
/// Whether list marker `b` counts one more than `a`, in the same frame.
fn successor(a: &str, b: &str) -> bool {
    let split = |s: &str| {
        let core = s.trim_matches(|c: char| !c.is_alphanumeric());
        let frame = s.replacen(core, "", 1);
        (String::from(core.rsplit('.').next().unwrap_or(core)), frame)
    };
    let ((a, left), (b, right)) = (split(a), split(b));
    let number = |s: &str| s.parse::<i64>().ok();
    let letter = |s: &str| match s.as_bytes() {
        [c] => Some(i64::from(*c)),
        _ => None,
    };
    let one = |x: Option<i64>, y: Option<i64>| x.zip(y).is_some_and(|(x, y)| y - x == 1);
    left == right
        && (one(number(&a), number(&b))
            || one(letter(&a), letter(&b))
            || one(crate::chrome::roman(&a), crate::chrome::roman(&b)))
}
/// Whether two paragraphs follow each other at the usual line step, without an
/// indent. Such a page does not show where its paragraphs start.
fn touch(a: Entry<'_>, b: Entry<'_>, step: i32) -> bool {
    let prose = |e: &Entry<'_>| e.0.kind == Kind::Paragraph;
    let (Some(above), Some(below)) = (
        a.1.last().and_then(|lines| lines.last()),
        b.1.first().and_then(|lines| lines.first()),
    ) else {
        return false;
    };
    let left = b.1.iter().flatten().map(|l| l.left).min().unwrap_or(0);
    let down = below.base - above.base;
    prose(&a)
        && prose(&b)
        && above.size == below.size
        && above.left < below.right
        && below.left < above.right
        && down > 0
        && down <= step + below.size / 8
        && below.left - left <= below.size / 2
}
/// Whether the page shows by space or by an indent where paragraph `b` starts.
/// Space where the page changes its number of columns does not show it.
fn stands_apart(
    a: Entry<'_>,
    b: Entry<'_>,
    step: i32,
    view: &View<'_>,
    f: &mut Fuel,
) -> Result<bool> {
    let prose = |e: &Entry<'_>| e.0.kind == Kind::Paragraph;
    let (Some(above), Some(below)) = (
        a.1.last().and_then(|lines| lines.last()),
        b.1.first().and_then(|lines| lines.first()),
    ) else {
        return Ok(false);
    };
    let down = below.base - above.base;
    if !prose(&a)
        || !prose(&b)
        || above.size != below.size
        || above.left >= below.right
        || below.left >= above.right
        || down <= 0
    {
        return Ok(false);
    }
    let left = b.1.iter().flatten().map(|l| l.left).min().unwrap_or(0);
    if below.left - left > below.size / 2 {
        return Ok(true);
    }
    let mut beside = [None; 2];
    for (beside, entry) in beside.iter_mut().zip([a, b]) {
        for line in entry.1.iter().flatten() {
            let level = view.near(line.base - line.size / 2, line.base + line.size / 2, f)?;
            let next = level.iter().map(|t| t.left).filter(|&x| x >= line.right);
            *beside = next.chain(*beside).min();
        }
    }
    let alike = match beside {
        [Some(x), Some(y)] => (x - y).abs() <= below.size * 3,
        [x, y] => x == y,
    };
    if !alike {
        return Ok(false);
    }
    Ok(down > step + below.size / 8)
}
/// A full line that ends a sentence can also end a paragraph. The block is one
/// paragraph only when the page sets its paragraphs apart, this one stands apart
/// from the text above and below, and no two paragraphs of the page touch.
fn apart(
    b: &Block,
    cells: &[Vec<Seen<'_>>],
    view: &View<'_>,
    shown: bool,
    f: &mut Fuel,
) -> Result<bool> {
    let [lines] = cells else { return Ok(true) };
    let stops = |w: &[Seen<'_>]| {
        closed(w[0].text(&b.text)) && !w[1].text(&b.text).starts_with(char::is_lowercase)
    };
    if !lines.windows(2).any(stops) {
        return Ok(true);
    }
    if !shown {
        return Ok(false);
    }
    let (first, last) = (&lines[0], &lines[lines.len() - 1]);
    let step = lines
        .windows(2)
        .map(|w| w[1].base - w[0].base)
        .max()
        .unwrap_or(0);
    let (from, to) = (
        lines.iter().map(|l| l.left).min().unwrap_or(0),
        lines.iter().map(|l| l.right).max().unwrap_or(0),
    );
    let reach = step + first.size / 5;
    let indented = first.left - from > first.size / 2;
    let same = |t: &&Token<'_>| t.overlap(from, to) && (t.size - first.size).abs() * 10 <= t.size;
    let above = view
        .near(first.base - reach, first.base - first.size / 2, f)?
        .iter()
        .any(|t| same(&t));
    let below = view
        .near(last.base + last.size / 2, last.base + reach, f)?
        .iter()
        .filter(same)
        .map(|t| t.left)
        .min();
    Ok((!above || indented) && below.is_none_or(|x| x - from > last.size / 2))
}
/// Whether the page leaves the strip between two table columns empty above or
/// below the table too, with prose on both sides. The strip then divides the
/// page and not a table.
fn prose_beside(
    strip: (i32, i32),
    b: &Block,
    ours: &BTreeSet<usize>,
    view: &View<'_>,
    f: &mut Fuel,
) -> Result<bool> {
    let reach = view.body * 12;
    for (from, to) in [
        (b.bounds.y - reach, b.bounds.y),
        (b.bounds.bottom(), b.bounds.bottom() + reach),
    ] {
        let near = view.near(from, to, f)?;
        let near = || near.iter().filter(|t| !ours.contains(&t.atom));
        let mut places = near()
            .map(|t| t.right)
            .filter(|x| (strip.0..strip.1).contains(x))
            .collect::<BTreeSet<_>>();
        places.insert(strip.0 + (strip.1 - strip.0) / 2);
        for x in places {
            charge(f, near().count(), 48, 8)?;
            let mut rows = BTreeMap::<i32, (usize, usize, bool)>::new();
            for t in near() {
                let row = rows.entry(t.base).or_default();
                let words = t.text.split_whitespace().count();
                if t.overlap(x, x + 1) || t.left > x && t.left - x < view.body {
                    row.2 = true;
                } else if t.left > x {
                    row.1 += words;
                } else {
                    row.0 += words;
                }
            }
            let free = || rows.values().filter(|row| !row.2);
            if free().any(|row| row.0 > 3) && free().any(|row| row.1 > 3) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Prove what became of a hyphen at a line end. `words` holds the words that
/// the document prints in one piece.
fn seam(b: &Block, end: usize, start: usize, last: &str, words: &BTreeSet<String>) -> bool {
    let (Some(before), Some(after)) = (b.text.get(..end), b.text.get(start..)) else {
        return false;
    };
    let edge = |c: char| !c.is_alphanumeric();
    let next = after.split_whitespace().next().unwrap_or("");
    let right = next.trim_end_matches(edge).to_lowercase();
    let kept = before.ends_with(['-', '\u{2010}', '\u{ad}']);
    let stem = before.trim_end_matches(['-', '\u{2010}', '\u{ad}']);
    let printed = stem
        .split_whitespace()
        .next_back()
        .filter(|_| !stem.ends_with(char::is_whitespace))
        .unwrap_or("")
        .trim_start_matches(edge);
    let word = printed.to_lowercase();
    let known = |w: &str| {
        words.contains(w)
            || ["s", "es", "ed", "d", "ing", "ly"].iter().any(|e| {
                words.contains(&alloc::format!("{w}{e}"))
                    || w.strip_suffix(e)
                        .is_some_and(|s| s.len() > 3 && words.contains(s))
            })
    };
    let tail = word.rsplit('-').next().unwrap_or("");
    let whole = known(&alloc::format!("{tail}{right}"));
    let compound = known(&alloc::format!("{word}-{right}"));
    if !kept {
        let low = next.starts_with(char::is_lowercase);
        return last.ends_with('\u{ad}') || start == end && low && whole && !compound;
    }
    if word.is_empty() {
        return start > end;
    }
    let raised = b.inlines.iter().any(|s| s.range.end == end);
    if raised {
        return start > end;
    }
    let pair = matches!(
        next,
        "and" | "or" | "nor" | "to" | "und" | "oder" | "bis" | "et" | "ou" | "y"
    );
    if start > end {
        let partner = after
            .split_whitespace()
            .skip(1)
            .take(3)
            .any(|w| w.trim_matches(edge).contains('-'));
        return pair && partner && !whole && !compound;
    }
    let number = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let digits = number(word.chars().next_back()) && !pair;
    let numbered = number(next.chars().next()) && printed.starts_with(char::is_uppercase);
    let names = printed.starts_with(char::is_uppercase)
        && next.starts_with(char::is_uppercase)
        && printed.contains(char::is_lowercase);
    digits || numbered || names || compound && !whole
}

pub(crate) fn check(doc: &RecoveredDoc, pages: &[Page], f: &mut Fuel) -> Result<Vec<Vec<bool>>> {
    let runs = || pages.iter().flat_map(|p| &p.atoms).filter_map(Atom::run);
    let typed = runs().filter(|r| fixed_width(&r.font)).count() * 2 > runs().count();
    let mut check = Check {
        pages,
        sound: Vec::new(),
        typed,
    };
    for page in pages {
        charge(f, page.atoms.len(), 1, 1)?;
        check.sound.push(vec![true; page.atoms.len()]);
    }
    let mut twins = vec![BTreeSet::new(); pages.len()];
    for b in &doc.blocks {
        if b.page >= pages.len()
            || b.sources
                .iter()
                .any(|s| s.atom >= pages[b.page].atoms.len())
        {
            return Err(Error::Coverage);
        }
        charge(f, b.sources.len() + 1, 64, 32)?;
        for s in &b.sources {
            if let Trace::Overprint { of } = s.trace {
                let run = |i: usize| pages[b.page].atoms.get(i).and_then(Atom::run);
                let same = run(s.atom).zip(run(of)).is_some_and(|(a, c)| {
                    let x = |i: usize| pages[b.page].atoms[i].bounds.x;
                    a.text == c.text
                        && (x(s.atom) - x(of)).abs() * 6 <= a.size
                        && (a.baseline - c.baseline).abs() * 6 <= a.size
                });
                check.sound[b.page][s.atom] = same;
                twins[b.page].insert(s.atom);
            }
        }
    }
    let mut views = Vec::new();
    for (page, twins) in pages.iter().zip(&twins) {
        charge(f, page.atoms.len() + 1, 128, 64)?;
        views.push(View::new(page, twins));
    }
    let mut readings = Vec::new();
    let mut words = BTreeSet::new();
    for b in &doc.blocks {
        charge(f, b.text.len() + b.sources.len() + 1, 96, 48)?;
        let cells = check.read(b);
        let feeds = cells
            .iter()
            .flat_map(|lines| lines.iter().skip(1))
            .map(|l| l.parts[0].1.start)
            .collect::<BTreeSet<_>>();
        let base = b.text.as_ptr() as usize;
        for word in b.text.split_whitespace() {
            let start = word.as_ptr() as usize - base;
            if feeds
                .range(start + 1..start + word.len() + 1)
                .next()
                .is_none()
            {
                let word = word.trim_matches(|c: char| !c.is_alphanumeric());
                words.insert(word.to_lowercase());
            }
        }
        readings.push(cells);
    }
    let mut shown = vec![false; pages.len()];
    for (p, shown) in shown.iter_mut().enumerate() {
        let entries = || doc.blocks.iter().zip(&readings).filter(|e| e.0.page == p);
        f.step(doc.blocks.len() * 2)?;
        let step = entries()
            .filter(|e| e.0.kind == Kind::Paragraph)
            .flat_map(|e| e.1.iter().flat_map(|lines| lines.windows(2)))
            .map(|w| w[1].base - w[0].base)
            .filter(|&d| d > 0)
            .min();
        let mut touching = false;
        for (a, b) in entries().zip(entries().skip(1)) {
            let step = step.unwrap_or(b.0.size * 3 / 2);
            *shown |= stands_apart(a, b, step, &views[p], f)?;
            if touch(a, b, step) {
                touching = true;
                check.full_end(a, b, &views[p], f)?;
            }
        }
        *shown &= !touching;
    }
    for (b, cells) in doc.blocks.iter().zip(&readings) {
        let view = &views[b.page];
        for lines in cells {
            for line in lines {
                f.step(line.parts.len())?;
                check.line(b, line, view, f)?;
            }
            for pair in lines.windows(2) {
                check.feed(b, &pair[0], &pair[1], &words, view, f)?;
            }
        }
        let table = match &b.kind {
            Kind::Table(t) => check.table(b, t, cells, view, f)?,
            Kind::Code => true,
            _ => apart(b, cells, view, shown[b.page], f)?,
        };
        if !(table && check.role(doc, b, cells, view)) {
            check.doubt(b);
        }
    }
    for (p, view) in views.iter().enumerate() {
        check.collisions(p, view, f)?;
        let body = doc
            .blocks
            .iter()
            .zip(&readings)
            .filter(|(b, _)| b.page == p && !b.kind.chrome())
            .collect::<Vec<_>>();
        for &table in body.iter().filter(|e| matches!(e.0.kind, Kind::Table(_))) {
            for &other in &body {
                f.step(table.0.sources.len() + other.0.sources.len() + 1)?;
                if lost_column(table, other) {
                    check.doubt(table.0);
                    check.doubt(other.0);
                }
            }
        }
        for (i, pair) in body.windows(2).enumerate() {
            let [(a, above), (b, below)] = pair else {
                continue;
            };
            let last = above.last().and_then(|lines| lines.last());
            let first = below.first().and_then(|lines| lines.first());
            let joined = |b: &Block| matches!(b.kind, Kind::Table(_) | Kind::Equation { .. });
            if let (Kind::Table(s), Kind::Table(t)) = (&a.kind, &b.kind) {
                let gap = b.bounds.y - a.bounds.bottom();
                if s.columns == t.columns && (0..view.body * 2).contains(&gap) {
                    check.doubt(a);
                    check.doubt(b);
                }
            }
            if let (Some(last), Some(first)) = (last, first)
                && !joined(a)
                && !joined(b)
            {
                check.boundary(
                    (a, last),
                    (b, first),
                    (&body[..=i], &body[i + 2..]),
                    view,
                    f,
                )?;
            }
        }
        let flow = body
            .iter()
            .map(|(b, _)| *b)
            .filter(|b| !matches!(b.kind, Kind::Footnote { .. }))
            .collect::<Vec<_>>();
        check.order(&flow, view, f)?;
    }
    check.margin_text(doc, &views, f)?;
    Ok(check.sound)
}

impl RecoveredDoc {
    /// Read the paint again with a second method and count the atoms whose
    /// text, place and role it confirms.
    pub fn meaning(&self, input: &(impl PagePaintPort + ?Sized), f: &mut Fuel) -> Result<Meaning> {
        let pages = input.pages();
        self.exact_text_coverage(input, f)?;
        let sound = check(self, pages, f)?;
        let mut result = Meaning::default();
        for b in &self.blocks {
            for s in &b.sources {
                result.total += 1;
                result.confirmed += usize::from(sound[b.page][s.atom]);
            }
        }
        Ok(result)
    }
}
