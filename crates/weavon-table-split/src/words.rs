use crate::geometry::{Axis, GridLine, Interval, SpanBox};
use crate::grid::Piece;

const WORD_GAP_EM: f32 = 0.15;
pub(crate) const COLUMN_GAP_EM: f32 = 1.0;
const NUMBER_GAP_EM: f32 = 0.3;
const DIGIT_GROUP_GAP_EM: f32 = 0.35;
const AMOUNT_SIGN_GAP_EM: f32 = 6.0;
const HEADING_GAP_EM: f32 = 0.5;
const HEADING_GAP_SPACES: f32 = 1.8;
const NOTE_MARK_GAP_EM: f32 = 0.7;
const SAME_LINE_OVERLAP: f32 = 0.5;
const HEADING_WORDS: usize = 8;
const MIN_HEIGHT: f32 = 0.1;

const PLACEHOLDERS: &[&str] = &[
    "-", "\u{2013}", "\u{2014}", "\u{2212}", "--", "---", "...", "\u{2026}", "n.a.", "n.a", "n/a",
    "N/A", "NA", "(NA)", "(X)", "(D)", "(S)", "(Z)", "*",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Quantity,
    YearOrRange,
    Placeholder,
    AmountSign,
    PercentSign,
    NoteMark,
    Leader,
    Text,
}

impl Kind {
    fn of(text: &str) -> Self {
        if PLACEHOLDERS.contains(&text) {
            return Self::Placeholder;
        }
        if text
            .chars()
            .all(|c| "$\u{20ac}\u{a3}\u{a5}\u{b1}".contains(c))
        {
            return Self::AmountSign;
        }
        if text == "%" {
            return Self::PercentSign;
        }
        if text.len() == 1 && text.starts_with(|c: char| c.is_ascii_lowercase()) {
            return Self::NoteMark;
        }
        if text
            .chars()
            .all(|c| ".\u{2026}\u{b7}_\u{2024}\u{2025}".contains(c))
        {
            return Self::Leader;
        }
        let number = without_note_marks(text);
        let known = |c: char| {
            c.is_numeric() || ".,%+-\u{2212}\u{2013}()$\u{20ac}\u{a3}\u{a5}\u{b1}/:'".contains(c)
        };
        if !number.contains(char::is_numeric) || !number.chars().all(known) {
            return Self::Text;
        }
        if is_year(number) || is_list_number(number) || is_range(number) {
            return Self::YearOrRange;
        }
        Self::Quantity
    }

    pub(crate) fn is_value(self) -> bool {
        matches!(self, Self::Quantity | Self::YearOrRange | Self::Placeholder)
    }
}

fn without_note_marks(text: &str) -> &str {
    let text = text.trim_end_matches(['*', '\u{2020}', '\u{2021}']);
    let text = text
        .strip_suffix(|c: char| c.is_ascii_lowercase())
        .unwrap_or(text);
    text.strip_prefix(|c: char| c.is_ascii_lowercase())
        .unwrap_or(text)
}

fn is_year(text: &str) -> bool {
    text.len() == 4 && matches!(text.parse(), Ok(1800..=2199))
}

fn is_list_number(text: &str) -> bool {
    text.strip_suffix(['.', ')'])
        .is_some_and(|number| number.chars().all(char::is_numeric))
}

fn is_range(text: &str) -> bool {
    let after_first_digit = text.trim_start_matches(|c: char| !c.is_numeric());
    after_first_digit.contains(['-', '\u{2013}', '/', ':'])
}

#[derive(Clone, Debug)]
pub(crate) struct Word {
    wall_before: bool,
    pub(crate) x: Interval,
    pub(crate) y: Interval,
    pub(crate) em: f32,
    pub(crate) kind: Kind,
    pub(crate) text: String,
    pub(crate) pieces: Vec<Piece>,
}

#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub(crate) words: Vec<Word>,
    pub(crate) y: Interval,
    pub(crate) em: f32,
}

