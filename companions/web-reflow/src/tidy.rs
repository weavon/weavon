//! Join the blocks that one paragraph, formula or figure left behind.
use std::collections::BTreeSet;
use weavon_pdf_decompile::{Block, Kind, RecoveredDoc};

type Words = BTreeSet<String>;

/// The words of a block that no line end took apart.
fn learn(b: &Block, known: &mut Words) {
    let mut start = 0;
    let mut broken = b.text.starts_with(char::is_lowercase);
    for end in b.breaks.iter().copied().chain([b.text.len()]) {
        let Some(line) = b.text.get(start..end) else {
            return;
        };
        start = end;
        let open = line.ends_with('-');
        let line = line.trim_end_matches('-');
        let mut words = line
            .split(|c: char| !c.is_alphanumeric() && c != '-')
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        if open {
            words.pop();
        }
        known.extend(
            words
                .into_iter()
                .skip(usize::from(broken))
                .filter(|w| w.len() > 1),
        );
        broken = open;
    }
}

/// Whether the hyphen between the parts of a word at a line end belongs to the
/// word. The other words of the document decide.
fn hyphenated(head: &str, tail: &str, known: &Words) -> bool {
    let part = |c: char| !c.is_alphanumeric();
    let a = head.rsplit(part).next().unwrap_or("").to_lowercase();
    let b = tail.split(part).next().unwrap_or("").to_lowercase();
    if !tail.starts_with(char::is_lowercase) || !head.ends_with(char::is_lowercase) {
        return true;
    }
    if known.contains(&format!("{a}{b}")) {
        return false;
    }
    const ENDINGS: [&str; 10] = [
        "ation", "ing", "ment", "ness", "able", "ible", "ally", "tion", "sion", "ative",
    ];
    let whole = |w: &str| w.len() > 5 && !ENDINGS.iter().any(|e| w.starts_with(e));
    known.contains(&format!("{a}-{b}"))
        || a.len() > 2 && known.contains(&a) && (known.contains(&b) || whole(&a) && whole(&b))
}

fn append(prior: &mut Block, next: &Block, known: &Words) {
    if let Some(head) = prior.text.strip_suffix('-') {
        if !hyphenated(head, &next.text, known) {
            prior.text.pop();
        }
    } else if !prior.text.ends_with(' ') {
        prior.text.push(' ');
    }
    prior.text.push_str(&next.text);
    if next.text.len() * 2 > prior.text.len() {
        prior.font.clone_from(&next.font);
    }
    prior.ambiguous_text |= next.ambiguous_text;
    prior.ambiguous_role |= next.ambiguous_role;
}

/// `[12]` at the start of an entry in a list of sources.
fn entry(text: &str) -> Option<usize> {
    text.strip_prefix('[')?.split_once(']')?.0.parse().ok()
}

/// `(4)` or `(5a)`, once or more.
fn number(text: &str) -> bool {
    !text.is_empty()
        && text.split(' ').all(|part| {
            part.strip_prefix('(')
                .and_then(|p| p.strip_suffix(')'))
                .is_some_and(|p| {
                    let digits = p.trim_end_matches(|c: char| c.is_ascii_lowercase());
                    (1..=3).contains(&digits.len())
                        && p.len() <= digits.len() + 1
                        && digits.bytes().all(|b| b.is_ascii_digit())
                })
        })
}

fn formula(b: &Block) -> bool {
    matches!(b.kind, Kind::Equation { .. })
        || b.text.len() < 240 && b.text.contains(['=', '>', '<', '≡', '≈', '≪', '∑', '∫'])
}

fn prose(b: &Block) -> bool {
    matches!(b.kind, Kind::Paragraph | Kind::Item { .. } | Kind::Caption)
}

fn label(b: &Block, body: &str) -> bool {
    b.font != body
        && b.text.chars().count() <= 48
        && !b.kind.chrome()
        && !matches!(b.kind, Kind::Caption | Kind::Heading(_) | Kind::Table(_))
}

fn tick(b: &Block) -> bool {
    b.text.chars().count() <= 6 && b.text.contains(|c: char| c.is_ascii_digit())
}

struct Place {
    /// The right edge of the text column.
    right: i32,
    two: bool,
}

