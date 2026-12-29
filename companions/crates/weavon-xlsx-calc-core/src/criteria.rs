use std::cmp::Ordering;

use crate::coerce::{compare_text, parse_bool, parse_number, same_text};
use crate::eval::{Eval, Stop};
use crate::operand::{Args, View};
use crate::value::{ExcelError, Value};
use crate::workbook::DateSystem;

/// A text with `*` for any characters, `?` for one character, and `~` before a
/// `*`, a `?` or a `~` that stands for itself.
#[derive(Clone, Debug)]
pub(crate) struct Pattern {
    parts: Vec<Part>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Exact(char),
    One,
    Any,
}

/// Lower case with one character for each character, so positions stay valid.
fn fold(text: &str) -> impl Iterator<Item = char> {
    text.chars()
        .map(|symbol| symbol.to_lowercase().next().unwrap_or(symbol))
}

impl Pattern {
    pub(crate) fn new(text: &str) -> Self {
        let mut parts = Vec::new();
        let mut symbols = fold(text).peekable();
        while let Some(symbol) = symbols.next() {
            parts.push(match symbol {
                '~' => match symbols.next_if(|next| matches!(next, '*' | '?' | '~')) {
                    Some(escaped) => Part::Exact(escaped),
                    None => Part::Exact('~'),
                },
                '*' if parts.last() == Some(&Part::Any) => continue,
                '*' => Part::Any,
                '?' => Part::One,
                other => Part::Exact(other),
            });
        }
        Self { parts }
    }

    pub(crate) fn is_wild(text: &str) -> bool {
        text.contains(['*', '?', '~'])
    }

    /// Tests a whole text. The time is at most the product of both lengths.
    pub(crate) fn matches(&self, text: &str) -> bool {
        let text: Vec<char> = fold(text).collect();
        self.match_length(&text, true).is_some()
    }

    /// Finds the first match at or after `start`, and returns its position.
    pub(crate) fn find(&self, text: &[char], start: usize) -> Option<usize> {
        (start..=text.len()).find(|from| {
            text.get(*from..)
                .is_some_and(|rest| self.match_length(rest, false).is_some())
        })
    }

    fn match_length(&self, text: &[char], whole: bool) -> Option<usize> {
        let (mut part, mut at) = (0, 0);
        let mut retry = None;
        loop {
            match self.parts.get(part) {
                None if !whole || at == text.len() => return Some(at),
                Some(Part::Any) => {
                    part += 1;
                    retry = Some((part, at));
                    continue;
                }
                Some(Part::One) if at < text.len() => {
                    part += 1;
                    at += 1;
                    continue;
                }
                Some(Part::Exact(symbol)) if text.get(at) == Some(symbol) => {
                    part += 1;
                    at += 1;
                    continue;
                }
                _ => {}
            }
            let (after, from) = retry?;
            if from >= text.len() {
                return None;
            }
            retry = Some((after, from + 1));
            (part, at) = (after, from + 1);
        }
    }

    pub(crate) fn folded(text: &str) -> Vec<char> {
        fold(text).collect()
    }
}

/// How a criterion compares a cell with its operand.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Relation {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

impl Relation {
    fn holds(self, order: Ordering) -> bool {
        match self {
            Self::Equal => order.is_eq(),
            Self::NotEqual => order.is_ne(),
            Self::Less => order.is_lt(),
            Self::LessEqual => order.is_le(),
            Self::Greater => order.is_gt(),
            Self::GreaterEqual => order.is_ge(),
        }
    }
}

#[derive(Clone, Debug)]
enum Subject {
    Number(f64),
    Bool(bool),
    Error(ExcelError),
    Text(String),
    Pattern(Pattern),
    /// `""`: a blank cell or an empty text.
    EmptyText,
    /// `"="`: a blank cell only.
    Blank,
}

/// The second argument of `COUNTIF`, such as `">=5"` or `"north*"`.
#[derive(Clone, Debug)]
pub(crate) struct Criterion {
    relation: Relation,
    subject: Subject,
    dates: DateSystem,
}

const RELATIONS: [(&str, Relation); 6] = [
    ("<>", Relation::NotEqual),
    ("<=", Relation::LessEqual),
    (">=", Relation::GreaterEqual),
    ("<", Relation::Less),
    (">", Relation::Greater),
    ("=", Relation::Equal),
];

impl Criterion {
    pub(crate) fn new(value: &Value, dates: DateSystem) -> Self {
        let equal = |subject| Self {
            relation: Relation::Equal,
            subject,
            dates,
        };
        let text = match value {
            Value::Empty => return equal(Subject::Number(0.0)),
            Value::Number(number) => return equal(Subject::Number(*number)),
            Value::Bool(flag) => return equal(Subject::Bool(*flag)),
            Value::Error(error) => return equal(Subject::Error(*error)),
            Value::Array(_) => return equal(Subject::Error(ExcelError::Value)),
            Value::Text(text) => text.as_str(),
        };
        let written = RELATIONS
            .iter()
            .find_map(|(mark, relation)| Some((text.strip_prefix(mark)?, *relation)));
        let (operand, relation) = written.unwrap_or((text, Relation::Equal));
        let subject = if let Some(number) = parse_number(operand, dates) {
            Subject::Number(number)
        } else if let Some(flag) = parse_bool(operand) {
            Subject::Bool(flag)
        } else if let Some(error) = ExcelError::from_code(operand) {
            Subject::Error(error)
        } else if operand.is_empty() {
            match written {
                None => Subject::EmptyText,
                Some(_) => Subject::Blank,
            }
        } else if Pattern::is_wild(operand) {
            Subject::Pattern(Pattern::new(operand))
        } else {
            Subject::Text(operand.to_owned())
        };
        Self {
            relation,
            subject,
            dates,
        }
    }

