//! Put the parts of a formula on one line before the page becomes blocks.
//!
//! TeX paints a fraction, a radical and a large delimiter as separate glyphs at
//! separate heights. Read as lines of text they come apart. This pass finds the
//! parts by their geometry and writes each group as one run on the baseline of
//! its line, for example `(ϕ₁ + ϕ₂)/f`.
use super::{Error, Result, glyphs};
use weavon_base::Fuel;
use weavon_pdf_decompile::{Atom, Page, Paint, Rect, Run};

/// The rise and the depth of a glyph in the TeX math extension encoding, in
/// thousandths of its size. These glyphs hang below the baseline.
fn extent(code: usize) -> (i32, i32) {
    let delimiter = |size| (40, [1160, 1760, 2360, 2960][size]);
    match code {
        0..=15 | 112 => delimiter(0),
        16 | 17 | 46..=53 | 64 | 65 | 68 | 69 | 104..=111 | 113 | 116 => delimiter(1),
        18..=31 | 114 => delimiter(2),
        32..=45 | 115 => delimiter(3),
        56..=59 => (0, 900),
        60 | 61 => (0, 1800),
        62 => (0, 300),
        54 | 55 | 63 | 66 | 67 | 117 | 119..=121 | 126 | 127 => (0, 600),
        72 | 82 => (0, 1111),
        73 | 90 => (0, 2222),
        71 | 75 | 77 | 79 | 88 | 89 | 91..=95 | 97 => (0, 1400),
        98..=103 => (722, 0),
        118 => (40, 560),
        122..=125 => (120, 0),
        _ => (0, 1000),
    }
}

const FAMILIES: [&str; 21] = [
    "CMMI",
    "CMSY",
    "CMEX",
    "CMBSY",
    "MSAM",
    "MSBM",
    "EUFM",
    "EUSM",
    "LMMATH",
    "LATINMODERNMATH",
    "MTMI",
    "MTSY",
    "MTEX",
    "TXMI",
    "TXSY",
    "TXEX",
    "RTXMI",
    "PXMI",
    "PXSY",
    "NTXMI",
    "NTXSY",
];
pub fn font(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    FAMILIES.iter().any(|f| name.starts_with(f))
}

/// One painted piece of text. The vertical axis points down.
#[derive(Clone)]
struct Ink {
    x: i32,
    right: i32,
    /// The right edge without scripts. A second script starts here.
    stem: i32,
    top: i32,
    bottom: i32,
    base: i32,
    size: i32,
    text: String,
    /// The byte where the scripts of the text begin.
    scripts: Option<usize>,
    font: String,
    math: bool,
    /// The code in the extension encoding, for a glyph from such a font.
    code: Option<usize>,
    advances: Vec<i32>,
    slot: usize,
    whole: bool,
    changed: bool,
    unproven: bool,
}
impl Ink {
    fn em(&self, thousandths: i32) -> i32 {
        (i64::from(self.size) * i64::from(thousandths) / 1000) as i32
    }
    fn center(&self) -> i32 {
        self.x + (self.right - self.x) / 2
    }
    fn alone(&self) -> bool {
        self.whole && !self.changed && self.code.is_none()
    }
    /// Take the place of `self`, and give the slot of `other` back.
    fn absorb(&mut self, other: &Ink) {
        self.changed = true;
        self.unproven |= other.unproven;
        self.math |= other.math;
    }
}