impl Line {
    pub(crate) fn new(words: Vec<Word>) -> Option<Self> {
        let first = words.first()?;
        let (mut y, mut em) = (first.y, first.em);
        for word in &words {
            y = y.union(word.y);
            em = em.max(word.em);
        }
        Some(Self { words, y, em })
    }

    pub(crate) fn filtered(&self, keep: impl Fn(&Word) -> bool) -> Option<Self> {
        let mut words = self.words.clone();
        words.retain(keep);
        Self::new(words)
    }

    pub(crate) fn x(&self) -> Interval {
        extent(&self.words)
    }

    fn smallest_space(&self) -> f32 {
        self.words
            .windows(2)
            .map(|pair| pair[1].x.lo - pair[0].x.hi)
            .filter(|&gap| gap > WORD_GAP_EM * self.em)
            .fold(f32::INFINITY, f32::min)
    }

    pub(crate) fn heading_gap(&self) -> f32 {
        (HEADING_GAP_EM * self.em).max(HEADING_GAP_SPACES * self.smallest_space())
    }

    pub(crate) fn is_tight_heading(&self) -> bool {
        let gap = self.heading_gap();
        let line = Chunk::new(&self.words);
        let names = line.split_where(|left, right| right.x.lo - left.x.hi >= gap);
        names.len() >= 3
            && self.words.len() < HEADING_WORDS * names.len()
            && !self.words.iter().any(|word| word.kind == Kind::Quantity)
    }

    pub(crate) fn chunks(&self, walls: &[f32]) -> Vec<Chunk<'_>> {
        let mut chunks = Vec::new();
        let mut start = 0;
        for index in 1..self.words.len() {
            let (left, right) = (&self.words[index - 1], &self.words[index]);
            let is_walled = right.kind != Kind::Leader
                && walls
                    .iter()
                    .any(|&wall| left.x.center() < wall && wall < right.x.center());
            if right.wall_before || is_walled || is_column_break(left, right) {
                chunks.push(Chunk::new(&self.words[start..index]));
                start = index;
            }
        }
        chunks.push(Chunk::new(&self.words[start..]));
        chunks
    }
}

fn is_column_break(left: &Word, right: &Word) -> bool {
    let gap = (right.x.lo - left.x.hi) / left.em.max(right.em);
    let limit = match (left.kind, right.kind) {
        (Kind::AmountSign, kind) if kind.is_value() => AMOUNT_SIGN_GAP_EM,
        (Kind::Leader, kind) if kind.is_value() => WORD_GAP_EM,
        (Kind::Text | Kind::Leader, Kind::Leader) => return false,
        (Kind::PercentSign, kind) if kind.is_value() => NUMBER_GAP_EM,
        (kind, Kind::AmountSign) if kind.is_value() => NUMBER_GAP_EM,
        (kind, Kind::NoteMark) | (Kind::NoteMark, kind) if kind.is_value() => NOTE_MARK_GAP_EM,
        (a, b) if a.is_value() && b.is_value() => {
            if are_digit_groups(&left.text, &right.text) {
                DIGIT_GROUP_GAP_EM
            } else {
                NUMBER_GAP_EM
            }
        }
        _ => COLUMN_GAP_EM,
    };
    gap >= limit
}

fn are_digit_groups(left: &str, right: &str) -> bool {
    let left = left.trim_start_matches(['-', '\u{2212}', '(', '+']);
    let right = right.trim_end_matches(')');
    let group = right.split(['.', ',']).next().unwrap_or(right);
    (1..=3).contains(&left.len())
        && left.chars().all(|c| c.is_ascii_digit())
        && group.len() == 3
        && group.chars().all(|c| c.is_ascii_digit())
}