    pub(crate) fn matches(&self, value: &Value) -> bool {
        let equality = matches!(self.relation, Relation::Equal | Relation::NotEqual);
        let same = match (&self.subject, value) {
            (Subject::Number(wanted), Value::Number(number)) => {
                let order = number.partial_cmp(wanted);
                return order.is_some_and(|order| self.relation.holds(order));
            }
            (Subject::Number(wanted), Value::Text(text)) if equality => {
                parse_number(text, self.dates) == Some(*wanted)
            }
            (Subject::Bool(wanted), Value::Bool(flag)) => {
                return self.relation.holds(flag.cmp(wanted));
            }
            (Subject::Error(wanted), Value::Error(error)) if equality => error == wanted,
            (Subject::Text(wanted), Value::Text(text)) if equality => same_text(text, wanted),
            (Subject::Text(wanted), Value::Text(text)) => {
                return self.relation.holds(compare_text(text, wanted));
            }
            (Subject::Pattern(pattern), Value::Text(text)) if equality => pattern.matches(text),
            (Subject::EmptyText, Value::Text(text)) => text.is_empty(),
            (Subject::EmptyText | Subject::Blank, Value::Empty) => true,
            _ => false,
        };
        match self.relation {
            Relation::Equal => same,
            Relation::NotEqual => !same,
            _ => false,
        }
    }
}

/// Pairs of a range and a criterion, as in `COUNTIFS`.
pub(crate) struct Filters<'v> {
    pairs: Vec<(View<'v>, Criterion)>,
}

impl<'v> Filters<'v> {
    /// Reads the pairs from the argument `first` on.
    pub(crate) fn new(args: &'v Args<'_, '_>, first: usize) -> Eval<Self> {
        let mut pairs = Vec::new();
        let mut at = first;
        while at < args.len() {
            if at + 1 >= args.len() {
                return Err(Stop::Error(ExcelError::Value));
            }
            args.operand(at).area()?;
            let criterion = Criterion::new(args.value(at + 1), args.env.dates());
            pairs.push((args.view(at)?, criterion));
            at += 2;
        }
        Ok(Self { pairs })
    }

    /// Visits each position where all criteria match. The last argument of
    /// `visit` counts the rows that repeat after the used ones.
    pub(crate) fn each(
        &self,
        args: &Args<'_, '_>,
        extra: u32,
        visit: &mut dyn FnMut(u32, u32, u32) -> Eval<()>,
    ) -> Eval<()> {
        let Some((first, _)) = self.pairs.first() else {
            return Ok(());
        };
        let (rows, cols) = (first.rows(), first.cols());
        if self
            .pairs
            .iter()
            .any(|(view, _)| (view.rows(), view.cols()) != (rows, cols))
        {
            return Err(Stop::Error(ExcelError::Value));
        }
        let stored = self.pairs.iter().map(|(view, _)| view.stored_rows());
        let stored = stored.max().unwrap_or(0).max(extra).min(rows);
        args.env.spend(u64::from(stored) * u64::from(cols))?;
        for row in 0..stored {
            for col in 0..cols {
                if self.match_at(row, col)? {
                    visit(row, col, 1)?;
                }
            }
        }
        if stored < rows {
            for col in 0..cols {
                if self.match_at(stored, col)? {
                    visit(stored, col, rows - stored)?;
                }
            }
        }
        Ok(())
    }

    fn match_at(&self, row: u32, col: u32) -> Eval<bool> {
        for (view, criterion) in &self.pairs {
            if !criterion.matches(view.at(row, col)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_match_whole_texts() {
        let matches = |pattern: &str, text: &str| Pattern::new(pattern).matches(text);
        assert!(matches("a*c", "ABBC"));
        assert!(matches("a?c", "abc"));
        assert!(!matches("a?c", "ac"));
        assert!(matches("*", ""));
        assert!(matches("~*", "*"));
        assert!(!matches("~*", "x"));
        assert!(matches("a~", "a~"));
        assert!(matches("*ab*ab", "xabyabab"));
        assert!(!matches("*ab", "aba"));
    }

    #[test]
    fn a_pattern_with_many_stars_stays_fast() {
        let pattern = Pattern::new(&"*a".repeat(200));
        assert!(!pattern.matches(&"b".repeat(5_000)));
        assert!(!pattern.matches(&"a".repeat(199)));
        assert!(pattern.matches(&"a".repeat(200)));
    }
}