fn read(page: &Page) -> Vec<Ink> {
    let mut out = Vec::new();
    for (slot, atom) in page.atoms.iter().enumerate() {
        let Some(run) = atom.run().filter(|r| !r.rotated && r.size > 0) else {
            continue;
        };
        let em = |n: i32| (i64::from(run.size) * i64::from(n) / 1000) as i32;
        let ink = Ink {
            x: atom.bounds.x,
            right: atom.bounds.right(),
            stem: atom.bounds.right(),
            top: run.baseline - em(750),
            bottom: run.baseline + em(250),
            base: run.baseline,
            size: run.size,
            text: run.text.clone(),
            scripts: None,
            font: run.font.clone(),
            math: font(&run.font),
            code: None,
            advances: run.advances.clone(),
            slot,
            whole: true,
            changed: false,
            unproven: run.unproven,
        };
        if !run.text.chars().any(|c| glyphs::extension(c).is_some())
            || run.advances.len() != run.text.chars().count()
        {
            out.push(ink);
            continue;
        }
        let mut x = ink.x;
        for (c, &w) in run.text.chars().zip(&run.advances) {
            let mut one = Ink {
                x,
                right: x.saturating_add(w),
                stem: x.saturating_add(w),
                text: glyphs::plain(c).into(),
                advances: vec![w],
                whole: run.advances.len() == 1,
                ..ink.clone()
            };
            if let Some(code) = glyphs::extension(c) {
                let (rise, depth) = extent(code);
                one.code = Some(code);
                one.top = run.baseline - em(rise);
                one.bottom = run.baseline + em(depth);
                if !(98..=103).contains(&code) {
                    one.base = run.baseline + em((depth - rise) / 2 + 250);
                }
            }
            x = one.right;
            out.push(one);
        }
    }
    out
}

/// Cut the plain text that crosses `x` in two. `undo` gets the whole piece.
fn cut(inks: &mut Vec<Ink>, at: usize, x: i32, undo: &mut Vec<(usize, Ink)>) {
    let ink = &inks[at];
    if ink.changed || ink.advances.len() != ink.text.chars().count() {
        return;
    }
    let mut edge = ink.x;
    let mut keep = 0;
    for w in &ink.advances {
        if edge + w / 2 > x {
            break;
        }
        edge += w;
        keep += 1;
    }
    if keep == 0 || keep == ink.advances.len() {
        return;
    }
    let split = ink.text.char_indices().nth(keep).map_or(0, |p| p.0);
    undo.push((at, ink.clone()));
    let mut tail = ink.clone();
    tail.text = ink.text[split..].into();
    tail.advances = ink.advances[keep..].to_vec();
    tail.x = edge;
    tail.whole = false;
    let head = &mut inks[at];
    head.text.truncate(split);
    head.advances.truncate(keep);
    head.right = edge;
    head.stem = edge;
    head.whole = false;
    inks.push(tail);
}

const RAISED: &str = "0⁰1¹2²3³4⁴5⁵6⁶7⁷8⁸9⁹+⁺−⁻-⁻=⁼(⁽)⁾nⁿiⁱ";
const LOWERED: &str = "0₀1₁2₂3₃4₄5₅6₆7₇8₈9₉+₊−₋-₋=₌(₍)₎aₐeₑiᵢjⱼkₖlₗmₘnₙoₒpₚrᵣsₛtₜuᵤvᵥxₓ";

/// Write `text` above or below the line. A character without such a form gives
/// the notation `^(…)` or `_(…)` for the whole script.
fn script(text: &str, raised: bool) -> String {
    let text = text.replace(' ', "");
    if raised && text.chars().all(|c| "′*∗†‡°".contains(c)) {
        return text.replace('∗', "*");
    }
    let table = if raised { RAISED } else { LOWERED };
    let form = |c: char| {
        let mut pairs = table.chars();
        while let (Some(from), Some(to)) = (pairs.next(), pairs.next()) {
            if from == c {
                return Some(to);
            }
        }
        None
    };
    if let Some(small) = text.chars().map(form).collect::<Option<String>>() {
        return small;
    }
    if raised
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || ",*∗".contains(c))
    {
        return text
            .split_inclusive([',', '*', '∗'])
            .map(|part| {
                script(part.trim_end_matches([',', '*', '∗']), true)
                    + part.trim_start_matches(|c: char| c.is_ascii_digit())
            })
            .collect::<String>()
            .replace('∗', "*");
    }
    let mark = if raised { '^' } else { '_' };
    if text.chars().count() == 1 || !raised && text.chars().all(char::is_alphanumeric) {
        format!("{mark}{text}")
    } else {
        format!("{mark}({text})")
    }
}

/// Text in reading order for pieces on one baseline.
fn line(parts: &[Ink]) -> String {
    let mut order = parts.iter().collect::<Vec<_>>();
    order.sort_by_key(|p| p.x);
    let mut out = String::new();
    let mut end = None;
    for p in order {
        if end.is_some_and(|end| p.x - end > p.em(140)) && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push_str(&p.text);
        end = Some(p.right);
    }
    out.trim().into()
}

