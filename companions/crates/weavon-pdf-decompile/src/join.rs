//! Join lines into blocks by geometry, before any block gets a role.

use super::*;
use crate::lines::{Lexicon, code};
use crate::roles::{self, Marker, finished, formula, note_label};
use crate::unicode::unspaced;
use alloc::{collections::BTreeSet, vec};

/// How two lines of one paragraph meet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Seam {
    drop: bool,
    space: bool,
    certain: bool,
}
impl Seam {
    pub const SPACE: Self = Self {
        drop: false,
        space: true,
        certain: true,
    };
    const TIGHT: Self = Self {
        drop: false,
        space: false,
        certain: true,
    };
    const DROP: Self = Self {
        drop: true,
        space: false,
        certain: true,
    };
    fn doubtful(self) -> Self {
        Self {
            certain: false,
            ..self
        }
    }
    /// Decide what happens at the end of line `a`. A hyphen is dropped only
    /// when the document proves that it only marks the line end.
    pub fn between(a: &Block, b: &Block, lexicon: &Lexicon) -> Self {
        let mut before = a.text.chars().rev();
        let (Some(last), Some(first)) = (before.next(), b.text.chars().next()) else {
            return Self::TIGHT;
        };
        if last == '\u{ad}' {
            return Self::DROP;
        }
        if last.is_whitespace() || first.is_whitespace() {
            return Self::TIGHT;
        }
        let prior = before.next().unwrap_or(' ');
        match last {
            '-' | '\u{2010}' => {}
            '–' | '—' | '/' if !prior.is_whitespace() => return Self::TIGHT,
            _ if unspaced(last) || unspaced(first) => return Self::TIGHT,
            _ if first == '-' && last.is_alphanumeric() => return Self::SPACE.doubtful(),
            _ => return Self::SPACE,
        }
        let raised = a.inlines.iter().any(|s| s.range.end == a.text.len());
        if prior.is_whitespace() || raised {
            return Self::SPACE;
        }
        let edge = |c: char| !c.is_alphanumeric();
        let left = a.text[..a.text.len() - last.len_utf8()]
            .split_whitespace()
            .next_back()
            .unwrap_or("")
            .trim_start_matches(edge);
        let mut following = b.text.split_whitespace();
        let right = following.next().unwrap_or("").trim_end_matches(edge);
        const LINKS: [&str; 10] = [
            "and", "or", "nor", "to", "und", "oder", "bis", "et", "ou", "y",
        ];
        let partner = LINKS.contains(&right)
            && following
                .take(3)
                .any(|w| w.trim_matches(edge).contains('-'));
        let tail = left.rsplit(['-', '\u{2010}']).next().unwrap_or(left);
        let whole = lexicon.knows(&alloc::format!("{tail}{right}"));
        let compound = lexicon.knows(&alloc::format!("{left}-{right}"));
        let name = |s: &str| s.starts_with(char::is_uppercase);
        let capitals = |s: &str| s.chars().count() > 1 && !s.contains(char::is_lowercase);
        let cut = prior.is_alphabetic() && capitals(left) && capitals(right) && !compound;
        if !prior.is_alphabetic() || !right.starts_with(char::is_lowercase) {
            let digit = prior.is_ascii_digit();
            let sure = prior.is_alphanumeric() && first.is_alphanumeric();
            return match (partner, sure && !LINKS.contains(&right)) {
                (true, _) => Self::SPACE,
                (_, true) if !cut && (digit || name(left)) => Self::TIGHT,
                _ => Self::TIGHT.doubtful(),
            };
        }
        match (whole, compound) {
            (true, false) => Self::DROP,
            (false, true) => Self::TIGHT,
            (true, true) => Self::TIGHT.doubtful(),
            (false, false) if partner => Self::SPACE,
            (false, false) if LINKS.contains(&right) => Self::SPACE.doubtful(),
            (false, false) => Self::TIGHT.doubtful(),
        }
    }
}
impl Block {
    fn take_hyphen(&mut self) -> Result<()> {
        let end = self.text.len();
        let ch = self.text.pop().ok_or(Error::Coverage)?;
        self.advances.pop();
        let source = self
            .sources
            .iter_mut()
            .rfind(|s| s.trace == Trace::Kept && s.range.end == end && !s.range.is_empty())
            .ok_or(Error::Coverage)?;
        source.trace = Trace::Hyphen(ch);
        source.range.end = self.text.len();
        for s in &mut self.inlines {
            s.range.end = s.range.end.min(self.text.len());
        }
        self.inlines.retain(|s| !s.range.is_empty());
        Ok(())
    }
    /// Add the next line of the same paragraph or table cell.
    pub(crate) fn join(&mut self, b: Block, seam: Seam) -> Result<()> {
        if seam.drop {
            self.take_hyphen()?;
        }
        self.ambiguous_text |= !seam.certain;
        self.append(b, seam.space.then_some(' '));
        Ok(())
    }
}

