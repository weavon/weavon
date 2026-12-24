//! The merge of the text of one leaf.

use std::ops::Range;

use weavon_ast::Inline;
use weavon_ast::align::{Budget, NoteBodies, SpacelessTokens, contains_spaceless_script, key};
use weavon_ast::slicing::SliceExt as _;
use weavon_scene::tokens::inline_tokens;

use super::{ConflictKind, Merger, PAIR_PERCENT, Three, inline_marker, merge_attr, pick};
use crate::compare::text_of;
use crate::pairing::{Stretch, pair_sequences, stretches};
use crate::similar::{Bag, Rarity};

/// The weight of the equal text that must be between two changes of
/// different sides. A word has the weight 2, and a character of a script
/// with no spaces has the weight 1.
const KEPT_WEIGHT: usize = 4;

pub(super) fn text(inlines: &[Inline]) -> String {
    inline_tokens(inlines).text().to_owned()
}

/// The inlines, with one item for each character of a script with no
/// spaces.
struct Atoms {
    items: Vec<Inline>,
    keys: Vec<u64>,
    /// The words of each inline that has content.
    bags: Vec<Option<Bag>>,
}

impl Atoms {
    fn new(inlines: &[Inline], budget: &mut Budget<'_>) -> Self {
        let mut items = Vec::with_capacity(inlines.len());
        for inline in inlines {
            match inline {
                Inline::Str(text) if contains_spaceless_script(text) => {
                    let units = SpacelessTokens::new(text);
                    items.extend(units.map(|unit| Inline::Str(unit.into())));
                }
                _ => items.push(inline.clone()),
            }
        }
        let bag = |inline: &Inline| content(inline).map(|text| Bag::of_text(&text, budget));
        Self {
            keys: items
                .iter()
                .map(|item| key(item, NoteBodies::Hash))
                .collect(),
            bags: items.iter().map(bag).collect(),
            items,
        }
    }

    fn at(&self, range: Range<usize>) -> Vec<Inline> {
        self.items.at(range).to_vec()
    }
}

/// The inlines in an inline.
fn children(inline: &Inline) -> Option<&[Inline]> {
    Some(match inline {
        Inline::Emph(x)
        | Inline::Underline(x)
        | Inline::Strong(x)
        | Inline::Strikeout(x)
        | Inline::Superscript(x)
        | Inline::Subscript(x)
        | Inline::SmallCaps(x)
        | Inline::Quoted(_, x) => x,
        Inline::Cite(b) => &b.1,
        Inline::Link(b) | Inline::Image(b) => &b.1,
        Inline::Span(b) => &b.1,
        _ => return None,
    })
}

/// The text of an inline that can merge with an edited copy of itself.
fn content(inline: &Inline) -> Option<String> {
    match inline {
        Inline::Note(blocks) => Some(text_of(blocks)),
        _ => children(inline).map(text),
    }
}

fn weight(inline: &Inline) -> usize {
    match inline {
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => 0,
        Inline::Str(text) if contains_spaceless_script(text) => 1,
        _ => 2,
    }
}

/// A changed range of the base and its range in one side.
#[derive(Debug, Clone)]
struct Hunk {
    base: Range<usize>,
    side: Range<usize>,
}

fn hunks(base: &Atoms, side: &Atoms, budget: &mut Budget<'_>) -> Vec<Hunk> {
    let rarity = Rarity::default();
    let mut score = |i: usize, j: usize, budget: &mut Budget<'_>| {
        let kind = |atoms: &Atoms, at| std::mem::discriminant(atoms.items.at(at));
        match (base.bags.at(i), side.bags.at(j)) {
            (Some(a), Some(b)) if kind(base, i) == kind(side, j) => {
                let percent = rarity.percent(a, b, budget);
                if percent < PAIR_PERCENT { 0 } else { percent }
            }
            _ => 0,
        }
    };
    let pairs = pair_sequences(&base.keys, &side.keys, &mut score, budget);
    let mut out = Vec::new();
    for stretch in stretches(&pairs, base.items.len(), side.items.len()) {
        let (base_range, side_range) = match stretch {
            Stretch::Pair(i, j) if base.items.at(i as usize) == side.items.at(j as usize) => {
                continue;
            }
            Stretch::Pair(i, j) => (i..i + 1, j..j + 1),
            Stretch::Gap(a, b) => (a, b),
        };
        out.push(Hunk {
            base: base_range.start as usize..base_range.end as usize,
            side: side_range.start as usize..side_range.end as usize,
        });
    }
    out
}

/// The part of the base text, in percent, that a side must keep. Below it,
/// the side wrote a new text, and the few equal words mean nothing.
const KEPT_PERCENT: usize = 25;