/// Whether the text needs parentheses next to a fraction bar.
fn compound(text: &str, below: bool) -> bool {
    let mut depth = 0;
    let mut letters = 0;
    for c in text.chars() {
        match c {
            '(' | '[' | '{' | '⟨' => depth += 1,
            ')' | ']' | '}' | '⟩' => depth -= 1,
            ' ' | '+' | '−' | '-' | '±' | '=' | '/' | '·' | '×' if depth == 0 => return true,
            c if depth == 0 && c.is_alphabetic() && c.to_lowercase().eq([c])
                || c.is_uppercase() =>
            {
                letters += 1
            }
            c if c.is_ascii_digit() && letters == 0 && below => letters |= 0,
            _ => {}
        }
    }
    let number = text.starts_with(|c: char| c.is_ascii_digit());
    below && letters + usize::from(number) > 1
}

fn wrapped(text: &str, below: bool) -> String {
    if compound(text, below) {
        format!("({text})")
    } else {
        text.into()
    }
}

/// The line of pieces next to the bar on one side.
fn side(inks: &[Ink], bar: Rect, above: bool) -> Vec<usize> {
    let near = (0..inks.len())
        .filter(|&i| {
            let p = &inks[i];
            let slack = p.em(120);
            let gap = if above {
                bar.y - p.base
            } else {
                p.base - bar.y
            };
            p.center() > bar.x - slack
                && p.center() < bar.right() + slack
                && (0..p.em(2600)).contains(&gap)
                && (above || p.top >= bar.y - p.em(160))
        })
        .collect::<Vec<_>>();
    let Some(first) = near
        .iter()
        .map(|&i| &inks[i])
        .min_by_key(|p| (p.base - bar.y).abs())
    else {
        return near;
    };
    let (base, slack) = (first.base, first.em(500));
    near.into_iter()
        .filter(|&i| (inks[i].base - base).abs() <= slack)
        .collect()
}

fn span(inks: &[Ink], ids: &[usize]) -> (i32, i32) {
    ids.iter().fold((i32::MAX, i32::MIN), |(a, b), &i| {
        (a.min(inks[i].x), b.max(inks[i].right))
    })
}

fn contiguous(inks: &[Ink], ids: &[usize]) -> bool {
    let mut order = ids.to_vec();
    order.sort_by_key(|&i| inks[i].x);
    let mut end = i32::MAX;
    order.into_iter().all(|i| {
        let p = &inks[i];
        let near = p.x.saturating_sub(end) <= p.em(1200);
        end = if end == i32::MAX {
            p.right
        } else {
            end.max(p.right)
        };
        near
    })
}

/// The largest piece of a group sets its size and its font.
fn lead(inks: &[Ink], ids: &[usize]) -> Option<Ink> {
    ids.iter()
        .map(|&i| &inks[i])
        .max_by_key(|p| (p.size, p.code.is_none(), -p.x))
        .cloned()
}

fn take(inks: &mut Vec<Ink>, mut ids: Vec<usize>) -> Vec<Ink> {
    ids.sort_unstable_by(|a, b| b.cmp(a));
    ids.dedup();
    ids.into_iter().map(|i| inks.swap_remove(i)).collect()
}