struct Open {
    block: Block,
    last: Rect,
    lines: usize,
    /// Space between the last two lines.
    leading: i32,
    listed: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Link {
    Next,
    New,
    /// A new block, although the lines could also be one sentence.
    Unsure,
    /// The next line of the block, although a new block could start here.
    Likely,
}
struct Context<'a> {
    em: i32,
    /// Labels of the raised numbers on the page.
    notes: &'a BTreeSet<String>,
    /// The column shows its paragraphs by indents or by extra space, and no
    /// paragraph of the page disproves it.
    parted: bool,
    typewriter: bool,
}
fn starts_low(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphanumeric())
        .is_some_and(|c| c.is_lowercase() || unspaced(c))
}

impl Context<'_> {
    /// `right` is the edge of the text block that holds `b`.
    fn link(&self, open: &Open, b: &Block, listed: bool, right: i32) -> Link {
        let (a, em) = (&open.block, self.em);
        let mono = (code(a, self.typewriter), code(b, self.typewriter));
        if a.kind != Kind::Paragraph
            || b.kind != Kind::Paragraph
            || a.page != b.page
            || a.column != b.column
            || (a.size - b.size).abs() > em / 20
            || mono.0
            || mono.1
            || formula(&a.text) && formula(&b.text)
        {
            return Link::New;
        }
        let Some(first) = b.text.split_whitespace().next() else {
            return Link::New;
        };
        let hyphen = a.text.ends_with(['-', '\u{ad}', '\u{2010}']);
        let ended = finished(&a.text) && !hyphen;
        let low = starts_low(&b.text);
        let next = b
            .advances
            .iter()
            .take(first.chars().count())
            .map(|&x| i64::from(x))
            .sum::<i64>();
        let reach = i64::from(open.last.right()) + next + i64::from(em) / 2;
        let full = reach > i64::from(right);
        let nearly = reach + i64::from(em) > i64::from(right);
        let flows = !ended && low;
        let delta = b.bounds.y - open.last.bottom();
        let spaced = if flows && full {
            em * 13 / 10
        } else {
            em * 4 / 5
        };
        if delta > spaced
            || delta < -em / 3
            || open.lines > 1 && (delta - open.leading).abs() > em / 4 && !flows
            || a.font != b.font && !flows
        {
            return Link::New;
        }
        let dx = b.bounds.x - open.last.x;
        let centred = (dx + (b.bounds.w - open.last.w) / 2).abs() <= em / 2;
        let marker = Marker::read(&a.text);
        let hangs = open.lines == 1 && marker.is_some() && (0..=em * 5).contains(&dx);
        let opens = open.lines == 1 && (-em * 5..=0).contains(&dx);
        if !(dx.abs() <= em / 2 || hangs || opens || centred && flows) {
            return Link::New;
        }
        let raised = b
            .inlines
            .first()
            .is_some_and(|s| s.range.start == 0 && s.kind == InlineKind::Superscript);
        let note = b.size < em && note_label(&b.text).is_some_and(|m| self.notes.contains(m));
        if raised || note {
            return Link::New;
        }
        if let Some(m) = Marker::read(&b.text) {
            let second = b.text.split_whitespace().nth(1).unwrap_or("");
            let on = second.starts_with(char::is_lowercase);
            let counted = marker.is_some_and(|before| before.precedes(&m));
            if ended && nearly && on && !counted && dx.abs() <= em / 2 {
                return Link::Unsure;
            }
            if ended || !full && (listed || !on) {
                return Link::New;
            }
            if !full {
                return Link::Unsure;
            }
            if m.bullet() {
                return if marker.is_some_and(|m| m.bullet())
                    || listed && !on
                    || second.starts_with(char::is_uppercase)
                {
                    Link::New
                } else {
                    Link::Unsure
                };
            }
            if listed {
                return if on && !m.dash() {
                    Link::Unsure
                } else {
                    Link::New
                };
            }
            return if m.dash() { Link::Likely } else { Link::Next };
        }
        if hyphen {
            return Link::Next;
        }
        if !full {
            let mut letters = b.text.chars().filter(|c| c.is_alphanumeric());
            let small = letters.next().is_some_and(char::is_lowercase);
            return if flows || small || nearly {
                Link::Unsure
            } else {
                Link::New
            };
        }
        if low {
            return Link::Next;
        }
        let short = open.lines == 1 && a.text.split_whitespace().count() < 6;
        if ended {
            return match (open.lines > 1, self.parted) {
                (true, true) => Link::Next,
                (true, false) => Link::Likely,
                (false, _) => Link::Unsure,
            };
        }
        if short && first.starts_with(char::is_uppercase) {
            return Link::Unsure;
        }
        Link::Next
    }
}