fn is_rewritten(base: &Atoms, hunks: &[Hunk]) -> bool {
    let weigh = |range: Range<usize>| base.items.at(range).iter().map(weight).sum::<usize>();
    let all = weigh(0..base.items.len());
    let changed: usize = hunks.iter().map(|hunk| weigh(hunk.base.clone())).sum();
    (all - changed) * 100 < all * KEPT_PERCENT
}

/// Changes with too little equal text between them.
struct Cluster {
    base: Range<usize>,
    ours: Vec<Hunk>,
    theirs: Vec<Hunk>,
}

fn clusters(base: &Atoms, ours: Vec<Hunk>, theirs: Vec<Hunk>) -> Vec<Cluster> {
    let mut out: Vec<Cluster> = Vec::new();
    let (mut ours, mut theirs) = (ours.into_iter().peekable(), theirs.into_iter().peekable());
    loop {
        let start = |hunk: Option<&Hunk>| hunk.map_or(usize::MAX, |hunk| hunk.base.start);
        let is_ours = start(ours.peek()) <= start(theirs.peek());
        let Some(hunk) = (if is_ours { ours.next() } else { theirs.next() }) else {
            return out;
        };
        let close = |cluster: &Cluster| {
            let between = cluster.base.end..hunk.base.start.max(cluster.base.end);
            base.items.at(between).iter().map(weight).sum::<usize>() < KEPT_WEIGHT
        };
        let new = Cluster {
            base: hunk.base.clone(),
            ours: Vec::new(),
            theirs: Vec::new(),
        };
        let mut cluster = match out.pop_if(|cluster| close(cluster)) {
            Some(cluster) => cluster,
            None => new,
        };
        cluster.base.end = cluster.base.end.max(hunk.base.end);
        if is_ours {
            cluster.ours.push(hunk);
        } else {
            cluster.theirs.push(hunk);
        }
        out.push(cluster);
    }
}

/// The range of a side that has the base range `base`.
fn side_range(base: &Range<usize>, hunks: &[Hunk]) -> Range<usize> {
    match (hunks.first(), hunks.last()) {
        (Some(first), Some(last)) => {
            let start = first.side.start - (first.base.start - base.start);
            start..last.side.end + (base.end - last.base.end)
        }
        _ => 0..0,
    }
}

impl Merger<'_, '_> {
    pub(super) fn inlines(&mut self, parts: Three<&[Inline]>) -> Vec<Inline> {
        if let Some(inlines) = pick(parts.base, parts.ours, parts.theirs) {
            return inlines.to_vec();
        }
        let atoms = parts.map(|inlines| Atoms::new(inlines, self.budget));
        let ours = hunks(&atoms.base, &atoms.ours, self.budget);
        let theirs = hunks(&atoms.base, &atoms.theirs, self.budget);
        let mut out = Vec::new();
        let mut next = 0;
        let rewritten = is_rewritten(&atoms.base, &ours) || is_rewritten(&atoms.base, &theirs);
        if rewritten {
            return self.collision(atoms.map(|atoms| atoms.items));
        }
        for cluster in clusters(&atoms.base, ours, theirs) {
            out.extend(atoms.base.at(next..cluster.base.start));
            next = cluster.base.end;
            let ours = side_range(&cluster.base, &cluster.ours);
            let theirs = side_range(&cluster.base, &cluster.theirs);
            if cluster.theirs.is_empty() {
                out.extend(atoms.ours.at(ours));
            } else if cluster.ours.is_empty() {
                out.extend(atoms.theirs.at(theirs));
            } else {
                let pieces = Three {
                    base: atoms.base.at(cluster.base),
                    ours: atoms.ours.at(ours),
                    theirs: atoms.theirs.at(theirs),
                };
                out.extend(self.collision(pieces));
            }
        }
        out.extend(atoms.base.at(next..atoms.base.items.len()));
        join_text(out)
    }

    fn collision(&mut self, pieces: Three<Vec<Inline>>) -> Vec<Inline> {
        if pieces.ours == pieces.theirs {
            return join_text(pieces.ours);
        }
        let (head, tail) = shared_ends(&pieces);
        let middle = |items: Vec<Inline>| {
            let end = items.len().saturating_sub(tail);
            items.at(head.min(end)..end).to_vec()
        };
        let mut out = pieces.ours.at(..head).to_vec();
        let end = pieces.ours.at(pieces.ours.len() - tail..).to_vec();
        out.extend(self.clash(pieces.map(middle)));
        out.extend(end);
        join_text(out)
    }

