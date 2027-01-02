//! Name each finished block from its text and its place on the page.

use super::*;
use crate::chrome::{numeral, roman};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Count {
    Bullet,
    /// A dash or a star, which prose also uses.
    Dash,
    Number,
    Letter,
    Roman,
    /// Numbers joined by dots, such as `3.2`.
    Path,
}
/// The label in front of a list entry.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Marker<'a> {
    pub text: &'a str,
    core: &'a str,
    count: Count,
}
impl<'a> Marker<'a> {
    pub fn read(line: &'a str) -> Option<Self> {
        let line = line.trim_start();
        let text = line.split_whitespace().next()?;
        if line.trim_end().len() <= text.len() {
            return None;
        }
        let of = |core, count| Some(Self { text, core, count });
        if matches!(
            text,
            "•" | "●" | "◦" | "▪" | "‣" | "■" | "□" | "○" | "◆" | "➢" | "\u{f0b7}"
        ) {
            return of(text, Count::Bullet);
        }
        if matches!(text, "-" | "*" | "–" | "—" | "−") {
            return of(text, Count::Dash);
        }
        let closed = text.ends_with(['.', ')']);
        let core = text
            .strip_prefix('(')
            .unwrap_or(text)
            .trim_end_matches(['.', ')']);
        let small = |p: &str| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
        if core.contains('.') && core.split('.').all(small) {
            return of(core, Count::Path);
        }
        if !closed {
            return None;
        }
        if small(core) {
            return of(core, Count::Number);
        }
        if core.len() == 1 && core.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return of(core, Count::Letter);
        }
        roman(core).and_then(|_| of(core, Count::Roman))
    }
    pub fn bullet(&self) -> bool {
        self.count == Count::Bullet
    }
    pub fn dash(&self) -> bool {
        self.count == Count::Dash
    }
    fn ordered(&self) -> bool {
        !matches!(self.count, Count::Bullet | Count::Dash)
    }
    fn frame(&self) -> (&'a str, &'a str) {
        self.text.split_once(self.core).unwrap_or(("", ""))
    }
    /// Whether `next` is the entry after this one in the same list.
    pub fn precedes(&self, next: &Marker<'_>) -> bool {
        if !self.ordered() {
            return self.text == next.text;
        }
        if self.count == Count::Path || next.count == Count::Path {
            return path_precedes(self.core, next.core);
        }
        if self.frame() != next.frame() {
            return false;
        }
        let letter = |m: &Marker<'_>| (m.core.len() == 1).then(|| m.core.as_bytes()[0]);
        let letters = letter(self)
            .zip(letter(next))
            .is_some_and(|(a, b)| a.is_ascii_alphabetic() && a + 1 == b);
        let romans = roman(self.core)
            .zip(roman(next.core))
            .is_some_and(|(a, b)| a + 1 == b);
        let numbers = self
            .core
            .parse::<u32>()
            .ok()
            .zip(next.core.parse::<u32>().ok())
            .is_some_and(|(a, b)| a + 1 == b);
        letters || romans || numbers
    }
}
fn path_precedes(a: &str, b: &str) -> bool {
    let parts = |s: &str| {
        s.split('.')
            .map_while(|p| p.parse::<u32>().ok())
            .collect::<Vec<_>>()
    };
    let (a, b) = (parts(a), parts(b));
    let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    match (a.get(shared), b.get(shared)) {
        (Some(x), Some(y)) => x + 1 == *y && b[shared + 1..].iter().all(|&n| n == 1),
        (None, Some(_)) => b[shared..].iter().all(|&n| n == 1),
        _ => false,
    }
}

/// Whether the text can end a sentence, a label or a list entry.
pub(crate) fn finished(text: &str) -> bool {
    text.trim_end()
        .trim_end_matches(['"', '\'', '”', '’', '»', ')', ']'])
        .ends_with(['.', '!', '?', ':', ';', '…', '。', '！', '？', '：', '；'])
}
/// The rest of a line after its first word starts like the middle of a sentence.
fn runs_on(line: &str) -> bool {
    line.split_whitespace()
        .nth(1)
        .is_some_and(|w| w.starts_with(char::is_lowercase))
}