fn fraction(inks: &mut Vec<Ink>, bar: Rect, undo: &mut Vec<(usize, Ink)>) -> Option<Ink> {
    for x in [bar.x, bar.right()] {
        for i in 0..inks.len() {
            let p = &inks[i];
            if p.x < x && p.right > x && (p.base - bar.y).abs() < p.em(1500) {
                cut(inks, i, x, undo);
            }
        }
    }
    let over = side(inks, bar, true);
    let under = side(inks, bar, false);
    let all = over.iter().chain(&under).copied().collect::<Vec<_>>();
    let main = lead(inks, &all)?;
    let fits = |ids: &[usize]| {
        let (a, b) = span(inks, ids);
        !ids.is_empty()
            && contiguous(inks, ids)
            && (a + (b - a) / 2 - bar.x - bar.w / 2).abs() <= main.em(300)
            && b - a <= bar.w + main.em(400)
    };
    let widest = [&over, &under]
        .map(|ids| {
            let (a, b) = span(inks, ids);
            b.saturating_sub(a)
        })
        .into_iter()
        .max()?;
    let axis = bar.y + main.em(250);
    let beside = inks.iter().any(|p| {
        (p.base - axis).abs() <= p.em(80)
            && ((0..=p.em(700)).contains(&(bar.x - p.right))
                || (0..=p.em(700)).contains(&(p.x - bar.right())))
    });
    if !fits(&over)
        || !fits(&under)
        || widest < bar.w - main.em(500)
        || !all.iter().any(|&i| inks[i].math) && !beside
        || over.iter().any(|i| under.contains(i))
    {
        return None;
    }
    let text = |ids: &[usize]| line(&ids.iter().map(|&i| inks[i].clone()).collect::<Vec<_>>());
    let text = format!(
        "{}/{}",
        wrapped(&text(&over), false),
        wrapped(&text(&under), true)
    );
    let factor = inks.iter().any(|p| {
        (p.base - axis).abs() <= p.em(80)
            && (-p.em(50)..=p.em(350)).contains(&(p.x - bar.right()))
            && p.text
                .starts_with(|c: char| c.is_alphanumeric() || "([{|√".contains(c))
    });
    let text = if factor && !text.ends_with(')') {
        format!("({text})")
    } else {
        text
    };
    let parts = take(inks, all);
    let mut new = Ink {
        x: bar.x,
        right: bar.right(),
        stem: bar.right(),
        top: parts.iter().map(|p| p.top).min()?,
        bottom: parts.iter().map(|p| p.bottom).max()?,
        base: bar.y + main.em(250),
        text,
        code: None,
        scripts: None,
        advances: Vec::new(),
        ..main
    };
    for p in &parts {
        new.absorb(p);
    }
    new.unproven = true;
    Some(new)
}

fn radical(inks: &mut Vec<Ink>, bar: Rect, undo: &mut Vec<(usize, Ink)>) -> Option<Ink> {
    let sign = inks.iter().position(|p| {
        let start = p.code.map_or(p.base - p.em(40), |_| p.top);
        p.text == "√"
            && !p.changed
            && (p.right - bar.x).abs() <= p.em(120)
            && (start - bar.y).abs() <= p.em(120)
    })?;
    let root = inks[sign].clone();
    let depth = if root.code.is_some() {
        root.bottom
    } else {
        root.base + root.em(960)
    };
    let inside = |p: &Ink| {
        let middle = p.base - p.em(250);
        middle > bar.y && middle < depth.max(bar.y + p.em(1100))
    };
    for i in 0..inks.len() {
        let p = &inks[i];
        if p.x < bar.right() && p.right > bar.right() && inside(p) {
            cut(inks, i, bar.right(), undo);
        }
    }
    let ids = (0..inks.len())
        .filter(|&i| {
            let p = &inks[i];
            i != sign
                && inside(p)
                && p.center() >= bar.x - p.em(100)
                && p.center() <= bar.right() + p.em(100)
        })
        .collect::<Vec<_>>();
    let main = lead(inks, &ids)?;
    let text = line(&ids.iter().map(|&i| inks[i].clone()).collect::<Vec<_>>());
    let single = text.chars().filter(|c| !"₀₁₂₃₄₅₆₇₈₉".contains(*c)).count() == 1
        || text.chars().all(|c| c.is_ascii_digit());
    let mut all = ids;
    all.push(sign);
    let parts = take(inks, all);
    let mut new = Ink {
        x: root.x,
        right: bar.right(),
        stem: bar.right(),
        top: bar.y,
        bottom: depth,
        text: if single {
            format!("√{text}")
        } else {
            format!("√({text})")
        },
        code: None,
        scripts: None,
        advances: Vec::new(),
        slot: root.slot,
        ..main
    };
    for p in &parts {
        new.absorb(p);
    }
    new.unproven |= !single;
    Some(new)
}