/// Whether `b` goes on with the text of `a` on the next line.
fn continues(a: &Block, b: &Block, last: (i32, i32), place: &Place) -> bool {
    let (bottom, right) = last;
    let size = a.size.max(1);
    let gap = b.bounds.y - bottom;
    let shift = b.bounds.x - a.bounds.x;
    if a.column != b.column
        || (a.size - b.size).abs() > size / 20
        || !(-size / 4..=size / 2).contains(&gap)
        || b.bounds.h < size / 2
        || a.text.len() + b.text.len() > 4096
        || entry(&b.text).is_some()
    {
        return false;
    }
    if entry(&a.text).is_some() {
        return (-size / 5..size * 3).contains(&shift);
    }
    if !matches!(b.kind, Kind::Paragraph) || !(size * -3 / 2..=size / 5).contains(&shift) {
        return false;
    }
    let open = !finished(&a.text);
    let full = right > place.right - size * 4;
    place.two && a.font == b.font && a.bounds.w > (place.right - a.bounds.x) * 2 / 3
        || full && (open || a.ambiguous_role)
        || open && b.text.starts_with(char::is_lowercase)
}

/// Join text that goes on in the next column or on the next page.
fn carry(out: &mut Vec<Block>, known: &Words, body: &str) {
    let mut open: Option<(usize, (usize, usize))> = None;
    let mut i = 0;
    while i < out.len() {
        let b = &out[i];
        let place = (b.page, b.column);
        if let Some((at, from)) = open
            && b.font == out[at].font
            && matches!(b.kind, Kind::Paragraph)
        {
            let a = &out[at];
            let near = place != from && b.page <= from.0 + 1;
            let goes_on = if entry(&a.text).is_some() {
                entry(&b.text).is_none()
            } else {
                b.text.starts_with(char::is_lowercase)
            };
            open = None;
            if near && goes_on && a.size == b.size && a.text.len() + b.text.len() <= 4096 {
                let next = out.remove(i);
                let a = &mut out[at];
                append(a, &next, known);
                a.ambiguous_role = true;
                open = (!finished(&a.text)).then_some((at, place));
                continue;
            }
        }
        let b = &out[i];
        let listed = entry(&b.text).is_some();
        if matches!(b.kind, Kind::Paragraph) && (b.font == body && !formula(b) || listed) {
            open = (!finished(&b.text)).then_some((i, place));
        }
        i += 1;
    }
}

fn finished(text: &str) -> bool {
    text.ends_with(['.', ':', ';', '!', '?', '”', '"'])
}

/// Join blocks of `doc`. `two` says that the pages have two columns.
pub fn tidy(doc: &mut RecoveredDoc, two: bool) {
    let mut known = Words::new();
    let mut fonts = std::collections::BTreeMap::<String, usize>::new();
    for b in &mut doc.blocks {
        let mut at = b.text.char_indices().map(|(n, _)| n).enumerate();
        b.breaks = std::mem::take(&mut b.breaks)
            .into_iter()
            .filter_map(|end| at.find(|(n, _)| *n == end).map(|(_, byte)| byte))
            .collect();
        learn(b, &mut known);
        *fonts.entry(b.font.clone()).or_default() += b.text.len();
    }
    let body = fonts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map_or(String::new(), |(font, _)| font);
    for b in &mut doc.blocks {
        for at in std::mem::take(&mut b.breaks).into_iter().rev() {
            if let (Some(head), Some(tail)) = (b.text.get(..at), b.text.get(at..))
                && let Some(head) = head.strip_suffix('-')
                && !hyphenated(head, tail, &known)
            {
                b.text.remove(at - 1);
            }
        }
    }
    let mut out = Vec::<Block>::new();
    let mut blocks = std::mem::take(&mut doc.blocks);
    for page in blocks.chunk_by_mut(|a, b| a.page == b.page) {
        labels(page, &body);
        rows(page);
        let from = out.len();
        let mut last = (0, 0);
        for b in page.iter_mut().filter(|b| !b.text.is_empty()) {
            let right = out[from..]
                .iter()
                .chain([&*b])
                .filter(|p| p.column == b.column && prose(p))
                .map(|p| p.bounds.right())
                .max()
                .unwrap_or(0);
            if number(&b.text) && attach(&mut out[from..], b) {
                continue;
            }
            let end = (b.bounds.bottom(), b.bounds.right());
            if let Some(prior) = out[from..].last_mut() {
                let place = Place { right, two };
                let wrapped = formula(prior)
                    && b.text.starts_with(['+', '−', '=', '×', '·', '≈'])
                    && b.text.len() < 240
                    && b.bounds.y - prior.bounds.bottom() < b.size * 2;
                if wrapped || prose(prior) && continues(prior, b, last, &place) {
                    append(prior, b, &known);
                    let r = &mut prior.bounds;
                    let bottom = r.bottom().max(b.bounds.bottom());
                    let edge = r.right().max(b.bounds.right());
                    r.x = r.x.min(b.bounds.x);
                    r.w = edge - r.x;
                    r.h = bottom - r.y;
                    last = end;
                    continue;
                }
            }
            last = end;
            out.push(b.clone());
        }
    }
    carry(&mut out, &known, &body);
    for b in &mut out {
        if matches!(b.kind, Kind::Paragraph) && b.text.len() > 200 && super::bold(&b.font) {
            b.font.clone_from(&body);
        }
    }
    doc.blocks = out.into_iter().flat_map(entries).collect();
}

