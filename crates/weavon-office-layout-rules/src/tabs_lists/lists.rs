//! The counters and the label texts of lists.

use crate::numbers::NumberFormat;

/// The number of levels of a list.
pub const LEVELS: usize = 9;

/// One level of a list (`w:lvl`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Level {
    /// The first number (`w:start`).
    pub start: i64,
    /// The format of the number (`w:numFmt`).
    pub format: NumberFormat,
    /// The text of the label, in which `%1` to `%9` stand for the numbers of the levels
    /// (`w:lvlText`).
    pub text: String,
    /// The number of levels that restart this one (`w:lvlRestart`). `None` lets every higher
    /// level restart it, and `Some(0)` none.
    pub restart: Option<usize>,
    /// Whether the label writes the numbers of all levels as decimal numbers (`w:isLgl`).
    pub legal: bool,
}

/// A list of a document (`w:num`) with the levels of its `w:abstractNum`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    /// The identifier of the list (`w:numId`).
    pub id: i64,
    /// The identifier of the `w:abstractNum`. Lists with the same one count on together.
    pub shared: i64,
    /// The levels, with the levels that `w:lvlOverride` replaces.
    pub levels: Vec<Level>,
    /// For each level, the number at which this list starts it (`w:startOverride`).
    pub start_overrides: [Option<i64>; LEVELS],
}

/// The counters of all lists of a document. Paragraphs must come in document order.
#[derive(Clone, Debug, Default)]
pub struct ListState {
    counters: Vec<(i64, [Option<i64>; LEVELS])>,
    /// The levels of each list whose override has been used.
    overridden: Vec<(i64, usize)>,
}

impl ListState {
    /// Counts a paragraph at `level` of `list`, and returns its label. `None` when the list has
    /// no such level.
    pub fn next_label(&mut self, list: &List, level: usize) -> Option<String> {
        let spec = list.levels.get(level).filter(|_| level < LEVELS)?;
        let mut starts = [None; LEVELS];
        for (index, start) in starts.iter_mut().enumerate().take(level + 1) {
            *start = self.start_of(list, index);
        }
        let counts = self.counts(list.shared);
        let number = match (starts[level], *counts.get(level)?) {
            (Some(start), _) => start,
            (None, Some(number)) => number.saturating_add(1),
            (None, None) => spec.start,
        };
        for (index, count) in counts.iter_mut().enumerate() {
            let restarts = |spec: &Level| spec.restart.is_none_or(|levels| level < levels);
            if index == level {
                *count = Some(number);
            } else if index < level {
                if let Some(start) = starts[index] {
                    *count = Some(start);
                } else {
                    count.get_or_insert(list.levels[index].start);
                }
            } else if list.levels.get(index).is_none_or(restarts) {
                *count = None;
            }
        }
        Some(label(list, spec, &counts[..=level]))
    }

    /// The number at which `level` starts again, when `list` overrides it and has not used it.
    fn start_of(&mut self, list: &List, level: usize) -> Option<i64> {
        let start = (*list.start_overrides.get(level)?)?;
        if self.overridden.contains(&(list.id, level)) {
            return None;
        }
        self.overridden.push((list.id, level));
        Some(start)
    }

    fn counts(&mut self, shared: i64) -> &mut [Option<i64>; LEVELS] {
        let index = match self.counters.iter().position(|(id, _)| *id == shared) {
            Some(index) => index,
            None => {
                self.counters.push((shared, [None; LEVELS]));
                self.counters.len() - 1
            }
        };
        &mut self.counters[index].1
    }
}

fn label(list: &List, spec: &Level, counts: &[Option<i64>]) -> String {
    let mut out = String::with_capacity(spec.text.len());
    let mut letters = spec.text.chars().peekable();
    while let Some(letter) = letters.next() {
        let index = (letter == '%')
            .then(|| letters.peek().and_then(|digit| digit.to_digit(10)))
            .flatten()
            .and_then(|digit| usize::try_from(digit).ok()?.checked_sub(1));
        let Some(index) = index else {
            out.push(letter);
            continue;
        };
        letters.next();
        let format = match list.levels.get(index) {
            Some(_) if spec.legal => NumberFormat::Decimal,
            Some(level) => level.format,
            None => continue,
        };
        if let Some(number) = counts.get(index).copied().flatten() {
            format.write(number, &mut out);
        }
    }
    out
}