/// Pieces of the same size on the same baseline that touch each other.
fn group(inks: &[Ink], from: usize) -> Vec<usize> {
    let mut ids = vec![from];
    let mut right = inks[from].right;
    let first = &inks[from];
    loop {
        let next = (0..inks.len())
            .filter(|i| !ids.contains(i))
            .filter(|&i| {
                let p = &inks[i];
                p.code.is_none()
                    && (p.size - first.size).abs() <= first.em(80)
                    && (p.base - first.base).abs() <= first.em(90)
                    && (-first.em(150)..=first.em(320)).contains(&(p.x - right))
            })
            .min_by_key(|&i| inks[i].x);
        let Some(next) = next else {
            return ids;
        };
        right = right.max(inks[next].right);
        ids.push(next);
    }
}

/// Write the sums and products with their limits, for example `∑ᵢ₌₁²`.
fn limits(inks: &mut Vec<Ink>) {
    let mut i = 0;
    while i < inks.len() {
        let op = inks[i].clone();
        i += 1;
        if !op.code.is_some_and(|c| matches!(c, 70..=97)) || op.changed {
            continue;
        }
        let mut found = Vec::new();
        for above in [false, true] {
            let start = (0..inks.len())
                .filter(|&j| {
                    let p = &inks[j];
                    let gap = if above {
                        op.top - p.base
                    } else {
                        p.base - op.bottom
                    };
                    p.code.is_none()
                        && p.size * 5 < op.size * 4
                        && (0..op.em(1100)).contains(&gap)
                        && p.right > op.x - op.em(1200)
                        && p.x < op.right + op.em(1200)
                })
                .min_by_key(|&j| inks[j].x);
            let Some(start) = start else { continue };
            let ids = group(inks, start);
            let (a, b) = span(inks, &ids);
            if (a + (b - a) / 2 - op.center()).abs() <= op.em(350) {
                let text = line(&ids.iter().map(|&j| inks[j].clone()).collect::<Vec<_>>());
                found.push((ids, script(&text, above)));
            }
        }
        if found.is_empty() {
            continue;
        }
        let mut new = op.clone();
        for (_, text) in &found {
            new.text.push_str(text);
        }
        let mut ids = found.into_iter().flat_map(|p| p.0).collect::<Vec<_>>();
        ids.push(i - 1);
        for p in take(inks, ids) {
            new.absorb(&p);
            new.x = new.x.min(p.x);
            new.right = new.right.max(p.right);
        }
        new.x = op.x;
        new.right = op.right;
        new.advances.clear();
        inks.push(new);
        i = 0;
    }
}

/// Accents that a font paints apart from their letters, the combining form of
/// each, and the pairs that have one character.
const ACCENTS: [(char, char, &str); 13] = [
    ('´', '\u{301}', "aáeéiíoóuúyýcćnńrŕsślĺzź"),
    ('`', '\u{300}', "aàeèiìoòuù"),
    ('ˆ', '\u{302}', "aâeêiîoôuûcĉgĝ"),
    ('¨', '\u{308}', "aäeëiïoöuüyÿ"),
    ('˜', '\u{303}', "aãnñoõ"),
    ('ˇ', '\u{30c}', "cčdďeěnňrřsštťzž"),
    ('˘', '\u{306}', "aăgğ"),
    ('˚', '\u{30a}', "aåuů"),
    ('˝', '\u{30b}', "oőuű"),
    ('¯', '\u{304}', "aāeēiīoōuū"),
    ('˙', '\u{307}', "cċeėgġzżnṅmṁpṗhḣrṙxẋyẏ"),
    ('⃗', '\u{20d7}', ""),
    ('\u{338}', '\u{338}', "=≠∈∉≡≢<≮>≯≤≰≥≱∼≁≃≄≈≉"),
];
fn accent(ink: &Ink) -> Option<&'static (char, char, &'static str)> {
    ACCENTS
        .iter()
        .find(|(c, ..)| ink.text.starts_with(*c) && ink.text.len() == c.len_utf8())
}
fn accented(base: char, &(_, mark, pairs): &(char, char, &str)) -> String {
    let small = base.to_lowercase().next().unwrap_or(base);
    let small = if small == 'ı' { 'i' } else { small };
    let mut chars = pairs.chars();
    while let (Some(from), Some(to)) = (chars.next(), chars.next()) {
        if from == small {
            return if base.is_uppercase() {
                to.to_uppercase().collect()
            } else {
                to.into()
            };
        }
    }
    [base, mark].iter().collect()
}