fn extent(words: &[Word]) -> Interval {
    let mut x = Interval {
        lo: f32::INFINITY,
        hi: f32::NEG_INFINITY,
    };
    for word in words {
        x = x.union(word.x);
    }
    x
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Chunk<'l> {
    pub(crate) words: &'l [Word],
    pub(crate) x: Interval,
}

impl<'l> Chunk<'l> {
    pub(crate) fn new(words: &'l [Word]) -> Self {
        Self {
            words,
            x: extent(words),
        }
    }

    pub(crate) fn split_where(self, is_cut: impl Fn(&Word, &Word) -> bool) -> Vec<Self> {
        let words = self.words.chunk_by(|left, right| !is_cut(left, right));
        words.map(Self::new).collect()
    }

    fn has(&self, kind: Kind) -> bool {
        self.words.iter().any(|word| word.kind == kind)
    }

    pub(crate) fn is_value(&self) -> bool {
        self.words.iter().any(|word| word.kind.is_value())
            && self
                .words
                .iter()
                .all(|word| !matches!(word.kind, Kind::Text | Kind::Leader))
    }

    pub(crate) fn is_quantity(&self) -> bool {
        self.is_value() && self.has(Kind::Quantity)
    }

    pub(crate) fn is_placeholder(&self) -> bool {
        self.is_value() && !self.has(Kind::Quantity) && self.has(Kind::Placeholder)
    }

    pub(crate) fn is_note_mark(&self) -> bool {
        self.words.iter().all(|word| word.kind == Kind::NoteMark)
    }

    pub(crate) fn is_list_mark(&self) -> bool {
        let [word] = self.words else {
            return false;
        };
        let text = word.text.trim_start_matches('(');
        match text.strip_suffix(['.', ')']) {
            Some(mark) => mark.chars().count() <= 3 && mark.chars().all(char::is_alphanumeric),
            None => [
                "\u{2022}", "\u{25aa}", "\u{25cf}", "\u{b7}", "-", "\u{2013}", "*", "o",
            ]
            .contains(&text),
        }
    }

    pub(crate) fn starts_lowercase(&self) -> bool {
        self.words[0].text.starts_with(char::is_lowercase)
    }

    pub(crate) fn ends_sentence(&self) -> bool {
        let last = &self.words[self.words.len() - 1];
        last.text.ends_with(['.', '!', '?', ':', ';'])
    }

    pub(crate) fn ends_open(&self) -> bool {
        let last = &self.words[self.words.len() - 1];
        let count = |bracket| -> usize {
            let words = self.words.iter();
            words.map(|word| word.text.matches(bracket).count()).sum()
        };
        count('(') > count(')')
            || (last.kind != Kind::Placeholder && last.text.ends_with(['-', '\u{2013}', ',']))
    }
}

struct Fragment<'a> {
    x: Interval,
    y: Interval,
    em: f32,
    text: &'a str,
    piece: Piece,
    space_before: bool,
    space_after: bool,
}

pub(crate) fn lines(spans: &[SpanBox<'_>], rules: &[GridLine]) -> Vec<Line> {
    let mut walls: Vec<_> = rules
        .iter()
        .filter(|rule| rule.axis == Axis::Vertical && rule.is_usable())
        .collect();
    weavon_base::sort::sort_by(&mut walls, |a, b| a.at.total_cmp(&b.at));
    let mut fragments = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        if span.is_usable() {
            push_fragments(index, span, &mut fragments);
        }
    }
    let mut lines = Vec::new();
    for mut line in cluster(fragments) {
        weavon_base::sort::sort_by(&mut line, |a, b| a.x.lo.total_cmp(&b.x.lo));
        lines.extend(Line::new(join_words(&line, &walls)));
    }
    lines
}