/// Find the right edge of the text block around each line. The lines of its
/// size above and below show the edge, and text to their right limits it.
fn edges(lines: &[Block], em: i32, f: &mut Fuel) -> Result<(Vec<i32>, Vec<i32>)> {
    const REACH: usize = 48;
    charge(f, lines.len(), 32, REACH * 8)?;
    let mut down = (0..lines.len()).collect::<Vec<_>>();
    down.sort_unstable_by_key(|&i| lines[i].bounds.y);
    let mut walls = vec![i32::MAX; lines.len()];
    for (at, &i) in down.iter().enumerate() {
        let r = lines[i].bounds;
        for &j in &down[at.saturating_sub(REACH)..down.len().min(at + REACH)] {
            let q = lines[j].bounds;
            if q.x >= r.right() && q.y < r.bottom() && r.y < q.bottom() {
                walls[i] = walls[i].min(q.x)
            }
        }
    }
    let near = |i: usize| {
        (i.saturating_sub(REACH)..lines.len().min(i + REACH)).filter(move |&j| {
            lines[j].column == lines[i].column
                && (lines[j].size - lines[i].size).abs() <= em / 20
                && (lines[j].bounds.x - lines[i].bounds.x).abs() <= em * 3
        })
    };
    let edges = (0..lines.len())
        .map(|i| {
            let wall = near(i).map(|j| walls[j]).min().unwrap_or(i32::MAX);
            let edge = near(i)
                .map(|j| lines[j].bounds.right())
                .filter(|&x| x <= wall)
                .max();
            let own = lines[i].bounds.x.saturating_add(lines[i].measure);
            edge.unwrap_or(own).max(own)
        })
        .collect();
    Ok((edges, walls))
}

/// How a run of lines starts its paragraphs.
#[derive(Clone, Copy, Default)]
struct Parting {
    /// Some paragraph starts after extra space or with an indent.
    apart: bool,
    /// Some paragraph starts without them.
    touching: bool,
}
/// `walls` holds the left edge of the text to the right of each line. Extra space
/// shows a paragraph only between two texts with the same column beside them, or
/// with none. It also stands where a page changes its number of columns.
fn parting(lines: &[Block], walls: &[i32], em: i32) -> Parting {
    let left = lines.iter().map(|b| b.bounds.x).min().unwrap_or(0);
    let gap = |a: &Block, b: &Block| b.bounds.y - a.bounds.bottom();
    let usual = lines
        .windows(2)
        .map(|w| gap(&w[0], &w[1]))
        .filter(|&g| g > -em / 3)
        .min()
        .unwrap_or(0);
    let spaced = |a: &Block, b: &Block| gap(a, b) > usual + em / 4;
    let mut beside = Vec::with_capacity(lines.len());
    for run in lines.chunk_by(|a, b| gap(a, b) > -em / 3 && !spaced(a, b)) {
        let from = beside.len();
        let wall = walls[from..from + run.len()].iter().min().copied();
        beside.extend(run.iter().map(|_| wall.unwrap_or(i32::MAX)));
    }
    let mut found = Parting::default();
    for (w, beside) in lines.windows(2).zip(beside.windows(2)) {
        let (a, b) = (&w[0], &w[1]);
        let plain = |b: &Block| b.kind == Kind::Paragraph && Marker::read(&b.text).is_none();
        if a.size != b.size
            || a.font != b.font
            || gap(a, b) <= -em / 3
            || !plain(a)
            || !plain(b)
            || !finished(&a.text)
        {
            continue;
        }
        let room = a.bounds.x + a.measure - a.bounds.right();
        let word = b.text.split_whitespace().next().unwrap_or("");
        let short = room > em / 2 + word.chars().count() as i32 * em * 3 / 5;
        let indented = (em / 2..=em * 4).contains(&(b.bounds.x - left));
        let alike = beside[0].abs_diff(beside[1]) <= em as u32 * 3;
        found.apart |= indented || spaced(a, b) && alike;
        found.touching |= short && !indented && !spaced(a, b);
    }
    found
}