/// Put each accent on the letter below it.
fn marks(inks: &mut Vec<Ink>) {
    let mut i = 0;
    while i < inks.len() {
        let mark = inks[i].clone();
        i += 1;
        let Some(kind) = accent(&mark) else {
            continue;
        };
        let strike = kind.0 == '\u{338}';
        let at = if strike {
            mark.x + mark.em(300)
        } else {
            mark.center()
        };
        let below = (0..inks.len())
            .filter(|&j| {
                let p = &inks[j];
                p.x - p.em(100) <= at
                    && at <= p.right + p.em(150)
                    && (-mark.em(100)..mark.em(1000)).contains(&(p.base - mark.base))
                    && (strike || p.text.chars().any(char::is_alphabetic))
                    && accent(p).is_none()
            })
            .min_by_key(|&j| (inks[j].base - mark.base, (inks[j].center() - at).abs()));
        let Some(below) = below else { continue };
        let letter = &mut inks[below];
        let mut edge = letter.x;
        let place = letter
            .text
            .char_indices()
            .zip(letter.advances.iter().chain(std::iter::repeat(&0)))
            .find_map(|(c, w)| {
                edge += w;
                (edge >= at && (strike || c.1.is_alphabetic())).then_some(c)
            })
            .or_else(|| letter.text.char_indices().next_back());
        let Some((at, c)) = place else { continue };
        letter
            .text
            .replace_range(at..at + c.len_utf8(), &accented(c, kind));
        letter.advances.clear();
        letter.absorb(&mark);
        inks.swap_remove(i - 1);
        i = 0;
    }
}

/// Put a raised mark at the start of a line on the text that follows it.
fn lead_mark(inks: &mut Vec<Ink>, at: usize) -> bool {
    let s = &inks[at];
    if !s
        .text
        .chars()
        .all(|c| c.is_ascii_digit() || "*∗†‡".contains(c))
    {
        return false;
    }
    let next = (0..inks.len()).find(|&j| {
        let p = &inks[j];
        p.size * 5 > s.size * 6
            && (-p.em(50)..=p.em(150)).contains(&(p.x - s.right))
            && (p.em(200)..p.em(600)).contains(&(p.base - s.base))
            && p.text.starts_with(char::is_alphabetic)
    });
    let Some(next) = next else { return false };
    let small = script(&s.text, true);
    let mark = s.clone();
    let p = &mut inks[next];
    p.text.insert_str(0, &small);
    p.x = mark.x;
    p.advances.clear();
    p.absorb(&mark);
    inks.swap_remove(at);
    true
}