fn push_fragments<'a>(index: usize, span: &SpanBox<'a>, fragments: &mut Vec<Fragment<'a>>) {
    let total = span.text.chars().count().max(1) as f32;
    let at = |chars: usize| span.x0 + (span.x1 - span.x0) * chars as f32 / total;
    let (mut chars_before, mut start) = (0, 0);
    for part in span.text.split_inclusive(char::is_whitespace) {
        let text = part.trim_end();
        let chars = text.chars().count();
        if chars > 0 {
            let end = start + text.len();
            fragments.push(Fragment {
                x: Interval::new(at(chars_before), at(chars_before + chars)),
                y: Interval::new(span.y0, span.y1),
                em: span.font_size,
                text,
                piece: Piece {
                    span: index,
                    start,
                    end,
                },
                space_before: start > 0,
                space_after: end < span.text.len(),
            });
        }
        chars_before += part.chars().count();
        start += part.len();
    }
}

fn cluster(mut fragments: Vec<Fragment<'_>>) -> Vec<Vec<Fragment<'_>>> {
    weavon_base::sort::sort_by(&mut fragments, |a, b| {
        a.y.center()
            .total_cmp(&b.y.center())
            .then(a.x.lo.total_cmp(&b.x.lo))
            .then(a.x.hi.total_cmp(&b.x.hi))
            .then(a.y.lo.total_cmp(&b.y.lo))
            .then(a.y.hi.total_cmp(&b.y.hi))
            .then_with(|| a.text.cmp(b.text))
    });
    let mut lines: Vec<(Interval, f32, Vec<Fragment<'_>>)> = Vec::new();
    for fragment in fragments {
        let height = fragment.y.width().max(MIN_HEIGHT);
        match lines.last_mut() {
            Some((y, line_height, line))
                if y.overlap(fragment.y) >= SAME_LINE_OVERLAP * height.min(*line_height) =>
            {
                *y = y.union(fragment.y);
                *line_height = line_height.min(height);
                line.push(fragment);
            }
            _ => lines.push((fragment.y, height, vec![fragment])),
        }
    }
    lines.into_iter().map(|(_, _, line)| line).collect()
}

fn join_words(fragments: &[Fragment<'_>], walls: &[&GridLine]) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut space_after = true;
    let same = |a: &Fragment<'_>, b: &Fragment<'_>| a.x == b.x && a.y == b.y && a.text == b.text;
    for copies in fragments.chunk_by(same) {
        let fragment = &copies[0];
        let em = copies.iter().map(|copy| copy.em).fold(0.0, f32::max);
        let pieces = copies.iter().map(|copy| copy.piece);
        let wall_before = words.last().is_some_and(|word| {
            let start = walls.partition_point(|rule| rule.at <= word.x.center());
            walls[start..]
                .iter()
                .take_while(|rule| rule.at < fragment.x.center())
                .any(|rule| rule.extent().contains(fragment.y.center()))
        });
        match words.last_mut() {
            Some(word)
                if !wall_before
                    && !space_after
                    && !copies.iter().any(|copy| copy.space_before)
                    && fragment.x.lo - word.x.hi <= WORD_GAP_EM * word.em.min(em) =>
            {
                word.x = word.x.union(fragment.x);
                word.y = word.y.union(fragment.y);
                word.em = word.em.max(em);
                word.text.push_str(fragment.text);
                word.pieces.extend(pieces);
            }
            _ => words.push(Word {
                wall_before,
                x: fragment.x,
                y: fragment.y,
                em,
                kind: Kind::Text,
                text: fragment.text.to_owned(),
                pieces: pieces.collect(),
            }),
        }
        space_after = copies.iter().any(|copy| copy.space_after);
    }
    for word in &mut words {
        word.kind = Kind::of(&word.text);
    }
    words
}

pub(crate) fn usual_em(lines: &[&Line]) -> f32 {
    let mut sizes: Vec<f32> = Vec::new();
    for line in lines {
        sizes.extend(line.words.iter().map(|word| word.em));
    }
    weavon_base::sort::sort_by(&mut sizes, f32::total_cmp);
    sizes.get(sizes.len() / 2).copied().unwrap_or(0.0)
}