fn relation(c: char) -> bool {
    "=∑∫√≤≥≈±∞≠∂×".contains(c)
}
fn operator(c: char) -> bool {
    relation(c) || "+-−–*/·<>^→∈÷".contains(c)
}
const FUNCTIONS: [&str; 14] = [
    "sin", "cos", "tan", "log", "ln", "exp", "max", "min", "lim", "det", "arg", "mod", "gcd", "var",
];
/// A number, a variable of one or two letters, or a function name.
fn operand(token: &str) -> bool {
    let mut words = token
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty());
    token.chars().any(char::is_alphanumeric)
        && words.all(|w| w.chars().count() <= 2 || FUNCTIONS.contains(&w))
}
/// Whether a line is a formula and not a sentence that mentions one.
pub(crate) fn formula(text: &str) -> bool {
    text.contains(relation)
        && text
            .split_whitespace()
            .filter(|t| t.chars().filter(|c| c.is_alphabetic()).count() > 2)
            .count()
            <= 1
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Token {
    Operand,
    Operator,
    /// Operands joined by operators without spaces, such as `x=3`.
    Both,
    Word,
}
fn token(text: &str) -> Token {
    if text.chars().all(operator) {
        return Token::Operator;
    }
    if !text.contains(operator) {
        return if operand(text) {
            Token::Operand
        } else {
            Token::Word
        };
    }
    let sides = text.split(operator).collect::<Vec<_>>();
    let unary = text.starts_with(['-', '−', '+', '±', '√', '∑', '∫', '∂']);
    let whole = sides
        .iter()
        .enumerate()
        .all(|(i, s)| operand(s) || i == 0 && unary && s.is_empty());
    match (whole, sides.len()) {
        (true, 2) if unary => Token::Operand,
        (true, _) => Token::Both,
        _ => Token::Word,
    }
}
/// Find formulas inside a sentence. Operands and operators must alternate.
fn inline_math(text: &str) -> Vec<core::ops::Range<usize>> {
    const CLOSING: [char; 5] = ['.', ',', ';', ':', '?'];
    let mut out = Vec::new();
    let mut open: Option<(core::ops::Range<usize>, Token)> = None;
    let mut close = |open: &mut Option<(core::ops::Range<usize>, Token)>| {
        if let Some((range, last)) = open.take()
            && last != Token::Operator
            && text[range.clone()].contains(relation)
        {
            out.push(range)
        }
    };
    let base = text.as_ptr() as usize;
    for word in text.split_whitespace() {
        let start = word.as_ptr() as usize - base;
        let bare = word.trim_end_matches(CLOSING);
        let kind = token(bare);
        let end = start + bare.len();
        let fits = open.as_ref().is_some_and(|(_, last)| {
            (*last == Token::Operator) != (kind == Token::Operator) && kind != Token::Word
        });
        match &mut open {
            Some((range, last)) if fits => {
                range.end = end;
                *last = kind
            }
            _ => {
                close(&mut open);
                let starts = matches!(kind, Token::Operand | Token::Both) && !bare.is_empty();
                open = starts.then_some((start..end, kind));
            }
        }
        if bare.len() < word.len() {
            close(&mut open);
            open = None;
        }
    }
    close(&mut open);
    out
}

/// A label such as "Figure 3." or "Table 2 Results". A sentence that starts
/// with a reference goes on in lower case.
fn caption(text: &str) -> bool {
    let Some(rest) = ["Figure", "Fig.", "FIGURE", "Table", "TABLE"]
        .iter()
        .find_map(|k| text.strip_prefix(k))
        .filter(|r| r.starts_with(char::is_whitespace))
    else {
        return false;
    };
    let mut words = rest.split_whitespace();
    let Some(number) = words.next() else {
        return false;
    };
    let core = number.trim_end_matches(['.', ':', ')']);
    let labelled = core.contains(|c: char| c.is_ascii_digit()) || roman(core).is_some();
    labelled
        && (core.len() < number.len()
            || words
                .next()
                .is_none_or(|w| !w.starts_with(char::is_lowercase)))
}
/// One pair of quotation marks holds the whole text.
fn quoted(text: &str) -> bool {
    [('“', '”'), ('‘', '’'), ('"', '"'), ('«', '»'), ('„', '“')]
        .iter()
        .any(|&(open, shut)| {
            text.strip_prefix(open).is_some_and(|rest| {
                rest.find(shut).is_some_and(|at| {
                    rest[at..]
                        .trim_start_matches(shut)
                        .trim_matches(['.', ',', ' '])
                        .is_empty()
                })
            })
        })
}

/// Name a finished block. `listed` tells that another entry of the same list
/// stands near it.
pub(crate) fn classify(b: &mut Block, listed: bool, code: bool, em: i32, w: i32) {
    if b.kind != Kind::Paragraph {
        return;
    }
    if code {
        b.kind = Kind::Code;
        return;
    }
    let s = b.text.trim();
    let large = b.size > em * 6 / 5;
    let bold = b.font.contains("Bold") && s.len() < 100 && !s.ends_with('.');
    let entry = Marker::read(s);
    let mut doubtful = false;
    let item = entry.filter(|m| {
        let on = runs_on(s);
        match m.count {
            Count::Bullet => true,
            _ if m.ordered() && (large || bold) => false,
            Count::Dash => {
                doubtful = !listed;
                true
            }
            Count::Path => listed || !on,
            Count::Letter if m.core.starts_with(char::is_uppercase) && m.text.len() == 2 => {
                doubtful = !listed;
                listed
            }
            Count::Number => {
                doubtful = !listed && on;
                listed || !on
            }
            Count::Letter | Count::Roman => true,
        }
    });
    let kind = if let Some(m) = item {
        Kind::Item {
            marker: m.text.into(),
            ordered: m.ordered(),
            depth: 0,
        }
    } else if caption(s) {
        Kind::Caption
    } else if quoted(s) && b.size >= em {
        Kind::Quote
    } else if formula(s) {
        Kind::Equation { bar: None }
    } else if large || bold {
        Kind::Heading(if b.size >= em * 3 / 2 { 1 } else { 2 })
    } else if b.size < em * 9 / 10
        && b.bounds.w < w / 4
        && (b.bounds.x > w * 3 / 4 || b.bounds.right() < w / 4)
    {
        Kind::Sidenote
    } else {
        Kind::Paragraph
    };
    b.ambiguous_role |= doubtful;
    if matches!(kind, Kind::Paragraph | Kind::Item { .. } | Kind::Sidenote) {
        for range in inline_math(&b.text) {
            let inside = |s: &Inline| s.range.start >= range.start && s.range.end <= range.end;
            let at = b
                .inlines
                .iter()
                .position(|s| s.range.start >= range.start)
                .unwrap_or(b.inlines.len());
            let split = b.inlines[at..]
                .iter()
                .any(|s| s.range.start < range.end && !inside(s));
            if !split {
                b.inlines.insert(
                    at,
                    Inline {
                        range,
                        kind: InlineKind::Math,
                    },
                );
            }
        }
    }
    b.kind = kind;
}

/// Join a numerator, its bar and a denominator into one equation.
pub(crate) fn fractions(lines: &mut Vec<Block>, page: &Page, em: i32, f: &mut Fuel) -> Result<()> {
    let mut used = alloc::vec![false; page.atoms.len()];
    for s in lines.iter().flat_map(|b| &b.sources) {
        used[s.atom] = true
    }
    for (id, atom) in page.atoms.iter().enumerate() {
        let r = atom.bounds;
        if used[id]
            || !matches!(atom.paint, Paint::Rule)
            || r.h > em / 4
            || r.w < em / 2
            || r.w > 24 * em
        {
            continue;
        }
        f.step(lines.len() * 3)?;
        let centre = |b: Rect| b.x + b.w / 2;
        let near =
            |b: &Block| b.kind == Kind::Paragraph && (centre(b.bounds) - centre(r)).abs() <= em / 4;
        let top = lines.iter().position(|b| {
            near(b) && (-em / 2..=em / 2).contains(&(r.y - b.bounds.bottom())) && b.bounds.y < r.y
        });
        let bottom = lines.iter().position(|b| {
            near(b)
                && (-em / 2..=em / 2).contains(&(b.bounds.y - r.bottom()))
                && b.bounds.bottom() > r.bottom()
        });
        let (Some(t), Some(d)) = (top, bottom) else {
            continue;
        };
        let width = lines[t].bounds.w.max(lines[d].bounds.w);
        let part = |b: &Block| {
            b.text
                .split_whitespace()
                .all(|w| token(w.trim_end_matches([',', '.'])) != Token::Word)
        };
        if t == d
            || r.w < width - em / 4
            || r.w > width + 2 * em
            || !(part(&lines[t]) || part(&lines[d]))
        {
            continue;
        }
        f.step(page.atoms.len())?;
        let boxed = page.atoms.iter().enumerate().any(|(i, a)| {
            let edge = a.bounds;
            i != id
                && matches!(a.paint, Paint::Rule | Paint::Path)
                && edge.h > em / 4
                && edge.x <= r.right() + em / 4
                && edge.right() >= r.x - em / 4
                && edge.y <= r.bottom() + em / 4
                && edge.bottom() >= r.y - em / 4
        });
        if boxed {
            continue;
        }
        let beside = lines.iter().enumerate().any(|(i, b)| {
            i != t
                && i != d
                && b.bounds.y < r.bottom() + em / 4
                && b.bounds.bottom() > r.y - em / 4
                && b.bounds.x <= r.right() + 2 * em
                && b.bounds.right() >= r.x - 2 * em
        });
        let den = lines.remove(d);
        let num = &mut lines[t - usize::from(d < t)];
        num.kind = Kind::Equation {
            bar: Some(num.text.len() + 1),
        };
        num.append(den, Some(' '));
        num.add_mark(id);
        num.ambiguous_role |= beside;
    }
    Ok(())
}

/// The label of a footnote: a number, or one of the usual signs.
pub(crate) fn note_label(text: &str) -> Option<&str> {
    let label = text.split_whitespace().next()?.trim_end_matches(['.', ')']);
    let sign = matches!(label, "*" | "†" | "‡" | "§" | "**");
    let number = label.len() <= 5 && matches!(numeral(label), Some((false, _)));
    (sign || number && label.bytes().all(|b| b.is_ascii_digit())).then_some(label)
}
/// Connect small blocks low on the page to the raised numbers in the text.
pub(crate) fn link_notes(
    blocks: &mut [Block],
    start: usize,
    h: i32,
    em: i32,
    f: &mut Fuel,
) -> Result<()> {
    for i in start..blocks.len() {
        let (before, tail) = blocks.split_at_mut(i);
        let b = &mut tail[0];
        if i64::from(b.bounds.y) < i64::from(h) * 7 / 10
            || b.size >= em
            || !matches!(
                b.kind,
                Kind::Paragraph | Kind::Item { .. } | Kind::Sidenote | Kind::Equation { bar: None }
            )
        {
            continue;
        }
        let Some(m) = note_label(&b.text) else {
            continue;
        };
        for (anchor, a) in before.iter_mut().enumerate().skip(start).rev() {
            f.step(1 + a.inlines.len())?;
            if !matches!(a.kind, Kind::Paragraph | Kind::Item { .. }) {
                continue;
            }
            if let Some(span) = a.inlines.iter_mut().find(|s| {
                matches!(s.kind, InlineKind::Superscript) && a.text.get(s.range.clone()) == Some(m)
            }) {
                span.kind = InlineKind::Note(m.into());
                b.kind = Kind::Footnote {
                    marker: m.into(),
                    anchor,
                };
                break;
            }
        }
    }
    Ok(())
}