/// Put scripts on their bases, the smallest first.
fn attach(inks: &mut Vec<Ink>) {
    marks(inks);
    let mut sizes = inks.iter().map(|p| p.size).collect::<Vec<_>>();
    sizes.sort_unstable();
    sizes.dedup();
    for size in sizes {
        let mut i = 0;
        while i < inks.len() {
            let s = &inks[i];
            i += 1;
            if s.size != size || s.code.is_some() {
                continue;
            }
            let base = (0..inks.len())
                .filter(|&j| {
                    let p = &inks[j];
                    let gap = (s.x - p.right).max((s.x - p.stem).min(0));
                    let rise = p.base - s.base;
                    let level = if p.code.is_some() {
                        s.top >= p.top - p.em(400) && s.bottom <= p.bottom + p.em(500)
                    } else {
                        (-p.em(600)..-p.em(80)).contains(&rise)
                            || (p.em(200)..p.em(if p.changed { 900 } else { 600 })).contains(&rise)
                    };
                    p.size * 5 > size * 6
                        && level
                        && (-p.em(200)..=p.em(200)).contains(&gap)
                        && !p.text.ends_with([' ', '√'])
                })
                .min_by_key(|&j| (s.x - inks[j].stem).abs().min((s.x - inks[j].right).abs()));
            let Some(base) = base else {
                if lead_mark(inks, i - 1) {
                    i = 0;
                }
                continue;
            };
            let ids = group(inks, i - 1);
            let text = line(&ids.iter().map(|&j| inks[j].clone()).collect::<Vec<_>>());
            let p = &inks[base];
            let raised = if p.code.is_some() {
                s.base < p.base
            } else {
                s.base < p.base - p.em(200)
            };
            let math = !raised
                || p.math
                || p.changed
                || ids.iter().any(|&j| inks[j].math)
                || text
                    .chars()
                    .all(|c| c.is_ascii_digit() || ",*∗−-".contains(c));
            if ids.contains(&base) || !math {
                continue;
            }
            let small = script(&text, raised);
            let right = ids.iter().map(|&j| inks[j].right).max().unwrap_or(p.right);
            let mut new = p.clone();
            new.unproven |= small.starts_with(['^', '_']) && small.contains('(');
            let at = new.scripts.unwrap_or(new.text.len());
            new.scripts = Some(at);
            if raised {
                new.text.push_str(&small);
            } else {
                new.text.insert_str(at, &small);
            }
            new.advances.clear();
            let edge = p.right;
            let mut all = ids;
            all.push(base);
            for p in take(inks, all) {
                new.absorb(&p);
            }
            new.right = edge.max(right);
            inks.push(new);
            i = 0;
        }
    }
}

/// Join the pieces of an extensible delimiter into one character.
fn pieces(inks: &mut Vec<Ink>) {
    let whole = |code| match code {
        48 | 64 | 66 => Some('('),
        49 | 65 | 67 => Some(')'),
        50 | 52 | 54 => Some('['),
        51 | 53 | 55 => Some(']'),
        56 | 58 | 60 | 62 => Some('{'),
        57 | 59 | 61 => Some('}'),
        _ => None,
    };
    let mut i = 0;
    while i < inks.len() {
        let top = &inks[i];
        let sign = top.code.and_then(whole);
        i += 1;
        let Some(sign) = sign else { continue };
        let ids = (0..inks.len())
            .filter(|&j| {
                let p = &inks[j];
                (p.x - top.x).abs() <= top.em(60)
                    && (p.code.and_then(whole) == Some(sign) || p.code == Some(62))
                    && (p.base - top.base).abs() < top.em(9000)
            })
            .collect::<Vec<_>>();
        if ids.len() < 2 {
            continue;
        }
        let mut new = top.clone();
        for p in take(inks, ids) {
            new.absorb(&p);
            new.top = new.top.min(p.top);
            new.bottom = new.bottom.max(p.bottom);
        }
        new.text = sign.into();
        new.code = Some(0);
        new.base = new.top + (new.bottom - new.top) / 2 + new.em(250);
        inks.push(new);
        i = 0;
    }
}

/// Join a vertical label that was painted letter by letter. Each letter of such
/// a label is its own run, and the label reads upward.
fn upright(page: &mut Page) {
    let mut last: Option<usize> = None;
    for i in 0..page.atoms.len() {
        let b = page.atoms[i].bounds;
        let Some(run) = page.atoms[i].run().filter(|r| r.rotated).cloned() else {
            continue;
        };
        if let Some(at) = last {
            let a = page.atoms[at].bounds;
            let gap = a.y - b.bottom();
            let single = run.text.chars().count() <= 2;
            if single
                && a.x < b.right()
                && b.x < a.right()
                && (-run.size / 4..=run.size * 3 / 4).contains(&gap)
                && let Paint::Text(label) = &mut page.atoms[at].paint
            {
                if gap > run.size / 5 {
                    label.text.push(' ');
                    label.advances.push(gap);
                }
                label.text.push_str(&run.text);
                label.advances.extend(&run.advances);
                label.unproven |= run.unproven;
                page.atoms[at].bounds = Rect {
                    x: a.x.min(b.x),
                    y: b.y,
                    w: a.right().max(b.right()) - a.x.min(b.x),
                    h: a.bottom() - b.y,
                };
                page.atoms[i].paint = Paint::Clip;
                page.atoms[i].bounds = NOWHERE;
                page.atoms[i].clip = None;
                continue;
            }
        }
        last = Some(i);
    }
}