/// Give an equation the number at the edge of its column.
fn attach(before: &mut [Block], b: &Block) -> bool {
    let parts = b.text.split(' ').collect::<Vec<_>>();
    let middle = b.bounds.y + b.bounds.h / 2;
    let near = |p: &Block| {
        p.column == b.column
            && formula(p)
            && !(p.text.ends_with(')') && p.text.contains("  ("))
            && p.bounds.y - b.size * 3 < b.bounds.bottom()
            && b.bounds.y < p.bounds.bottom() + b.size * 3
    };
    let mut found = (0..before.len())
        .rev()
        .take(4)
        .filter(|&i| near(&before[i]))
        .collect::<Vec<_>>();
    found.sort_by_key(|&i| {
        let r = before[i].bounds;
        let far = (r.y + r.h / 2 - middle).abs();
        (far / b.size.max(1), std::cmp::Reverse(i))
    });
    found.truncate(parts.len());
    found.sort_unstable();
    if found.len() != parts.len() {
        return false;
    }
    for (i, part) in found.into_iter().zip(parts) {
        before[i].text.push_str("  ");
        before[i].text.push_str(part);
    }
    true
}

/// Write the labels of one figure as one block.
fn labels(page: &mut [Block], body: &str) {
    let mut run = Vec::new();
    let text = (0..page.len())
        .filter(|&i| !page[i].text.trim().is_empty())
        .collect::<Vec<_>>();
    for i in text.into_iter().map(Some).chain([None]) {
        if let Some(i) = i.filter(|&i| label(&page[i], body)) {
            run.push(i);
            continue;
        }
        let ids = std::mem::take(&mut run);
        let ticks = ids.iter().filter(|&&i| tick(&page[i])).count();
        if ids.len() < 6 || ticks < 3 || ticks * 4 < ids.len() {
            continue;
        }
        let all = ids
            .iter()
            .map(|&i| std::mem::take(&mut page[i].text).trim().to_owned())
            .collect::<Vec<_>>();
        page[ids[0]].text = all.join(" · ");
        page[ids[0]].kind = Kind::Paragraph;
    }
}

/// Join the words of one line that wide spaces took apart.
fn rows(page: &mut [Block]) {
    let level = |a: &Block, b: &Block| {
        a.column == b.column
            && a.size == b.size
            && prose(a)
            && prose(b)
            && !a.text.is_empty()
            && !b.text.is_empty()
            && a.bounds.h < a.size * 3 / 2
            && b.bounds.h < b.size * 3 / 2
            && (a.bounds.bottom() - b.bounds.bottom()).abs() < a.size / 4
    };
    for run in page.chunk_by_mut(level) {
        run.sort_by_key(|b| b.bounds.x);
        for i in (1..run.len()).rev() {
            let (a, b) = run.split_at_mut(i);
            let (a, b) = (&mut a[i - 1], &mut b[0]);
            if (0..a.size * 3).contains(&(b.bounds.x - a.bounds.right())) {
                a.text.push(' ');
                a.text.push_str(&b.text);
                a.bounds.w = b.bounds.right() - a.bounds.x;
                b.text.clear();
            }
        }
    }
}

/// Give each entry in a list of sources its own block.
fn entries(b: Block) -> Vec<Block> {
    let mut out = vec![b];
    while let Some(b) = out.last_mut()
        && let Some(n) = entry(&b.text)
        && let Some(at) = b.text.find(&format!(" [{}] ", n + 1))
    {
        let mut next = b.clone();
        next.text = b.text.split_off(at).split_off(1);
        out.push(next);
    }
    out
}