    fn clash(&mut self, pieces: Three<Vec<Inline>>) -> Vec<Inline> {
        if let ([base], [ours], [theirs]) = (
            pieces.base.as_slice(),
            pieces.ours.as_slice(),
            pieces.theirs.as_slice(),
        ) {
            let before = self.conflicts.len();
            if let Some(merged) = self.container(Three { base, ours, theirs }) {
                return vec![merged];
            }
            self.conflicts.truncate(before);
        }
        let kind = match (pieces.base.is_empty(), &pieces.ours, &pieces.theirs) {
            (true, ..) => ConflictKind::InsertInsert,
            (_, ours, theirs) if ours.is_empty() || theirs.is_empty() => ConflictKind::EditDelete,
            _ => ConflictKind::EditEdit,
        };
        let texts = Three {
            base: text(&pieces.base),
            ours: text(&pieces.ours),
            theirs: text(&pieces.theirs),
        };
        let number = self.record(kind, texts);
        vec![inline_marker(number, kind, pieces.map(join_text))]
    }

    /// Merges the content of an inline that both sides edited.
    fn container(&mut self, parts: Three<&Inline>) -> Option<Inline> {
        let kind = std::mem::discriminant(parts.base);
        if [parts.ours, parts.theirs].map(std::mem::discriminant) != [kind, kind] {
            return None;
        }
        // An inline with its attributes and no content.
        let mut merged = match (parts.base, parts.ours, parts.theirs) {
            (Inline::Quoted(b, _), Inline::Quoted(o, _), Inline::Quoted(t, _)) => {
                Inline::Quoted(pick(*b, *o, *t)?, Vec::new())
            }
            (Inline::Cite(b), Inline::Cite(o), Inline::Cite(t)) => {
                Inline::cite(pick(&b.0, &o.0, &t.0)?.clone(), Vec::new())
            }
            (Inline::Link(b), Inline::Link(o), Inline::Link(t))
            | (Inline::Image(b), Inline::Image(o), Inline::Image(t)) => {
                let target = pick(&b.2, &o.2, &t.2)?.clone();
                let attr = merge_attr(&b.0, &o.0, &t.0)?;
                if matches!(parts.ours, Inline::Link(_)) {
                    Inline::link(attr, Vec::new(), target)
                } else {
                    Inline::image(attr, Vec::new(), target)
                }
            }
            (Inline::Span(b), Inline::Span(o), Inline::Span(t)) => {
                Inline::span(merge_attr(&b.0, &o.0, &t.0)?, Vec::new())
            }
            (Inline::Note(b), Inline::Note(o), Inline::Note(t)) => {
                return Some(Inline::Note(self.blocks(b, o, t)));
            }
            (_, Inline::Emph(_), _) => Inline::Emph(Vec::new()),
            (_, Inline::Underline(_), _) => Inline::Underline(Vec::new()),
            (_, Inline::Strong(_), _) => Inline::Strong(Vec::new()),
            (_, Inline::Strikeout(_), _) => Inline::Strikeout(Vec::new()),
            (_, Inline::Superscript(_), _) => Inline::Superscript(Vec::new()),
            (_, Inline::Subscript(_), _) => Inline::Subscript(Vec::new()),
            (_, Inline::SmallCaps(_), _) => Inline::SmallCaps(Vec::new()),
            _ => return None,
        };
        let inner = self.inlines(Three {
            base: children(parts.base)?,
            ours: children(parts.ours)?,
            theirs: children(parts.theirs)?,
        });
        match &mut merged {
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Quoted(_, x) => *x = inner,
            Inline::Cite(b) => b.1 = inner,
            Inline::Link(b) | Inline::Image(b) => b.1 = inner,
            Inline::Span(b) => b.1 = inner,
            _ => {}
        }
        Some(merged)
    }
}

/// The number of items that all sides share at the start and at the end. An
/// insertion has no base, so there the two sides decide.
fn shared_ends(pieces: &Three<Vec<Inline>>) -> (usize, usize) {
    let base = if pieces.base.is_empty() {
        &pieces.ours
    } else {
        &pieces.base
    };
    let shortest = base.len().min(pieces.ours.len()).min(pieces.theirs.len());
    let equal = |b: usize, o: usize, t: usize| {
        pieces.ours.at(o) == pieces.theirs.at(t) && pieces.ours.at(o) == base.at(b)
    };
    let head = (0..shortest).take_while(|&i| equal(i, i, i)).count();
    let tail = (1..=shortest - head)
        .take_while(|&i| {
            equal(
                base.len() - i,
                pieces.ours.len() - i,
                pieces.theirs.len() - i,
            )
        })
        .count();
    (head, tail)
}

/// Joins the text that [`Atoms`] split.
fn join_text(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    let mut text = String::new();
    let mut inlines = inlines.into_iter().peekable();
    while let Some(inline) = inlines.next() {
        match inline {
            Inline::Str(part) => {
                text.push_str(&part);
                if !matches!(inlines.peek(), Some(Inline::Str(_))) {
                    out.push(Inline::Str(std::mem::take(&mut text).into()));
                }
            }
            inline => out.push(inline),
        }
    }
    out
}