const NOWHERE: Rect = Rect {
    x: 0,
    y: 0,
    w: 0,
    h: 0,
};

/// Rewrite the formulas of one page. A page without a math font stays as it is.
pub fn rewrite(page: &mut Page, f: &mut Fuel) -> Result<()> {
    upright(page);
    let mut runs = page.atoms.iter().filter_map(Atom::run);
    if !runs.any(|r| font(&r.font) || ACCENTS.iter().any(|a| r.text.chars().eq([a.0]))) {
        return Ok(());
    }
    let count = page.atoms.len();
    let bars = page
        .atoms
        .iter()
        .enumerate()
        .filter(|(_, a)| {
            matches!(a.paint, Paint::Rule)
                && a.bounds.h <= 1500
                && (1000..=page.width / 2).contains(&a.bounds.w)
        })
        .map(|(slot, a)| (slot, a.bounds))
        .collect::<Vec<_>>();
    if count <= 12_000 && bars.len() <= 400 {
        f.step(count * (bars.len() + 32) + count * count / 4)
            .map_err(|_| Error::Budget)?;
        f.reserve(count * size_of::<Ink>())
            .map_err(|_| Error::Budget)?;
        solve(page, bars);
    }
    for atom in &mut page.atoms {
        if let Paint::Text(run) = &mut atom.paint
            && run.text.chars().any(|c| glyphs::extension(c).is_some())
        {
            run.text = run.text.chars().map(glyphs::plain).collect();
        }
    }
    Ok(())
}

fn solve(page: &mut Page, mut bars: Vec<(usize, Rect)>) {
    let mut inks = read(page);
    pieces(&mut inks);
    limits(&mut inks);
    attach(&mut inks);
    bars.sort_by_key(|(_, r)| r.w);
    let mut empty = Vec::new();
    for (slot, bar) in bars {
        for read in [radical, fraction] {
            let (whole, mut undo) = (inks.len(), Vec::new());
            if let Some(new) = read(&mut inks, bar, &mut undo) {
                inks.push(new);
                empty.push(slot);
                attach(&mut inks);
                break;
            }
            for (at, ink) in undo.into_iter().rev() {
                inks[at] = ink;
            }
            inks.truncate(whole);
        }
    }
    let kept = inks
        .iter()
        .filter(|p| p.alone())
        .map(|p| p.slot)
        .collect::<std::collections::BTreeSet<_>>();
    let blank = Atom {
        clip: None,
        bounds: NOWHERE,
        paint: Paint::Clip,
    };
    for (slot, atom) in page.atoms.iter_mut().enumerate() {
        if atom.run().is_some_and(|r| !r.rotated && r.size > 0) && !kept.contains(&slot) {
            empty.push(slot);
        }
    }
    let clips = empty
        .iter()
        .map(|&slot| (slot, page.atoms[slot].clip))
        .collect::<std::collections::BTreeMap<_, _>>();
    for &slot in &empty {
        page.atoms[slot] = blank.clone();
    }
    inks.retain(|p| !p.alone());
    inks.sort_by_key(|p| (p.slot, p.x));
    let mut free = clips.clone();
    for p in inks {
        let chars = p.text.chars().count();
        if chars == 0 {
            continue;
        }
        let w = (p.right - p.x).max(1);
        let mut advances = vec![w / chars as i32; chars];
        advances[0] += w - w / chars as i32 * chars as i32;
        if p.advances.len() == chars {
            advances = p.advances;
        }
        let atom = Atom {
            clip: clips.get(&p.slot).copied().flatten(),
            bounds: Rect {
                x: p.x,
                y: p.base - (i64::from(p.size) * 4 / 5) as i32,
                w,
                h: p.size,
            },
            paint: Paint::Text(Run {
                text: p.text,
                font: p.font,
                size: p.size,
                baseline: p.base,
                rotated: false,
                advances,
                unproven: p.unproven,
            }),
        };
        if free.remove(&p.slot).is_some() {
            page.atoms[p.slot] = atom;
        } else {
            page.atoms.push(atom);
        }
    }
}