pub(crate) fn paragraphs(
    lines: Vec<Block>,
    page: &Page,
    em: i32,
    lexicon: &Lexicon,
    typewriter: bool,
    f: &mut Fuel,
) -> Result<Vec<Block>> {
    const REACH: usize = 60;
    charge(f, lines.len(), 256, 64)?;
    let mut notes = BTreeSet::new();
    for b in &lines {
        f.step(b.inlines.len() + 1)?;
        for s in &b.inlines {
            if s.kind == InlineKind::Superscript
                && s.range.start > 0
                && let Some(label) = b.text.get(s.range.clone())
            {
                f.reserve(label.len() + 64)?;
                notes.insert(label.into());
            }
        }
    }
    let markers = lines
        .iter()
        .map(|b| Marker::read(&b.text))
        .collect::<Vec<_>>();
    let mut listed = Vec::with_capacity(lines.len());
    for (i, m) in markers.iter().enumerate() {
        let Some(m) = m else {
            listed.push(false);
            continue;
        };
        f.step(REACH * 8)?;
        let beside = |j: &usize| {
            (lines[*j].bounds.x - lines[i].bounds.x).abs() <= em / 2
                && lines[*j].column == lines[i].column
        };
        let after = (i + 1..lines.len().min(i + REACH))
            .filter(beside)
            .any(|j| markers[j].is_some_and(|n| m.precedes(&n)));
        let before = (i.saturating_sub(REACH)..i)
            .filter(beside)
            .any(|j| markers[j].is_some_and(|n| n.precedes(m)));
        listed.push(after || before);
    }
    let (edges, walls) = edges(&lines, em, f)?;
    let mut context = Context {
        em,
        notes: &notes,
        parted: false,
        typewriter,
    };
    let mut separated = Vec::with_capacity(lines.len());
    let mut touching = false;
    for group in lines.chunk_by(|a, b| a.column == b.column) {
        let from = separated.len();
        let found = parting(group, &walls[from..from + group.len()], em);
        touching |= found.touching;
        separated.extend(group.iter().map(|_| found.apart));
    }
    let mut out = Vec::new();
    let mut open: Option<Open> = None;
    let mut close = |open: Option<Open>| {
        if let Some(mut done) = open {
            let code = code(&done.block, typewriter);
            roles::classify(&mut done.block, done.listed, code, em, page.width);
            out.push(done.block)
        }
    };
    let marks = listed.into_iter().zip(separated).zip(edges);
    for (b, ((listed, parted), right)) in lines.into_iter().zip(marks) {
        context.parted = parted && !touching;
        let last = b.bounds;
        if let Some(a) = &mut open {
            f.step(a.block.text.len() + b.text.len() + 1)?;
            let link = context.link(a, &b, listed, right);
            if matches!(link, Link::Next | Link::Likely) {
                let seam = Seam::between(&a.block, &b, lexicon);
                a.leading = b.bounds.y - a.last.bottom();
                a.last = last;
                a.lines += 1;
                a.block.ambiguous_role |= link == Link::Likely;
                let kept = a.block.advances.len() - usize::from(seam.drop);
                a.block.breaks.push(kept + usize::from(seam.space));
                a.block.measure = a.block.measure.max(b.measure);
                a.block.join(b, seam)?;
                continue;
            }
            a.block.ambiguous_role |= link == Link::Unsure;
        }
        close(open.take());
        open = Some(Open {
            block: b,
            last,
            lines: 1,
            leading: 0,
            listed,
        });
    }
    close(open);
    Ok(out)
}
